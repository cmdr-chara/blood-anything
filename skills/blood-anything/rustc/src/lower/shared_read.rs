//! Borrow a RefCell reached by a statically resolved field path. A host
//! guard refers to the live cell, including when several fields alias it.
//! Read consumes the guard so the host can release it even on unwind.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;

#[derive(PartialEq)]
enum Access {
    Field(DefId),
    Method(DefId),
    Clone,
}

pub(crate) struct SharedRead<'tcx> {
    root: DefId,
    path: Vec<DefId>,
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

fn field_path<'tcx>(
    body: &hir::Body<'tcx>,
    check: &TypeckResults<'tcx>,
    mut place: &'tcx Expr<'tcx>,
) -> Option<Vec<DefId>> {
    let mut fields = Vec::new();
    while let E::Field(base, _) = place.kind {
        let owner = check.expr_ty_adjusted(base);
        let def = owner.ty_adt_def()?;
        if !def.is_struct()
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty(base).peel_refs() != owner
        {
            return None;
        }
        fields.push(def.non_enum_variant().fields[check.field_index(place.hir_id)].did);
        place = base;
    }
    if fields.is_empty() || parameter(body, place) != Some(0) {
        return None;
    }
    fields.reverse();
    Some(fields)
}

impl<'tcx> SharedRead<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        if result.has_non_region_param()
            || types.borrowed(result)
            || result
                .walk()
                .any(|arg| arg.as_region().is_some_and(|r| !r.is_static()))
        {
            return None;
        }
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
                || !def.did().is_local()
                || params.types().next().is_some()
                || params.consts().next().is_some()
                || rest.iter().any(|param| {
                    let t = check.pat_ty(param.pat);
                    !scalar(t)
                        && !(matches!(t.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, t))
                })
            {
                return None;
            }
            let tail = direct_tail(body.value)?;
            if !check.expr_adjustments(tail).is_empty() || check.expr_ty(tail) != result {
                return None;
            }
            if let E::Call(fun, [base, others @ ..]) = tail.kind {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if parameter(body, base) != Some(0)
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
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let guard = match tail.kind {
                E::Field(guard, _) | E::MethodCall(_, guard, _, _) => guard,
                _ => return None,
            };
            let E::MethodCall(_, place, [], _) = guard.kind else {
                return None;
            };
            // Existing field snapshots also serve callers that already hold
            // a partial view. Prefer them whenever the field is represented.
            if types.cell_read(body).is_some()
                || types.field_summary(body).is_some()
                || types.rc_collection(body).is_some()
            {
                return None;
            }
            let path = field_path(body, check, place)?;
            let handle = check.expr_ty(place).peel_refs();
            let cell = types.rc_target(handle).unwrap_or(handle);
            let payload = types.cell_guard_payload(check, guard, cell, "borrow")?;
            if !matches!(*check.expr_ty_adjusted(place).kind(),ty::Ref(_,t,hir::Mutability::Not) if t==cell)
            {
                return None;
            }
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
                            || result != payload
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
                root: def.did(),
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
            && self.root == next.root
            && self.access == next.access
            && self.result == next.result
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> String {
        let name = format!("BaSharedInput{}", identity(self.root));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    fn path_name(&self) -> String {
        self.path
            .iter()
            .map(|&id| identity(id))
            .collect::<Vec<_>>()
            .join("Via")
    }

    pub(crate) fn output(&self, types: &Types<'tcx>) -> Code {
        let optional = types.option_payload(self.result);
        if types.rc_target(optional.unwrap_or(self.result)).is_none() {
            return types.blood(self.result);
        }
        let name = format!("BaSharedOwner{}", self.path_name());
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
        let (operation, description) = match proof.access {
            Access::Field(id) => (format!("Field{}", identity(id)), self.tcx.def_path_str(id)),
            Access::Method(id) => (format!("Method{}", identity(id)), self.tcx.def_path_str(id)),
            Access::Clone => ("Clone".into(), "Clone::clone".into()),
        };
        let name = format!("BaSharedRead{}{operation}", proof.path_name());
        if self.unique_local(name.clone()) != name {
            return Err("shadowed shared read provider".into());
        }
        let lease = format!("{name}Lease");
        let path = proof
            .path
            .iter()
            .map(|&id| self.tcx.def_path_str(id))
            .collect::<Vec<_>>()
            .join(" -> ");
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
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\npub service {name} {{
    // {path}. None means the cell is exclusively borrowed.
    fn borrow(token: u64) -> Option<{lease}>;
    // {description}. Release the live guard on return or unwind.
    fn read({params}) -> {result};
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
            "{{ match move {name}.borrow({}.token) {{
    .None => {{ assert false }},
    .Some({guard}) => {name}.read({args})
}} }}",
            function.params[0].0
        ))
    }
}
