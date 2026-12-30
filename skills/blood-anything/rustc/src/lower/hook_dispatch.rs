//! Route an optional boxed virtual method or an inherent fallback. Both
//! arms must reborrow the same owner and mutable context. Only the host
//! holds those references, including during reentrant virtual calls.
//! The presence test must be observable through a proved pure accessor.
//! Callers may mix these routes with direct calls on the same pair of
//! references. Default trait bodies can bypass the hook entirely.
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail, some_binding};
use crate::types::Types;
use hir::HirId;
use hir::intravisit::Visitor;

pub(crate) struct HookDispatch {
    owner: DefId,
    context: DefId,
    first: usize,
    kind: Kind,
}

enum Kind {
    Route {
        getter: DefId,
        hook: Branch,
        fallback: Branch,
    },
    Forward(DefId, HirId, HirId),
    Calls {
        routes: HashSet<(DefId, HirId, HirId)>,
        direct: HashMap<HirId, Branch>,
    },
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
    first: usize,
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
                || !shared(check.expr_ty_adjusted(receiver), self.owner)
                || tcx.trait_of_assoc(method).is_some()
                || tcx.generics_of(method).count() != 0
                || parameter(self.body, receiver) != Some(self.first)
            {
                return None;
            }
            let env = ty::TypingEnv::post_analysis(tcx, self.body.id().hir_id.owner.def_id);
            let instance = ty::Instance::try_resolve(tcx, env, method, substitutions).ok()??;
            if !matches!(instance.def, ty::InstanceKind::Item(id) if id == method) {
                return None;
            }
            operands.split_first()?
        };
        if parameter(self.body, context) != Some(self.first + 1)
            || !builtin_reborrow(check.expr_adjustments(context))
            || !matches!(*inputs[usize::from(hook.is_some())].kind(),
                ty::Ref(region,t,hir::Mutability::Mut) if t == self.context && !region.is_static())
        {
            return None;
        }
        let mut arguments = Vec::new();
        for arg in rest {
            let index = parameter(self.body, arg)?;
            if index < self.first + 2
                || !check.expr_adjustments(arg).is_empty()
                || !scalar(check.expr_ty(arg))
            {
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
            let id = body.id().hir_id.owner.def_id.to_def_id();
            let check = tcx.typeck_body(body.id());
            // An unused &Self in a provided trait method is independent
            // of the live owner. Keep its existing input representation.
            let first = usize::from(
                tcx.def_kind(id) == DefKind::AssocFn
                    && tcx.trait_of_assoc(id).is_some()
                    && matches!(check.pat_ty(body.params.first()?.pat).kind(),
                    ty::Ref(_, target, hir::Mutability::Not) if matches!(target.kind(), ty::Param(p) if p.index == 0)),
            );
            let [a, b, rest @ ..] = &body.params[first..] else {
                return None;
            };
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
            if !matches!(
                a.pat.kind,
                PatKind::Binding(hir::BindingMode::NONE, _, _, None)
            ) || !matches!(
                b.pat.kind,
                PatKind::Binding(hir::BindingMode::NONE, _, _, None)
            ) || !def.did().is_local()
                || !def.is_struct()
                || !ctx.is_struct()
                || !args.is_empty()
                || !ctx_args.is_empty()
                || !types.is_partial_view(owner)
                || !check.expr_adjustments(body.value).is_empty()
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
            let proof = Proof {
                tcx,
                body,
                check,
                owner,
                context,
                first,
            };
            let tail = direct_tail(body.value).unwrap_or(body.value);
            if first == 0
                && let E::Call(fun, [first, second, others @ ..]) = tail.kind
            {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if track_caller(tcx, target)
                    || parameter(body, first) != Some(0)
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
            let kind = if first == 0
                && let Some(route) = proof.route(types, tail)
            {
                route
            } else {
                if track_caller(tcx, id) || (first != 0 && forward.is_some()) {
                    return None;
                }
                proof.calls(types)?
            };
            return Some(Self {
                owner: def.did(),
                context: ctx.did(),
                first,
                kind: forward.map_or(kind, |(target, a, b)| Kind::Forward(target, a, b)),
            });
        }
        None
    }

    pub(crate) fn first(&self) -> usize {
        self.first
    }
}

