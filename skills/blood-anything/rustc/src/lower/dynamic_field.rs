//! Query a virtual method or project a field after a checked Any downcast
//! on an Rc enum payload.
//! A linear lease keeps the original payload live (or borrowed) through
//! virtual dispatch. The provider must invoke the actual virtual method,
//! even when it projects an entirely different Any than its receiver.
//! It destroys owned temporaries on misses, successful extraction and
//! unwind, before reporting a trap. No interior address escapes to Blood.
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;
use hir::HirId;

mod decode;
mod lookup;
mod predicate;

#[derive(PartialEq)]
struct Projection {
    method: DefId,
    target: DefId,
    field: DefId,
}

enum Source<'tcx> {
    Predicate(predicate::Predicate),
    Variant {
        getter: Option<(DefId, &'tcx Expr<'tcx>)>,
        variant: DefId,
        projection: Projection,
    },
    Lookup {
        function: DefId,
        error: DefId,
        projection: Projection,
    },
    Decode(Box<decode::Decoded<'tcx>>),
}

pub(crate) struct DynamicField<'tcx> {
    input: DefId,
    source: Source<'tcx>,
    payload: Ty<'tcx>,
    forward: Option<(DefId, HirId)>,
}

struct Selection<'tcx> {
    source: &'tcx Expr<'tcx>,
    pattern: &'tcx Pat<'tcx>,
    success: &'tcx Expr<'tcx>,
    absent: &'tcx Expr<'tcx>,
}

fn selection<'tcx>(body: &'tcx hir::Body<'tcx>) -> Option<Selection<'tcx>> {
    if let Some(tail) = direct_tail(body.value)
        && let E::Match(source, [hit, miss], MatchSource::Normal) = tail.kind
        && hit.guard.is_none()
        && miss.guard.is_none()
        && matches!(miss.pat.kind, PatKind::Wild)
    {
        return Some(Selection {
            source,
            pattern: hit.pat,
            success: hit.body,
            absent: miss.body,
        });
    }
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let [stmt] = block.stmts else { return None };
    let StmtKind::Let(local) = stmt.kind else {
        return None;
    };
    let E::Ret(Some(absent)) = super::box_dispatch::returned(local.els?)?.kind else {
        return None;
    };
    Some(Selection {
        source: local.init?,
        pattern: local.pat,
        success: block.expr?,
        absent,
    })
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
}

