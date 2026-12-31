//! Keep scalar adapter state local while calling an opaque dependency field.
//! The caller binds the token to the same live object across every call.
mod formatter;
mod buffer;
pub(crate) use buffer::Buffer;

use super::*;
use crate::program::builtin_reborrow;
use crate::types::Types;
use hir::intravisit::Visitor;
use rustc_middle::ty::TypeVisitableExt;

pub(crate) struct HostField {
    pub(crate) input: String,
    // At each verified reborrow, require the same target representation
    // and arity as the original call (including its receiver).
    forwarded: HashMap<hir::HirId, (String, usize)>,
    calls: HashMap<hir::HirId, String>,
}

struct Uses<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx ty::TypeckResults<'tcx>,
    owner: hir::HirId,
    target: DefId,
    calls: Vec<&'tcx Expr<'tcx>>,
    forwarded: HashSet<hir::HirId>,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for Uses<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let E::Path(ref path) = expr.kind
            && self.check.qpath_res(path, expr.hir_id) == Res::Local(self.owner)
        {
            let hir::Node::Expr(field) = self.tcx.parent_hir_node(expr.hir_id) else {
                self.invalid = true;
                return;
            };
            if let E::MethodCall(_, receiver, [], _) = field.kind
                && receiver.hir_id == expr.hir_id
                && self
                    .check
                    .type_dependent_def_id(field.hir_id)
                    .is_some_and(|id| id.is_local())
                && builtin_reborrow(self.check.expr_adjustments(expr))
            {
                self.forwarded.insert(expr.hir_id);
                return;
            }
            if !matches!(field.kind, E::Field(..))
                || !builtin_reborrow(self.check.expr_adjustments(expr))
            {
                self.invalid = true;
                return;
            }
            if self
                .check
                .expr_ty(field)
                .ty_adt_def()
                .is_some_and(|d| d.did() == self.target)
            {
                if let hir::Node::Expr(call) = self.tcx.parent_hir_node(field.hir_id)
                    && let E::MethodCall(_, receiver, _, _) = call.kind
                    && receiver.hir_id == field.hir_id
                    && builtin_reborrow(self.check.expr_adjustments(receiver))
                {
                    self.calls.push(call);
                } else {
                    self.invalid = true;
                }
            }
        }
        self.invalid |= matches!(expr.kind, E::Closure(..));
        intravisit::walk_expr(self, expr);
    }
}

