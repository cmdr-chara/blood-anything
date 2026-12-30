//! Borrow a RefCell reached by a statically resolved field path. A host
//! guard refers to the live cell, including when several fields alias it.
//! Read consumes the guard so the host can release it even on unwind.
use super::cell_path::CellPath;
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;
mod field;
mod lookup;
mod projection;
mod scope;
mod transfer;

#[derive(PartialEq)]
enum Access {
    Lookup(lookup::Lookup),
    Handle(field::Handle),
    Scope(scope::Scope),
    Transfer(transfer::Guard),
    Field(DefId),
    Method(DefId),
    Clone,
    Guarded {
        field: Option<DefId>,
        method: DefId,
        exclusive: bool,
        ticket: bool,
    },
    Projection {
        field: DefId,
        method: DefId,
        ticket: bool,
    },
}

pub(crate) struct SharedRead<'tcx> {
    pub(crate) path: CellPath,
    access: Access,
    args: Vec<usize>,
    result: Ty<'tcx>,
    forward: Option<(DefId, hir::HirId)>,
}

fn text(tcx: TyCtxt<'_>, t: Ty<'_>) -> bool {
    t.ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
}

fn cloneable<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> bool {
    let item = types.option_payload(ty).unwrap_or(ty);
    text(types.tcx, item)
        || types.rc_target(item).is_some()
        || (matches!(*ty.kind(), ty::Adt(_, args) if types.global_allocator(args))
            && types
                .vec_element(ty)
                .is_some_and(|element| text(types.tcx, element) || scalar(element)))
}

