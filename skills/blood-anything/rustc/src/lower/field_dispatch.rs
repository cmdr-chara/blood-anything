//! Reborrow a field omitted from the Blood view, then invoke a resolved
//! trait method on that same object. Fields of different adapters can
//! share a method provider. Only the projection knows the outer record.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::builtin_reborrow;
use crate::types::Types;

pub(crate) struct FieldDispatch {
    owner: DefId,
    field: DefId,
    method: DefId,
    exclusive: bool,
    arguments: Vec<usize>,
    forward: Option<(DefId, hir::HirId)>,
}

// Keep the invocation boundary free of escaping borrows, user drops and
// partial records. Scalar aggregates include options and fallible results.
fn plain<'tcx>(types: &Types<'tcx>, value: Ty<'tcx>, depth: usize) -> bool {
    if depth > 12 {
        return false;
    }
    let member = |t| plain(types, t, depth + 1);
    match *value.kind() {
        ty::Tuple(fields) => fields.iter().all(member),
        ty::Array(element, _) => scalar(element),
        ty::Adt(def, args)
            if !def.is_union()
                && !def.has_dtor(types.tcx)
                && !types.is_partial_view(value)
                && (types.option_payload(value).is_some()
                    || result_parts(types.tcx, value).is_some()
                    || (args.is_empty() && types.tcx.visibility(def.did()).is_public())) =>
        {
            def.all_fields()
                .all(|f| f.vis.is_public() && member(f.ty(types.tcx, args).skip_normalization()))
        }
        _ => scalar(value),
    }
}

impl FieldDispatch {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, _) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, params) = *owner.kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || params.types().next().is_some()
            || params.consts().next().is_some()
            || types.names.contains_key(&def.did())
            || result.has_non_region_param()
            || !plain(types, result, 0)
        {
            return None;
        }
        let erase = |t: Ty<'tcx>| tcx.erase_and_anonymize_regions(t);
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            let (first, rest) = body.params.split_first()?;
            if erase(check.pat_ty(first.pat)) != erase(receiver)
                || rest.iter().any(|param| {
                    let t = check.pat_ty(param.pat);
                    !scalar(t)
                        && !(matches!(t.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, t))
                })
            {
                return None;
            }
            let call = super::shared_write::single(body.value)?;
            if !check.expr_adjustments(call).is_empty() || check.expr_ty(call) != result {
                return None;
            }
            if let E::Call(callee, [base, other @ ..]) = call.kind {
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                if parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || track_caller(tcx, id)
                    || other.iter().any(|arg| {
                        !check.expr_adjustments(arg).is_empty()
                            || !(parameter(body, arg).is_some_and(|i| i > 0)
                                || matches!(arg.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let E::MethodCall(_, field, operands, _) = call.kind else {
                return None;
            };
            let E::Field(base, _) = field.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(call.hir_id)?;
            let tr = tcx.trait_of_assoc(method)?;
            let args = check.node_args(call.hir_id);
            if parameter(body, base) != Some(0)
                || erase(check.expr_ty_adjusted(base)) != erase(owner)
                || !builtin_reborrow(check.expr_adjustments(base))
                || !builtin_reborrow(check.expr_adjustments(field))
                || track_caller(tcx, method)
                || !tcx.visibility(tr).is_public()
                || args.len() != 1
                || args.type_at(0) != check.expr_ty(field).peel_refs()
            {
                return None;
            }
            let slot = &def.non_enum_variant().fields[check.field_index(field.hir_id)];
            if types
                .views
                .get(&def.did())
                .is_some_and(|view| view.fields.contains_key(&slot.name))
            {
                return None;
            }
            let target = args.type_at(0);
            let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
            match instance.def {
                ty::InstanceKind::Virtual(..) if dynamic(target) == Some(tr) => (),
                ty::InstanceKind::Item(id)
                    if target.ty_adt_def().is_some() && !track_caller(tcx, id) =>
                {
                    ()
                }
                _ => return None,
            }
            let sig = tcx.instantiate_bound_regions_with_erased(
                tcx.fn_sig(method)
                    .instantiate(tcx, args)
                    .skip_normalization(),
            );
            let (this, inputs) = sig.inputs().split_first()?;
            let ty::Ref(region, object, mode) = *this.kind() else {
                return None;
            };
            if region.is_static()
                || object != target
                || erase(*this) != erase(check.expr_ty_adjusted(field))
                || sig.safety().is_unsafe()
                || sig.c_variadic()
                || sig.output() != result
                || operands.len() != inputs.len()
            {
                return None;
            }
            let mut arguments = Vec::new();
            for (operand, &input) in operands.iter().zip(inputs) {
                let index = parameter(body, operand)?;
                if index == 0
                    || !scalar(input)
                    || check.expr_ty(operand) != input
                    || !check.expr_adjustments(operand).is_empty()
                {
                    return None;
                }
                arguments.push(index);
            }
            return Some(Self {
                owner: def.did(),
                field: slot.did,
                method,
                exclusive: mode == hir::Mutability::Mut,
                arguments,
                forward,
            });
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        let name = format!("BaTraitHolder{}", identity(self.owner));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.field == next.field
            && self.method == next.method
            && args
                .first()
                .is_some_and(|a| self.forward == Some((id, a.hir_id)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn field_dispatch_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &FieldDispatch,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let function = &self.program.functions[&self.key];
        let mode = if proof.exclusive { "Mut" } else { "Shared" };
        let principal = self
            .tcx
            .trait_of_assoc(proof.method)
            .ok_or("missing trait")?;
        let lease = format!("BaTrait{mode}{}", identity(principal));
        let project = format!("BaProject{mode}{}", identity(proof.field));
        let dispatch = format!("BaTraitMethod{}", identity(proof.method));
        let loan = self.unique_local("baLoan".into());
        let mut args = vec![format!("move {loan}")];
        let mut params = vec![format!("move loan: {lease}")];
        for (i, &index) in proof.arguments.iter().enumerate() {
            let (name, ty) = &function.params[index];
            args.push(name.clone());
            params.push(format!("arg{i}: {ty}"));
        }
        let field = self.tcx.def_path_str(proof.field);
        let method = self.tcx.def_path_str(proof.method);
        let output = &function.output;
        let declarations = [
            (
                &lease,
                format!("pub linear struct {lease} {{ ticket: u64 }}"),
            ),
            (
                &project,
                format!(
                    "pub service {project} {{
    // Reborrow {field} from the live holder.
    fn borrow(token: u64) -> {lease};
}}"
                ),
            ),
            (
                &dispatch,
                format!(
                    "pub service {dispatch} {{
    // Invoke {method} and release the reborrow on return or unwind.
    fn invoke({}) -> {output};
}}",
                    params.join(", ")
                ),
            ),
        ];
        for (name, decl) in declarations {
            if self.unique_local(name.clone()) != *name
                || self
                    .program
                    .types
                    .witness_declarations
                    .borrow_mut()
                    .entry(name.clone())
                    .or_insert_with(|| decl.clone())
                    != &decl
            {
                return Err("conflicting trait projection service".into());
            }
        }
        self.effects
            .needs
            .extend([project.clone(), dispatch.clone()]);
        Ok(format!(
            "{{ let {loan}: {lease} = move {project}.borrow({}.token)\n    {dispatch}.invoke({}) }}",
            function.params[0].0,
            args.join(", ")
        ))
    }
}
