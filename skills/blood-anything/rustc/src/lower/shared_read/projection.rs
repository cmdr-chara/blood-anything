//! Observe a field of the live payload, keeping the Ref through the
//! operation. An accessor may transfer that same Ref to its caller.
use super::*;

fn borrow<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    guard: &'tcx Expr<'tcx>,
) -> Option<(CellPath, Ty<'tcx>)> {
    if let Some(proof) = CellPath::prove(types, body, guard, "borrow") {
        return Some(proof);
    }
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let E::MethodCall(_, base, [], _) = guard.kind else {
        return None;
    };
    let id = check.type_dependent_def_id(guard.hir_id)?;
    if tcx.trait_of_assoc(id).is_some()
        || track_caller(tcx, id)
        || parameter(body, base) != Some(0)
        || !builtin_reborrow(check.expr_adjustments(base))
        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(base))
            != tcx.erase_and_anonymize_regions(check.expr_ty(base))
    {
        return None;
    }
    let getter = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let tail = direct_tail(getter.value)?;
    let inner = tcx.typeck_body(getter.id());
    if !inner.expr_adjustments(tail).is_empty()
        || tcx.erase_and_anonymize_regions(inner.expr_ty(tail))
            != tcx.erase_and_anonymize_regions(check.expr_ty(guard))
    {
        return None;
    }
    CellPath::prove(types, getter, tail, "borrow")
}

// A newtype with a derived Clone of its sole Rc is also an owner. A
// handwritten Clone can mutate the payload or create a fresh allocation.
fn owner<'tcx>(types: &Types<'tcx>, item: Ty<'tcx>) -> bool {
    if types.rc_target(item).is_some() {
        return true;
    }
    let tcx = types.tcx;
    let ty::Adt(def, args) = *item.kind() else {
        return false;
    };
    if !def.is_struct() || def.has_dtor(tcx) || item.has_non_region_param() {
        return false;
    }
    let [field] = def.non_enum_variant().fields.raw.as_slice() else {
        return false;
    };
    if types
        .rc_target(field.ty(tcx, args).skip_normalization())
        .is_none()
    {
        return false;
    }
    let Some(clone) = tcx.lang_items().clone_fn() else {
        return false;
    };
    let args = tcx.mk_args(&[tcx.erase_and_anonymize_regions(item).into()]);
    let env = ty::TypingEnv::fully_monomorphized();
    matches!(ty::Instance::try_resolve(tcx, env, clone, args), Ok(Some(instance))
        if tcx.impl_of_assoc(instance.def_id()).is_some_and(|imp| types.derived_clone(imp, clone)))
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    guard: &'tcx Expr<'tcx>,
    field: &'tcx Expr<'tcx>,
    call: &'tcx Expr<'tcx>,
) -> Option<(CellPath, Access)> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let (path, payload) = borrow(types, body, guard)?;
    let record = payload.ty_adt_def()?;
    let value = check.expr_ty(field);
    if !record.is_struct()
        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(guard))
            != tcx.erase_and_anonymize_regions(payload)
        || !matches!(check.expr_adjustments(field), [a] if matches!(a.kind, Adjust::Borrow(_)))
        || !matches!(*check.expr_ty_adjusted(field).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == value)
    {
        return None;
    }
    let method = check.type_dependent_def_id(call.hir_id)?;
    let ticket = if tcx.is_lang_item(method, crate::LangItem::CloneFn) {
        if check.node_args(call.hir_id).type_at(0) != value || check.expr_ty(call) != value {
            return None;
        }
        let item = types.option_payload(value).unwrap_or(value);
        // Transfer the complete cloned vector as one linear owner. Handles
        // in the vector may point back to the receiver or alias each other.
        let handles = owner(types, item)
            || (types.vec_element(value).is_some_and(|t| owner(types, t))
                && matches!(*value.kind(), ty::Adt(_,args) if types.global_allocator(args)));
        if !handles && !cloneable(types, value) {
            return None;
        }
        handles
    } else {
        let implementation = tcx.impl_of_assoc(method)?;
        let receiver = tcx
            .type_of(implementation)
            .instantiate_identity()
            .skip_normalization();
        if tcx.trait_of_assoc(method).is_some() || receiver.ty_adt_def()? != value.ty_adt_def()? {
            return None;
        }
        match tcx.item_name(method).as_str() {
            "len" | "is_empty" if types.vec_element(value).is_some() => (),
            "is_some" | "is_none" if types.is_option_method(method) => (),
            _ => return None,
        }
        false
    };
    let field = record.non_enum_variant().fields[check.field_index(field.hir_id)].did;
    Some((
        path,
        Access::Projection {
            field,
            method,
            ticket,
        },
    ))
}
