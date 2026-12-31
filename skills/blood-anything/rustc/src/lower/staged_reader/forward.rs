//! A wrapper whose sole action is an exclusive call on a direct field
//! needs just that field's adapter. Prove the concrete target independently.
use super::*;

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let ty::Ref(_, owner, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let call = block.expr?;
    let E::MethodCall(_, field, [], _) = call.kind else {
        return None;
    };
    let E::Field(base, _) = field.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let inner = check.expr_ty(field);
    if !def.did().is_local()
        || !def.is_struct()
        || def.repr().packed()
        || !block.stmts.is_empty()
        || !types.is_partial_view(owner)
        || !types.is_partial_view(inner)
        || loan_path_local(check, base) != Some(root)
        || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(field))
        || !matches!(check.expr_ty_adjusted(field).kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == inner)
        || !matches!(inner.kind(), ty::Adt(_, params) if *params == args)
        || !check.expr_adjustments(call).is_empty()
    {
        return None;
    }
    let method = check.type_dependent_def_id(call.hir_id)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let target =
        ty::Instance::try_resolve(tcx, env, method, check.node_args(call.hir_id)).ok()??;
    let ty::InstanceKind::Item(id) = target.def else {
        return None;
    };
    if tcx.fn_sig(id).skip_binder().safety().is_unsafe() || track_caller(tcx, id) {
        return None;
    }
    let nested = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let signature = crate::program::normalized_signature(tcx, Key::original(id)).ok()?;
    if signature.inputs().len() != 1
        || signature.inputs()[0].peel_refs() != inner
        || signature.output() != sig.output()
    {
        return None;
    }
    let reader = StagedReader::direct(types, nested, signature)?;
    if reader.lends() {
        return None;
    }
    let mut plan = StagedReader::new(reader.input);
    plan.whole.insert(field.hir_id);
    Some(plan)
}