impl HostField {
    // A constructor and each subsequent operation must agree on both the
    // dependency being retained and the visible fields of the adapter.
    pub(super) fn layout<'tcx>(
        types: &Types<'tcx>,
        owner: Ty<'tcx>,
    ) -> Option<(DefId, String, String)> {
        let tcx = types.tcx;
        let ty::Adt(record, params) = *owner.kind() else {
            return None;
        };
        let view = types.views.get(&record.did())?;
        if !record.is_struct()
            || !record.did().is_local()
            || record.has_dtor(tcx)
            || record.repr().packed()
            || params.len() != 1
            || !params
                .types()
                .next()
                .is_some_and(|t| matches!(t.kind(), ty::Param(_)))
        {
            return None;
        }
        let mut target = None;
        let mut fields = vec!["baHost: u64".to_string()];
        for field in &record.non_enum_variant().fields {
            let ty = field.ty(tcx, params).skip_normalization();
            if let ty::Adt(inner, args) = *ty.kind()
                && !inner.did().is_local()
                && args == params
                && !view.fields.contains_key(&field.name)
                && target.is_none()
            {
                target = Some(inner.did());
            } else if ty.is_primitive() && ident(field.name) != "baHost" {
                fields.push(format!("{}: {}", ident(field.name), types.blood(ty).ok()?));
            } else {
                return None;
            }
        }
        let target = target?;
        let input = format!("BaHost{}", types.external_name(record.did()));
        let declaration = format!("pub struct {input} {{ {} }}", fields.join(", "));
        Some((target, input, declaration))
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, _) = *sig.inputs().first()?.kind() else {
            return None;
        };
        let (target, input, declaration) = Self::layout(types, owner)?;
        if !matches!(
            body.params.first()?.pat.kind,
            PatKind::Binding(hir::BindingMode::NONE, _, _, None)
        ) || sig.output().has_non_region_param()
            || types.borrowed(sig.output())
        {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let mut uses = Uses {
            tcx,
            check,
            owner: body.params.first()?.pat.hir_id,
            target,
            calls: vec![],
            forwarded: HashSet::new(),
            invalid: false,
        };
        uses.visit_expr(body.value);
        if uses.invalid || uses.calls.is_empty() {
            return None;
        }
        let mut calls = HashMap::new();
        let mut declarations = Vec::new();
        let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
        for call in uses.calls {
            let E::MethodCall(_, receiver, args, _) = call.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(call.hir_id)?;
            let implementation = tcx.impl_of_assoc(method)?;
            let instance =
                ty::Instance::try_resolve(tcx, env, method, check.node_args(call.hir_id))
                    .ok()??;
            let output = check.expr_ty(call);
            if method.krate != target.krate
                || !tcx.visibility(method).is_public()
                || tcx.trait_of_assoc(method).is_some()
                || track_caller(tcx, method)
                || !tcx.generics_of(method).own_params.is_empty()
                || !matches!(instance.def,ty::InstanceKind::Item(id) if id==method)
                || tcx
                    .type_of(implementation)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()?
                    .did()
                    != target
                || !matches!(check.expr_ty_adjusted(receiver).kind(),ty::Ref(_,t,_) if *t==check.expr_ty(receiver))
                || output.has_non_region_param()
                || types.borrowed(output)
                || types.is_partial_view(output)
                || !check.expr_adjustments(call).is_empty()
            {
                return None;
            }
            let name = format!("BaHostCall_{}", types.external_name(method));
            let mut parameters = vec!["token: u64".to_string()];
            for (i, arg) in args.iter().enumerate() {
                let t = check.expr_ty(arg);
                if args.len() == 1
                    && let ty::Ref(_, slice, hir::Mutability::Mut) = *t.kind()
                    && matches!(slice.kind(), ty::Slice(item) if item.is_primitive())
                    && check.expr_ty_adjusted(arg) == t
                    && builtin_reborrow(check.expr_adjustments(arg))
                    && let E::Path(ref path) = arg.kind
                    && let Res::Local(local) = check.qpath_res(path, arg.hir_id)
                    && body.params.iter().skip(1).any(|p| p.pat.hir_id == local)
                {
                    parameters.push(format!("mut arg{i}: {}", types.blood(t).ok()?));
                    continue;
                }
                if !check.expr_adjustments(arg).is_empty()
                    || !types.is_copy(t)
                    || !(t.is_primitive()
                        || matches!(t.kind(),ty::Array(item,_) if item.is_primitive()))
                {
                    return None;
                }
                parameters.push(format!("arg{i}: {}", types.blood(t).ok()?));
            }
            let result = types.blood(output).ok()?;
            let decl = format!(
                "pub service {name} {{\n    fn invoke({}) -> {result} from {{}};\n}}",
                parameters.join(", ")
            );
            declarations.push((name.clone(), decl));
            calls.insert(call.hir_id, name);
        }
        declarations.push((input.clone(), declaration));
        let forwarded = uses
            .forwarded
            .into_iter()
            .map(|id| (id, (input.clone(), 1)))
            .collect();
        Self {
            input,
            calls,
            forwarded,
        }
        .register(types, declarations)
    }

    fn register(self, types: &Types<'_>, declarations: Vec<(String, String)>) -> Option<Self> {
        let mut existing = types.witness_declarations.borrow_mut();
        if declarations
            .iter()
            .any(|(name, decl)| existing.get(name).is_some_and(|prior| prior != decl))
        {
            return None;
        }
        existing.extend(declarations);
        Some(self)
    }

    pub(super) fn forwards(&self, target: &Self, args: &[&Expr<'_>]) -> bool {
        args.first()
            .and_then(|expr| self.forwarded.get(&expr.hir_id))
            .is_some_and(|(input, arity)| input == &target.input && args.len() == *arity)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn host_field_call(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let f = &self.program.functions[&self.key];
        let name = f.host_field.as_ref()?.calls.get(&expr.hir_id)?;
        let mut inputs = vec![format!("{}.baHost", f.params[0].0)];
        for arg in args {
            match self.expr(arg) {
                Ok(value)
                    if matches!(
                        self.check.expr_ty(arg).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    ) =>
                {
                    inputs.push(format!("mut {value}"))
                }
                Ok(value) => inputs.push(value),
                Err(err) => return Some(Err(err)),
            }
        }
        self.effects.needs.insert(name.clone());
        if result_parts(self.tcx, self.check.expr_ty(expr)).is_some() {
            self.std_results.insert(expr.hir_id);
        }
        Some(Ok(format!("{name}.invoke({})", inputs.join(", "))))
    }
}