impl<'tcx> Proof<'tcx> {
    fn route(&self, types: &Types<'tcx>, tail: &'tcx Expr<'tcx>) -> Option<Kind> {
        let Self {
            tcx,
            check,
            body,
            owner,
            ..
        } = *self;
        let def = owner.ty_adt_def()?;
        if !check.expr_adjustments(tail).is_empty() {
            return None;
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
        let hook = self.branch(some.body, Some((binding, object)))?;
        let fallback = self.branch(none.body, None)?;
        let getter = tcx
            .inherent_impls(def.did())
            .iter()
            .flat_map(|&imp| tcx.associated_items(imp).in_definition_order())
            .map(|item| item.def_id)
            .find(|&id| same_field(types, id, field, owner).is_some())?;
        Some(Kind::Route {
            getter,
            hook,
            fallback,
        })
    }

    fn calls(&self, types: &Types<'tcx>) -> Option<Kind> {
        let mut uses = Calls {
            proof: self,
            types,
            routes: HashSet::new(),
            direct: HashMap::new(),
            invalid: false,
        };
        uses.visit_expr(self.body.value);
        if uses.invalid {
            return None;
        }
        // Retain ordinary representations unless the caller needs the
        // virtual route's token pair or has an unrepresentable context.
        if uses.routes.is_empty() {
            let index = self.first + 1;
            let context = self.check.pat_ty(self.body.params[index].pat);
            if uses.direct.is_empty() || types.input_type(self.body, index, context, None).is_ok() {
                return None;
            }
        }
        Some(Kind::Calls {
            routes: uses.routes,
            direct: uses.direct,
        })
    }
}

// Only consume the owner/context paths together at checked call sites.
// Ordinary lowering remains responsible for branches and short circuiting.
struct Calls<'a, 'tcx> {
    proof: &'a Proof<'tcx>,
    types: &'a Types<'tcx>,
    routes: HashSet<(DefId, HirId, HirId)>,
    direct: HashMap<HirId, Branch>,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for Calls<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if self.invalid {
            return;
        }
        let proof = self.proof;
        if let E::MethodCall(_, receiver, [context, ..], _) = expr.kind
            && let Some(branch) = proof.branch(expr, None)
        {
            let id = branch.method;
            if let Some(body) = id
                .as_local()
                .and_then(|id| proof.tcx.hir_maybe_body_owned_by(id))
                && let Some(tail) = direct_tail(body.value)
                && (Proof {
                    tcx: proof.tcx,
                    body,
                    check: proof.tcx.typeck_body(body.id()),
                    first: 0,
                    owner: proof.owner,
                    context: proof.context,
                })
                .route(self.types, tail)
                .is_some()
            {
                self.routes.insert((id, receiver.hir_id, context.hir_id));
            } else {
                self.direct.insert(expr.hir_id, branch);
            }
            return;
        }
        if matches!(expr.kind, E::Closure(_))
            || parameter(proof.body, expr).is_some_and(|index| index < proof.first + 2)
        {
            self.invalid = true;
            return;
        }
        intravisit::walk_expr(self, expr);
    }
}

impl HookDispatch {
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
            && next.first == 0
            && matches!(args, [a,b,..] if match &self.kind {
                Kind::Forward(target, owner, context) => (*target,*owner,*context) == (id,a.hir_id,b.hir_id),
                Kind::Calls { routes, .. } => routes.contains(&(id,a.hir_id,b.hir_id)),
                Kind::Route { .. } => false,
            })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn hook_branch(
        &self,
        branch: &Branch,
        first: usize,
        name: &str,
        output: &str,
    ) -> (String, String) {
        let params = &self.program.functions[&self.key].params;
        let mut args = vec![
            format!("{}.token", params[first].0),
            format!("{}.token", params[first + 1].0),
        ];
        let mut inputs = vec!["owner: u64".to_owned(), "context: u64".to_owned()];
        for (i, &position) in branch.arguments.iter().enumerate() {
            let (value, ty) = &params[position];
            args.push(value.clone());
            inputs.push(format!("a{i}: {ty}"));
        }
        let declaration = format!(
            "    // {}\n    fn {name}({}) -> Option<{output}>;\n",
            self.tcx.def_path_str(branch.method),
            inputs.join(", ")
        );
        (declaration, format!("{name}({})", args.join(", ")))
    }

    fn register_hook(&mut self, service: &str, decl: String) -> Result<(), String> {
        if self.unique_local(service.to_owned()) != service
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.to_owned())
                .or_insert_with(|| decl.clone())
                != &decl
        {
            return Err("conflicting hook service".into());
        }
        self.effects.needs.insert(service.to_owned());
        Ok(())
    }

    pub(super) fn direct_hook_call(&mut self, expr: &'tcx Expr<'tcx>) -> Option<Code> {
        let proof = self.program.functions[&self.key].hook_dispatch.as_ref()?;
        let Kind::Calls { direct, .. } = &proof.kind else {
            return None;
        };
        let branch = direct.get(&expr.hir_id)?;
        let service = format!(
            "BaBaseMethod{}",
            super::dynamic_field::identity(branch.method)
        );
        Some(self.ty(self.check.expr_ty(expr)).and_then(|output| {
            let (method, call) = self.hook_branch(branch, proof.first, "invoke", &output);
            self.register_hook(&service, format!("pub service {service} {{\n{method}}}"))?;
            Ok(format!(
                "match {service}.{call} {{ .Some(value) => value, .None => {{ assert false }} }}"
            ))
        }))
    }

    pub(crate) fn hook_dispatch_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &HookDispatch,
    ) -> Code {
        let Kind::Route {
            getter,
            hook,
            fallback,
        } = &proof.kind
        else {
            return self.expr(body.value);
        };
        let f = &self.program.functions[&self.key];
        let owner = &f.params[0].0;
        let service = format!(
            "BaHook{}Route{}_{}Base{}",
            getter.index.as_u32(),
            hook.method.krate.as_u32(),
            hook.method.index.as_u32(),
            fallback.method.index.as_u32()
        );
        let output = self.ty(self.check.expr_ty(body.value))?;
        let (invoke, hook) = self.hook_branch(hook, 0, "invoke", &output);
        let (base, fallback) = self.hook_branch(fallback, 0, "fallback", &output);
        let decl = format!(
            "pub service {service} {{\n    // {}\n    fn present(owner: u64) -> bool;\n{invoke}{base}}}",
            self.tcx.def_path_str(*getter)
        );
        self.register_hook(&service, decl)?;
        let outcome = self.unique_local("baOutcome".into());
        Ok(block(&[
            format!(
                "let {outcome} = if {service}.present({owner}.token) {{ {service}.{hook} }} else {{ {service}.{fallback} }}"
            ),
            format!("match {outcome} {{ .Some(value) => value, .None => {{ assert false }} }}"),
        ]))
    }
}