impl<'tcx> Proof<'_, 'tcx> {
    fn getter(
        &self,
        source: &'tcx Expr<'tcx>,
        owner: Ty<'tcx>,
    ) -> Option<(DefId, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, base, [index], _) = source.kind else {
            return None;
        };
        let check = self.check;
        let tcx = self.types.tcx;
        let method = check.type_dependent_def_id(source.hir_id)?;
        if parameter(self.body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty(index) != tcx.types.usize
            || !check.expr_adjustments(index).is_empty()
            || !(parameter(self.body, index).is_some() || matches!(index.kind, E::Lit(_)))
            || !tcx.visibility(method).is_public()
            || tcx.trait_of_assoc(method).is_some()
            || track_caller(tcx, method)
            || !tcx.generics_of(method).own_params.is_empty()
            || !self.types.is_partial_view(owner)
        {
            return None;
        }
        let sig = normalized_signature(tcx, Key::original(method)).ok()?;
        let [param, position] = sig.inputs() else {
            return None;
        };
        (!sig.safety().is_unsafe() && *position == tcx.types.usize
            && sig.output() == check.expr_ty(source)
            && matches!(*param.kind(),ty::Ref(_,t,hir::Mutability::Not) if t.ty_adt_def()==owner.ty_adt_def()))
            .then_some((method,index))
    }

    fn virtual_reader(&self, call: &'tcx Expr<'tcx>, binding: HirId) -> Option<DefId> {
        let tcx = self.types.tcx;
        let check = self.check;
        let E::MethodCall(_, base, [], _) = call.kind else {
            return None;
        };
        let E::Path(ref path) = base.kind else {
            return None;
        };
        if check.qpath_res(path, base.hir_id) != Res::Local(binding) {
            return None;
        }
        let object = self.types.rc_target(check.expr_ty(base).peel_refs())?;
        let ty::Dynamic(..) = object.kind() else {
            return None;
        };
        let method = check.type_dependent_def_id(call.hir_id)?;
        let env = ty::TypingEnv::post_analysis(tcx, self.body.id().hir_id.owner.def_id);
        let args = check.node_args(call.hir_id);
        let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method)
                .instantiate(tcx, args)
                .skip_normalization(),
        );
        if !matches!(instance.def, ty::InstanceKind::Virtual(..))
            || tcx.trait_of_assoc(method)? != dynamic(object)?
            || !tcx.generics_of(method).own_params.is_empty()
            || !tcx.visibility(method).is_public()
            || track_caller(tcx, method)
            || sig.safety().is_unsafe()
            || sig.c_variadic()
            || !matches!(sig.inputs(), [t] if matches!(*t.kind(),ty::Ref(_,inner,hir::Mutability::Not) if inner == object))
            || !builtin_reborrow(check.expr_adjustments(call))
        {
            return None;
        }
        Some(method)
    }

    fn virtual_any(&self, call: &'tcx Expr<'tcx>, binding: HirId) -> Option<DefId> {
        let method = self.virtual_reader(call, binding)?;
        let tcx = self.types.tcx;
        let check = self.check;
        if !matches!(*check.expr_ty(call).kind(),ty::Ref(_,inner,hir::Mutability::Not) if inner.is_trait())
            || !tcx.is_diagnostic_item(
                rustc_span::Symbol::intern("Any"),
                dynamic(check.expr_ty(call))?,
            )
        {
            return None;
        }
        Some(method)
    }

    fn downcast(&self, cast: &'tcx Expr<'tcx>, binding: HirId) -> Option<(DefId, Ty<'tcx>)> {
        let E::MethodCall(_, any, [], _) = cast.kind else {
            return None;
        };
        let tcx = self.types.tcx;
        let method = self.check.type_dependent_def_id(cast.hir_id)?;
        if tcx.trait_of_assoc(method).is_some()
            || tcx.item_name(method).as_str() != "downcast_ref"
            || !self.check.expr_adjustments(cast).is_empty()
        {
            return None;
        }
        let accessor = self.virtual_any(any, binding)?;
        let target = self.check.node_args(cast.hir_id).types().last()?;
        Some((accessor, target))
    }

    fn project(&self, map: &'tcx Expr<'tcx>, target: Ty<'tcx>, payload: Ty<'tcx>) -> Option<DefId> {
        let tcx = self.types.tcx;
        let check = self.check;
        let E::Closure(closure) = map.kind else {
            return None;
        };
        let action = tcx.hir_body(closure.body);
        let [arg] = action.params else { return None };
        let mut result = action.value;
        while let E::Block(_, None) = result.kind {
            result = direct_tail(result)?;
        }
        if !tcx.closure_captures(closure.def_id).is_empty()
            || !check.expr_adjustments(result).is_empty()
            || check.expr_ty(result) != payload
            || !matches!(*check.pat_ty(arg.pat).kind(),ty::Ref(_,t,hir::Mutability::Not) if t == target)
        {
            return None;
        }
        let place = if scalar(payload) {
            result
        } else {
            self.types.rc_target(payload)?;
            let E::MethodCall(_, place, [], _) = result.kind else {
                return None;
            };
            if !tcx.is_lang_item(
                check.type_dependent_def_id(result.hir_id)?,
                crate::LangItem::CloneFn,
            ) || check.node_args(result.hir_id).type_at(0) != payload
                || !builtin_reborrow(check.expr_adjustments(place))
            {
                return None;
            }
            place
        };
        let E::Field(base, _) = place.kind else {
            return None;
        };
        if parameter(action, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty_adjusted(base) != target
            || check.expr_ty(place) != payload
        {
            return None;
        }
        let field =
            target.ty_adt_def()?.non_enum_variant().fields[check.field_index(place.hir_id)].did;
        tcx.visibility(field).is_public().then_some(field)
    }

    fn variant(&self, source: &Expr<'tcx>, pattern: &Pat<'tcx>) -> Option<(DefId, HirId)> {
        let check = self.check;
        let tcx = self.types.tcx;
        let item = check.expr_ty(source).peel_refs();
        let ty::Adt(def, args) = *item.kind() else {
            return None;
        };
        if !def.is_enum()
            || !args.is_empty()
            || !tcx.visibility(def.did()).is_public()
            || self.types.blood(item).is_ok()
        {
            return None;
        }
        let PatKind::TupleStruct(ref path, [inner], dots) = pattern.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, pattern.hir_id) else {
            return None;
        };
        let variant = tcx.parent(ctor);
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = inner.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some()
            || !check.expr_adjustments(source).is_empty()
            || tcx.parent(variant) != def.did()
            || def.variant_with_id(variant).fields.len() != 1
        {
            return None;
        }
        Some((variant, binding))
    }

    fn resolve(
        &self,
        owner: Ty<'tcx>,
        payload: Ty<'tcx>,
        forward: Option<(DefId, HirId)>,
    ) -> Option<DynamicField<'tcx>> {
        let check = self.check;
        let tcx = self.types.tcx;
        let Selection {
            source,
            pattern,
            success,
            absent,
        } = selection(self.body)?;
        let (variant, binding) = self.variant(source, pattern)?;
        let E::Path(ref path) = absent.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), none) = check.qpath_res(path, absent.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(none), crate::LangItem::OptionNone)
            || !check.expr_adjustments(success).is_empty()
        {
            return None;
        }
        let getter = if parameter(self.body, source) == Some(0) {
            None
        } else {
            Some(self.getter(source, owner)?)
        };
        let E::MethodCall(_, cast, [map], _) = success.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(success.hir_id)?;
        if !self.types.is_option_method(method) || tcx.item_name(method).as_str() != "map" {
            return None;
        }
        let (accessor, target) = self.downcast(cast, binding)?;
        let ty::Adt(dest, args) = *target.kind() else {
            return None;
        };
        if !dest.is_struct() || !args.is_empty() || !tcx.visibility(dest.did()).is_public() {
            return None;
        }
        let field = self.project(map, target, payload)?;
        Some(DynamicField {
            input: owner.ty_adt_def()?.did(),
            source: Source::Variant {
                getter,
                variant,
                projection: Projection {
                    method: accessor,
                    target: dest.did(),
                    field,
                },
            },
            payload,
            forward,
        })
    }
}

