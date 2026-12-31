//! A record selected out of a borrowed snapshot belongs to the caller
//! after Option::cloned. Keep it as data, including any later mutations.
use super::*;

pub(super) fn selected<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    plan: &StagedReader,
    stmt: &'tcx hir::Stmt<'tcx>,
) -> Option<Id> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let StmtKind::Expr(test) = stmt.kind else {
        return None;
    };
    let E::If(cond, _, _) = test.kind else {
        return None;
    };
    let E::Let(local) = cond.kind else {
        return None;
    };
    let PatKind::TupleStruct(ref ctor, [binding], _) = local.pat.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(ctor, local.pat.hir_id) else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT | hir::BindingMode::NONE, key, _, None) =
        binding.kind
    else {
        return None;
    };
    let cloned = local.init;
    let E::MethodCall(_, find, [], _) = cloned.kind else {
        return None;
    };
    let E::MethodCall(_, iter, [predicate], _) = find.kind else {
        return None;
    };
    let E::Closure(closure) = predicate.kind else {
        return None;
    };
    let E::MethodCall(_, field, [], _) = iter.kind else {
        return None;
    };
    let E::Field(base, _) = field.kind else {
        return None;
    };
    let ty::Adt(_, args) = *check.expr_ty(field).kind() else {
        return None;
    };
    let element = types.vec_element(check.expr_ty(field))?;
    let def = element.ty_adt_def()?;
    let method = |e: &Expr<'tcx>| check.type_dependent_def_id(e.hir_id);
    let cloned_id = method(cloned)?;
    let find_id = method(find)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    if !plan.calls.contains_key(&base.hir_id)
        || def.did().is_local()
        || !def.is_struct()
        || def.did().krate != check.expr_ty(base).peel_refs().ty_adt_def()?.did().krate
        || !builtin_reborrow(check.expr_adjustments(base))
        || !types.global_allocator(args)
        || !crate::program::inherent_slice_method(tcx, method(iter)?, &["iter"])
        || types.slice_iter_element(check.expr_ty(iter)) != Some(element)
        || tcx.trait_of_assoc(find_id) != tcx.lang_items().iterator_trait()
        || tcx.item_name(find_id).as_str() != "find"
        || !tcx.closure_captures(closure.def_id).is_empty()
        || !types.is_option_method(cloned_id)
        || tcx.item_name(cloned_id).as_str() != "cloned"
        || !matches!(types.option_payload(check.expr_ty(find))?.kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == element)
        || types.option_payload(check.expr_ty(cloned))? != element
        || !tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome)
        || check.pat_ty(binding) != element
        || types.borrowed(element)
        || types.is_partial_view(element)
        || !element.is_freeze(tcx, env)
        || !types.snapshot_cloneable_data(element)
        || types.has_observable_drop(element, env)
        || types.handwritten_clone_data(element)
    {
        return None;
    }
    Some(key)
}
