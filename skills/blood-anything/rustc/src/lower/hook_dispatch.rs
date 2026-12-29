//! Route an optional boxed virtual method or an inherent fallback. Both
//! arms must reborrow the same owner and mutable context. Only the host
//! holds those references, including during reentrant virtual calls.
//! The presence test must be observable through a proved pure accessor.
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail, some_binding};
use crate::types::Types;
use hir::HirId;

pub(crate) struct HookDispatch {
    owner: DefId,
    context: DefId,
    getter: DefId,
    hook: Branch,
    fallback: Branch,
    forward: Option<(DefId, HirId, HirId)>,
}

struct Branch {
    method: DefId,
    arguments: Vec<usize>,
}

fn same_field<'tcx>(types: &Types<'tcx>, id: DefId, field: DefId, owner: Ty<'tcx>) -> Option<()> {
    let tcx = types.tcx;
    if tcx.def_kind(id) != DefKind::AssocFn
        || !tcx.visibility(id).is_public()
        || tcx.generics_of(id).count() != 0
        || track_caller(tcx, id)
    {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    if sig.safety().is_unsafe() || !matches!(sig.inputs(), [input] if shared(*input, owner)) {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    let E::MethodCall(_, place, [], _) = tail.kind else {
        return None;
    };
    let E::Field(base, _) = place.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(tail.hir_id)?;
    let fields = &owner.ty_adt_def()?.non_enum_variant().fields;
    (types.is_option_method(method)
        && tcx.item_name(method).as_str() == "as_deref"
        && parameter(body, base) == Some(0)
        && builtin_reborrow(check.expr_adjustments(base))
        && check.expr_ty_adjusted(base) == owner
        && builtin_reborrow(check.expr_adjustments(place))
        && check.expr_adjustments(tail).is_empty()
        && fields[check.field_index(place.hir_id)].did == field)
        .then_some(())
}

fn shared<'tcx>(ty: Ty<'tcx>, target: Ty<'tcx>) -> bool {
    matches!(*ty.kind(), ty::Ref(region,inner,hir::Mutability::Not) if inner == target && !region.is_static())
}

struct Proof<'tcx> {
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    owner: Ty<'tcx>,
    context: Ty<'tcx>,
}

impl<'tcx> Proof<'tcx> {
    fn branch(&self, call: &'tcx Expr<'tcx>, hook: Option<(HirId, Ty<'tcx>)>) -> Option<Branch> {
        let tcx = self.tcx;
        let check = self.check;
        let E::MethodCall(_, receiver, operands, _) = call.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(call.hir_id)?;
        if !builtin_reborrow(check.expr_adjustments(receiver))
            || !check.expr_adjustments(call).is_empty()
            || track_caller(tcx, method)
            || !tcx.generics_of(method).own_params.is_empty()
            || !tcx.visibility(method).is_public()
        {
            return None;
        }
        let substitutions = check.node_args(call.hir_id);
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method)
                .instantiate(tcx, substitutions)
                .skip_normalization(),
        );
        let (target, inputs) = sig.inputs().split_first()?;
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || !(scalar(sig.output()) || sig.output().is_unit())
            || inputs.len() != operands.len()
        {
            return None;
        }
        let (context, rest) = if let Some((binding, object)) = hook {
            let env = ty::TypingEnv::post_analysis(tcx, self.body.id().hir_id.owner.def_id);
            let instance = ty::Instance::try_resolve(tcx, env, method, substitutions).ok()??;
            if !matches!(instance.def, ty::InstanceKind::Virtual(..))
                || tcx.trait_of_assoc(method)? != dynamic(object)?
                || !matches!(receiver.kind,E::Path(ref path) if check.qpath_res(path, receiver.hir_id) == Res::Local(binding))
                || !shared(*target, object)
                || !shared(check.expr_ty_adjusted(receiver), object)
            {
                return None;
            }
            let (owner, rest) = operands.split_first()?;
            if parameter(self.body, owner) != Some(0)
                || !shared(inputs[0], self.owner)
                || !builtin_reborrow(check.expr_adjustments(owner))
            {
                return None;
            }
            rest.split_first()?
        } else {
            if !shared(*target, self.owner)
                || tcx.trait_of_assoc(method).is_some()
                || tcx.generics_of(method).count() != 0
                || parameter(self.body, receiver) != Some(0)
            {
                return None;
            }
            operands.split_first()?
        };
        if parameter(self.body, context) != Some(1)
            || !builtin_reborrow(check.expr_adjustments(context))
            || !matches!(*inputs[usize::from(hook.is_some())].kind(),
                ty::Ref(region,t,hir::Mutability::Mut) if t == self.context && !region.is_static())
        {
            return None;
        }
        let mut arguments = Vec::new();
        for arg in rest {
            let index = parameter(self.body, arg)?;
            if index < 2 || !check.expr_adjustments(arg).is_empty() || !scalar(check.expr_ty(arg)) {
                return None;
            }
            arguments.push(index);
        }
        Some(Branch { method, arguments })
    }
}