impl<'tcx> DynamicField<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let (payload, error) = match result_parts(tcx, output) {
            Some((payload, error)) => (payload, Some(error)),
            None if output.is_bool() => (output, None),
            None => (types.option_payload(output)?, None),
        };
        let projectable = scalar(payload) || types.rc_target(payload).is_some();
        if payload.has_non_region_param() || (!projectable && error.is_none()) {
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
            let ty::Adt(_, args) = *owner.kind() else {
                return None;
            };
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            if args.types().next().is_some()
                || args.consts().next().is_some()
                || check.expr_ty(body.value) != output
                || rest
                    .iter()
                    .any(|p| !tcx.type_is_copy_modulo_regions(env, check.pat_ty(p.pat)))
            {
                return None;
            }
            if let Some(tail) = direct_tail(body.value)
                && let E::Call(fun, [base, others @ ..]) = tail.kind
            {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || !check.expr_adjustments(tail).is_empty()
                    || track_caller(tcx, target)
                {
                    return None;
                }
                if projectable
                    && let Some(error) = error
                    && let [map] = others
                    && matches!(map.kind, E::Closure(_))
                {
                    return Proof { types, body, check }
                        .lookup(owner, payload, error, fun, map, forward);
                }
                if others.iter().any(|arg| {
                    let text = output.is_bool()
                        && crate::types::shared_str(check.expr_ty(arg))
                        && crate::types::shared_str(check.expr_ty_adjusted(arg));
                    let adjustments = check.expr_adjustments(arg);
                    let constant = text && matches!(arg.kind, E::Path(ref path)
                        if matches!(check.qpath_res(path, arg.hir_id), Res::Def(DefKind::Const, _)));
                    !(adjustments.is_empty() || text && builtin_reborrow(adjustments))
                        || !(parameter(body, arg).is_some_and(|i| i > 0)
                            || matches!(arg.kind, E::Lit(_))
                            || constant)
                }) {
                    return None;
                }
                forward.get_or_insert((target, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
            } else if output.is_bool() {
                return Proof { types, body, check }.predicate(owner, forward);
            } else if error.is_none() {
                return Proof { types, body, check }.resolve(owner, payload, forward);
            } else {
                return Proof { types, body, check }.decode(owner, payload, error?, forward);
            }
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.input == next.input
            && match (&self.source, &next.source) {
                (Source::Predicate(a), Source::Predicate(b)) => a == b,
                (
                    Source::Variant {
                        variant: a,
                        projection: x,
                        ..
                    },
                    Source::Variant {
                        variant: b,
                        projection: y,
                        ..
                    },
                ) => a == b && x == y,
                (
                    Source::Lookup {
                        function: a,
                        error: x,
                        projection: u,
                    },
                    Source::Lookup {
                        function: b,
                        error: y,
                        projection: v,
                    },
                ) => a == b && x == y && u == v,
                (Source::Decode(a), Source::Decode(b)) => {
                    a.subject.hir_id == b.subject.hir_id && self.payload == next.payload
                }
                _ => false,
            }
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> String {
        let name = format!("BaDynamicInput{}", identity(self.input));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    fn result(&self, types: &Types<'tcx>) -> Code {
        let projection = match &self.source {
            Source::Variant { projection, .. } | Source::Lookup { projection, .. }
                if !scalar(self.payload) =>
            {
                projection
            }
            _ => return types.blood(self.payload),
        };
        let name = format!("BaDynamicOwner{}", identity(projection.field));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub linear struct {name} {{ ticket: u64 }}"));
        Ok(name)
    }

    pub(crate) fn output(&self, types: &Types<'tcx>) -> Code {
        let result = self.result(types)?;
        let error = match &self.source {
            Source::Predicate(_) => return Ok(result),
            Source::Variant { .. } => return Ok(format!("Option<{result}>")),
            Source::Lookup { error, .. } => *error,
            Source::Decode(proof) => proof.error,
        };
        let name = format!("BaDynamicError{}", identity(error));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub linear struct {name} {{ ticket: u64 }}"));
        Ok(format!("std.Result<{result}, {name}>"))
    }
}

pub(super) fn identity(id: DefId) -> String {
    format!("{}_{}", id.krate.as_u32(), id.index.as_u32())
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn dynamic_field_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &DynamicField<'tcx>,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let (getter, variant, projection) = match &proof.source {
            Source::Predicate(test) => return self.dynamic_predicate(test),
            Source::Variant {
                getter,
                variant,
                projection,
            } => (*getter, *variant, projection),
            Source::Lookup { .. } => return self.dynamic_lookup(proof),
            Source::Decode(decoded) => return self.decode_body(decoded),
        };
        let (get, params, argument, source) = if let Some((method, index)) = getter {
            (
                format!("Get{}", identity(method)),
                ", index: u64",
                format!(", {}", self.expr(index)?),
                self.tcx.def_path_str(method),
            )
        } else {
            (String::new(), "", String::new(), "borrow".into())
        };
        let name = format!(
            "BaDynamic{get}Variant{}Via{}Field{}",
            identity(variant),
            identity(projection.method),
            identity(projection.field)
        );
        let lease = format!("{name}Lease");
        if self.unique_local(name.clone()) != name {
            return Err("shadowed dynamic field provider".into());
        }
        let result = proof.result(&self.program.types)?;
        let (operation, moved) = if scalar(proof.payload) {
            ("read", "")
        } else {
            ("retain", "move ")
        };
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\n\npub service {name} {{
    // {source}, match {}
    fn select(token: u64{params}) -> Option<{lease}>;
    // {} then Any::downcast_ref::<{}>
    fn downcast(move object: {lease}) -> Option<{lease}>;
    // {}. Release the lease before returning or trapping.
    fn {operation}(move object: {lease}) -> {result};
}}",
            self.tcx.def_path_str(variant),
            self.tcx.def_path_str(projection.method),
            self.tcx.def_path_str(projection.target),
            self.tcx.def_path_str(projection.field)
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
            return Err("conflicting dynamic field service".into());
        }
        self.effects.needs.insert(name.clone());
        let owner = &self.program.functions[&self.key].params[0].0;
        let object = self.unique_local("baObject".into());
        let projected = self.unique_local("baProjected".into());
        Ok(format!(
            "{{ match move {name}.select({owner}.token{argument}) {{
    .None => .None,
    .Some({object}) => match move {name}.downcast(move {object}) {{
        .None => .None,
        .Some({projected}) => .Some({moved}{name}.{operation}(move {projected}))
    }}
}} }}"
        ))
    }
}