impl<'tcx> SharedRead<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        if result.has_non_region_param() {
            return None;
        }
        let mut tied = true;
        let mut tied_field = true;
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let [first, rest @ ..] = body.params else {
                return None;
            };
            let ty::Ref(_, owner, hir::Mutability::Not) = *check.pat_ty(first.pat).kind() else {
                return None;
            };
            let ty::Adt(def, params) = *owner.kind() else {
                return None;
            };
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            if !def.is_struct()
                || track_caller(tcx, body.id().hir_id.owner.def_id.to_def_id())
                || !def.did().is_local()
                || params.types().next().is_some()
                || params.consts().next().is_some()
            {
                return None;
            }
            let lookup = lookup::Lookup::prove(types, body, result);
            if rest.iter().any(|param| {
                let t = check.pat_ty(param.pat);
                !scalar(t)
                    && !(lookup.is_some() && crate::types::shared_str(t))
                    && !(matches!(t.kind(), ty::Param(_))
                        && tcx.type_is_copy_modulo_regions(env, t))
            }) {
                return None;
            }
            if let Some((path, lookup)) = lookup {
                return Some(Self {
                    path,
                    access: Access::Lookup(lookup),
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            if let Some((path, scope)) = scope::Scope::prove(types, body, result) {
                return Some(Self {
                    path,
                    access: Access::Scope(scope),
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            let tail = if result.is_unit() {
                super::shared_write::single(body.value)?
            } else {
                direct_tail(body.value)?
            };
            tied &= transfer::tied(tcx, body);
            if tied_field
                && let Some((path, handle)) = field::Handle::prove_loan(types, body, tail, result)
            {
                return Some(Self {
                    path,
                    access: Access::Handle(handle),
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            let reborrow = result.is_ref()
                && builtin_reborrow(check.expr_adjustments(tail))
                && check.expr_ty(tail) == check.expr_ty_adjusted(tail);
            if (!reborrow && !super::cell_path::unchanged(tcx, check, tail))
                || tcx.erase_and_anonymize_regions(check.expr_ty(tail))
                    != tcx.erase_and_anonymize_regions(result)
            {
                return None;
            }
            if let Some((path, handle)) = field::Handle::prove_rc(types, body, tail, result) {
                if handle.borrowed() && !tied_field {
                    return None;
                }
                return Some(Self {
                    path,
                    access: Access::Handle(handle),
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            if let E::Call(fun, [base, others @ ..]) = tail.kind {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if track_caller(tcx, id)
                    || parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || others.iter().any(|e| {
                        !check.expr_adjustments(e).is_empty()
                            || !(parameter(body, e).is_some_and(|i| i > 0)
                                || matches!(e.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, base.hir_id));
                tied_field &= field::tied(types, body);
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            if tied && let Some((path, guard)) = transfer::Guard::prove(types, body, tail) {
                return Some(Self {
                    path,
                    access: Access::Transfer(guard),
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            if types.borrowed(result)
                || result
                    .walk()
                    .any(|arg| arg.as_region().is_some_and(|r| !r.is_static()))
            {
                return None;
            }
            let guard = match tail.kind {
                E::Field(guard, _) | E::MethodCall(_, guard, _, _) => guard,
                _ => return None,
            };
            // Existing field snapshots also serve callers that already hold
            // a partial view. Prefer them whenever the field is represented.
            if types.cell_read(body).is_some()
                || types.field_summary(body).is_some()
                || types.rc_collection(body).is_some()
            {
                return None;
            }
            if let Some((path, access)) = projection::guarded(types, body, tail, result) {
                return Some(Self {
                    path,
                    access,
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            if let E::Field(base, _) = guard.kind
                && let E::MethodCall(_, _, [], _) = tail.kind
            {
                let (path, access) = projection::prove(types, body, base, guard, tail)?;
                return Some(Self {
                    path,
                    access,
                    args: Vec::new(),
                    result,
                    forward,
                });
            }
            let (path, payload) = CellPath::prove(types, body, guard, "borrow")?;
            let mut args = Vec::new();
            let access = match tail.kind {
                E::Field(..) if scalar(result) && check.expr_ty_adjusted(guard) == payload => {
                    let record = payload.ty_adt_def()?;
                    if !record.is_struct() {
                        return None;
                    }
                    Access::Field(
                        record.non_enum_variant().fields[check.field_index(tail.hir_id)].did,
                    )
                }
                E::MethodCall(_, _, operands, _) => {
                    let id = check.type_dependent_def_id(tail.hir_id)?;
                    if !matches!(*check.expr_ty_adjusted(guard).kind(),ty::Ref(_,t,hir::Mutability::Not) if t==payload)
                    {
                        return None;
                    }
                    if tcx.is_lang_item(id, crate::LangItem::CloneFn) {
                        if !operands.is_empty()
                            || check.node_args(tail.hir_id).type_at(0) != payload
                            || tcx.erase_and_anonymize_regions(result)
                                != tcx.erase_and_anonymize_regions(payload)
                            || !cloneable(types, result)
                        {
                            return None;
                        }
                        Access::Clone
                    } else {
                        let pair = matches!(result.kind(),ty::Tuple(fields) if fields.len()==2 && fields.iter().all(scalar));
                        if !(scalar(result) || pair || text(tcx, result))
                            || tcx.trait_of_assoc(id).is_some()
                            || track_caller(tcx, id)
                            || tcx.generics_of(id).count() != 0
                            || tcx.type_of(tcx.impl_of_assoc(id)?).skip_binder() != payload
                        {
                            return None;
                        }
                        let sig = normalized_signature(tcx, Key::original(id)).ok()?;
                        let (receiver, inputs) = sig.inputs().split_first()?;
                        if sig.safety().is_unsafe()
                            || sig.c_variadic()
                            || sig.output() != result
                            || !matches!(*receiver.kind(),ty::Ref(_,t,hir::Mutability::Not) if t==payload)
                            || inputs.len() != operands.len()
                        {
                            return None;
                        }
                        for (operand, &expected) in operands.iter().zip(inputs) {
                            let pos = parameter(body, operand)?;
                            if pos == 0
                                || !scalar(expected)
                                || check.expr_ty(operand) != expected
                                || !check.expr_adjustments(operand).is_empty()
                            {
                                return None;
                            }
                            args.push(pos);
                        }
                        Access::Method(id)
                    }
                }
                _ => return None,
            };
            return Some(Self {
                path,
                access,
                args,
                result,
                forward,
            });
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.path == next.path
            && self.access == next.access
            && self.result == next.result
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn cloned_owner(&self, types: &Types<'tcx>) -> bool {
        matches!(self.access, Access::Guarded { method, ticket: true, .. }
            if types.tcx.opt_associated_item(method)
                .and_then(|item| item.trait_item_def_id())
                .is_some_and(|id| types.tcx.is_lang_item(id, crate::LangItem::CloneFn)))
    }

    pub(crate) fn output(&self, types: &Types<'tcx>) -> Code {
        let optional = types.option_payload(self.result);
        let name = match self.access {
            Access::Lookup(ref lookup) => lookup.owner(&self.path),
            Access::Handle(ref handle) => return handle.output(types, &self.path),
            Access::Scope(_) => return types.blood(self.result),
            Access::Transfer(ref guard) => return guard.output(types, &self.path),
            Access::Guarded {
                field,
                method,
                ticket: true,
                ..
            } => {
                let suffix = field.map_or_else(String::new, |f| format!("At{}", identity(f)));
                format!(
                    "BaGuardResult{}{suffix}Via{}",
                    self.path.name(),
                    identity(method)
                )
            }
            Access::Projection {
                field,
                ticket: true,
                ..
            } => format!("BaGuardOwner{}At{}", self.path.name(), identity(field)),
            _ if types.rc_target(optional.unwrap_or(self.result)).is_some() => {
                format!("BaSharedOwner{}", self.path.name())
            }
            _ => return types.blood(self.result),
        };
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub linear struct {name} {{ ticket: u64 }}"));
        if optional.is_some() {
            Ok(format!("Option<{name}>"))
        } else {
            Ok(name)
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn shared_read_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &SharedRead<'tcx>,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let path_id = proof.path.name();
        let (name, description) = match proof.access {
            Access::Lookup(ref lookup) => return lookup.lower(self, &proof.path),
            Access::Handle(ref handle) => return handle.lower(self, &proof.path),
            Access::Scope(ref scope) => return scope.lower(self, body, &proof.path),
            Access::Transfer(ref guard) => return Ok(guard.acquire(self, &proof.path)?.1),
            Access::Guarded { field, method, .. } => {
                let suffix = field.map_or_else(String::new, |f| format!("At{}", identity(f)));
                let place = field.map_or_else(|| "payload".into(), |f| self.tcx.def_path_str(f));
                (
                    format!("BaGuardCall{path_id}{suffix}Via{}", identity(method)),
                    format!("{} on {place}", self.tcx.def_path_str(method)),
                )
            }
            Access::Projection { field, method, .. } => (
                format!(
                    "BaGuardField{path_id}At{}Via{}",
                    identity(field),
                    identity(method)
                ),
                format!(
                    "{} on {}",
                    self.tcx.def_path_str(method),
                    self.tcx.def_path_str(field)
                ),
            ),
            Access::Field(id) => (
                format!("BaSharedRead{path_id}Field{}", identity(id)),
                self.tcx.def_path_str(id),
            ),
            Access::Method(id) => (
                format!("BaSharedRead{path_id}Method{}", identity(id)),
                self.tcx.def_path_str(id),
            ),
            Access::Clone => (format!("BaSharedRead{path_id}Clone"), "Clone::clone".into()),
        };
        if self.unique_local(name.clone()) != name {
            return Err("shadowed shared read provider".into());
        }
        let lease = format!("{name}Lease");
        let path = proof.path.describe(self.tcx);
        let result = proof.output(&self.program.types)?;
        let function = &self.program.functions[&self.key];
        let guard = self.unique_local("baGuard".into());
        let mut params = format!("move guard: {lease}");
        let mut args = format!("move {guard}");
        for (i, &index) in proof.args.iter().enumerate() {
            let (arg, ty) = &function.params[index];
            params.push_str(&format!(", arg{i}: {ty}"));
            args.push_str(&format!(", {arg}"));
        }
        let (borrow, conflict, operation) = if matches!(
            proof.access,
            Access::Guarded {
                exclusive: true,
                ..
            }
        ) {
            ("borrowMut", "already borrowed", "invoke")
        } else {
            ("borrow", "exclusively borrowed", "read")
        };
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\npub service {name} {{
    // {path}. None means the cell is {conflict}.
    fn {borrow}(token: u64) -> Option<{lease}>;
    // {description}. Release the live guard on return or unwind.
    fn {operation}({params}) -> {result};
}}"
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting shared read service".into());
        }
        self.effects.needs.insert(name.clone());
        Ok(format!(
            "{{ match move {name}.{borrow}({}.token) {{
    .None => {{ assert false }},
    .Some({guard}) => {name}.{operation}({args})
}} }}",
            function.params[0].0
        ))
    }
}