impl HookDispatch {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let mut forward = None;
        let mut seen = HashSet::new();
        while seen.insert(body.id()) {
            let tail = direct_tail(body.value)?;
            let [a, b, rest @ ..] = body.params else {
                return None;
            };
            let check = tcx.typeck_body(body.id());
            let ty::Ref(_, owner, hir::Mutability::Not) = *check.pat_ty(a.pat).kind() else {
                return None;
            };
            let ty::Ref(_, context, hir::Mutability::Mut) = *check.pat_ty(b.pat).kind() else {
                return None;
            };
            let ty::Adt(def, args) = *owner.kind() else {
                return None;
            };
            let ty::Adt(ctx, ctx_args) = *context.kind() else {
                return None;
            };
            if !def.did().is_local()
                || !def.is_struct()
                || !ctx.is_struct()
                || !args.is_empty()
                || !ctx_args.is_empty()
                || !types.is_partial_view(owner)
                || !check.expr_adjustments(tail).is_empty()
            {
                return None;
            }
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            if rest.iter().any(|p| {
                let ty = check.pat_ty(p.pat);
                !scalar(ty)
                    && !(matches!(ty.kind(), ty::Param(_))
                        && tcx.type_is_copy_modulo_regions(env, ty))
            }) {
                return None;
            }
            if let E::Call(fun, [first, second, others @ ..]) = tail.kind {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if parameter(body, first) != Some(0)
                    || parameter(body, second) != Some(1)
                    || !builtin_reborrow(check.expr_adjustments(first))
                    || !builtin_reborrow(check.expr_adjustments(second))
                    || others.iter().any(|arg| {
                        parameter(body, arg).is_none_or(|i| i < 2)
                            || !check.expr_adjustments(arg).is_empty()
                    })
                {
                    return None;
                }
                forward.get_or_insert((target, first.hir_id, second.hir_id));
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                continue;
            }
            let E::Match(head, [one, two], MatchSource::Normal) = tail.kind else {
                return None;
            };
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = head.kind else {
                return None;
            };
            let E::Field(base, _) = place.kind else {
                return None;
            };
            if one.guard.is_some()
                || two.guard.is_some()
                || parameter(body, base) != Some(0)
                || !builtin_reborrow(check.expr_adjustments(base))
                || check.expr_ty_adjusted(base) != owner
                || !check.expr_adjustments(place).is_empty()
                || !check.expr_adjustments(head).is_empty()
            {
                return None;
            }
            let field = def.non_enum_variant().fields[check.field_index(place.hir_id)].did;
            let boxed = types.option_payload(check.expr_ty(place))?;
            let ty::Adt(box_def, args) = *boxed.kind() else {
                return None;
            };
            if !box_def.is_box() || !types.global_allocator(args) {
                return None;
            }
            let object = args.type_at(0);
            let trait_id = dynamic(object)?;
            if !tcx.visibility(trait_id).is_public() || tcx.generics_of(trait_id).count() != 1 {
                return None;
            }
            let (some, none) = if some_binding(tcx, check, one.pat).is_some() {
                (one, two)
            } else {
                (two, one)
            };
            let binding = some_binding(tcx, check, some.pat)?;
            let PatKind::Expr(pattern) = none.pat.kind else {
                return None;
            };
            let PatExprKind::Path(ref path) = pattern.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, pattern.hir_id) else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone)
                || !shared(check.node_type(binding), boxed)
            {
                return None;
            }
            let proof = Proof {
                tcx,
                body,
                check,
                owner,
                context,
            };
            let hook = proof.branch(some.body, Some((binding, object)))?;
            let fallback = proof.branch(none.body, None)?;
            let getter = tcx
                .inherent_impls(def.did())
                .iter()
                .flat_map(|&imp| tcx.associated_items(imp).in_definition_order())
                .map(|item| item.def_id)
                .find(|&id| same_field(types, id, field, owner).is_some())?;
            return Some(Self {
                owner: def.did(),
                context: ctx.did(),
                getter,
                hook,
                fallback,
                forward,
            });
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'_>, index: usize) -> String {
        let name = if index == 0 {
            format!("BaHookOwner{}", self.owner.index.as_u32())
        } else {
            format!(
                "BaHookContext{}_{}",
                self.context.krate.as_u32(),
                self.context.index.as_u32()
            )
        };
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.owner == next.owner
            && self.context == next.context
            && self.getter == next.getter
            && matches!(args, [a,b,..] if self.forward == Some((id,a.hir_id,b.hir_id)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn hook_dispatch_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &HookDispatch,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let f = &self.program.functions[&self.key];
        let owner = &f.params[0].0;
        let context = &f.params[1].0;
        let service = format!(
            "BaHook{}Route{}_{}Base{}",
            proof.getter.index.as_u32(),
            proof.hook.method.krate.as_u32(),
            proof.hook.method.index.as_u32(),
            proof.fallback.method.index.as_u32()
        );
        let output = self.ty(self.check.expr_ty(body.value))?;
        let mut decl = format!(
            "pub service {service} {{\n    // {}\n    fn present(owner: u64) -> bool;\n",
            self.tcx.def_path_str(proof.getter)
        );
        let mut branch = |name: &str, route: &Branch| {
            let mut args = vec![format!("{owner}.token"), format!("{context}.token")];
            let mut inputs = vec!["owner: u64".to_owned(), "context: u64".to_owned()];
            for (i, &position) in route.arguments.iter().enumerate() {
                let (value, ty) = &f.params[position];
                args.push(value.clone());
                inputs.push(format!("a{i}: {ty}"));
            }
            decl.push_str(&format!(
                "    // {}\n    fn {name}({}) -> Option<{output}>;\n",
                self.tcx.def_path_str(route.method),
                inputs.join(", ")
            ));
            format!("{service}.{name}({})", args.join(", "))
        };
        let hook = branch("invoke", &proof.hook);
        let fallback = branch("fallback", &proof.fallback);
        decl.push('}');
        if self.unique_local(service.clone()) != service
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| decl.clone())
                != &decl
        {
            return Err("conflicting optional hook service".into());
        }
        self.effects.needs.insert(service.clone());
        let outcome = self.unique_local("baOutcome".into());
        Ok(block(&[
            format!(
                "let {outcome} = if {service}.present({owner}.token) {{ {hook} }} else {{ {fallback} }}"
            ),
            format!("match {outcome} {{ .Some(value) => value, .None => {{ assert false }} }}"),
        ]))
    }
}
