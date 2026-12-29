//! Observe a field of the live payload, keeping the Ref through the
//! operation. An accessor may transfer that same Ref to its caller.
use super::*;
use crate::lower::cell_path::releases_in_order;

// A derived Clone preserves all Rc fields, including two handles to the
// same allocation with different trait-object metadata.
pub(super) fn owner<'tcx>(types: &Types<'tcx>, item: Ty<'tcx>) -> bool {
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
    let fields = &def.non_enum_variant().fields;
    if fields.is_empty()
        || !fields.iter().all(|field| {
            types
                .rc_target(field.ty(tcx, args).skip_normalization())
                .is_some()
        })
    {
        return false;
    }
    derived_payload(types, item)
}

fn handles<'tcx>(types: &Types<'tcx>, value: Ty<'tcx>) -> bool {
    owner(types, types.option_payload(value).unwrap_or(value))
        || (types.vec_element(value).is_some_and(|t| owner(types, t))
            && matches!(*value.kind(), ty::Adt(_,args) if types.global_allocator(args)))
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
    let (path, payload) = CellPath::via(types, body, guard, "borrow")?;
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
        // Transfer the complete cloned vector as one linear owner. Handles
        // in the vector may point back to the receiver or alias each other.
        let handles = handles(types, value);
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

// A derived outer clone may run arbitrary code in a field's Clone or Drop.
// Keep the complete result at the host, including in the optional case:
// the operation is Option::clone on the original value under the Ref.
fn derived_payload<'tcx>(types: &Types<'tcx>, result: Ty<'tcx>) -> bool {
    let item = types.option_payload(result).unwrap_or(result);
    let ty::Adt(def, _) = *item.kind() else {
        return false;
    };
    if def.is_union() || item.has_non_region_param() || item.has_escaping_bound_vars() {
        return false;
    }
    let tcx = types.tcx;
    let Some(clone) = tcx.lang_items().clone_fn() else {
        return false;
    };
    let args = tcx.mk_args(&[tcx.erase_and_anonymize_regions(item).into()]);
    let env = ty::TypingEnv::fully_monomorphized();
    matches!(ty::Instance::try_resolve(tcx, env, clone, args), Ok(Some(instance))
        if tcx.impl_of_assoc(instance.def_id()).is_some_and(|imp| types.derived_clone(imp, clone)))
}

// Invoke the resolved instance on the original place. In particular, a
// mutating collection method can run arbitrary destructors under RefMut.
// The provider consumes the guard on both normal and unwind paths.
pub(super) fn guarded<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    call: &'tcx Expr<'tcx>,
    result: Ty<'tcx>,
) -> Option<(CellPath, Access)> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let E::MethodCall(_, receiver, [], _) = call.kind else {
        return None;
    };
    let ty::Ref(_, target, mode) = *check.expr_ty_adjusted(receiver).kind() else {
        return None;
    };
    let exclusive = mode.is_mut();
    let borrow = if exclusive { "borrow_mut" } else { "borrow" };
    let (base, field) = match receiver.kind {
        E::Field(base, _) => {
            let record = check.expr_ty_adjusted(base).ty_adt_def()?;
            if !record.is_struct()
                || record.repr().packed()
                || check.expr_ty(receiver) != target
                || !matches!(check.expr_adjustments(receiver), [a] if matches!(a.kind, Adjust::Borrow(_)))
            {
                return None;
            }
            let id = record.non_enum_variant().fields[check.field_index(receiver.hir_id)].did;
            (base, Some(id))
        }
        _ => (receiver, None),
    };
    let (path, payload) = CellPath::via(types, body, base, borrow)?;
    let [deref, rest @ ..] = check.expr_adjustments(base) else {
        return None;
    };
    // Only the standard guard dereference may intervene. A field is
    // borrowed separately, whereas a direct call autoref follows Deref.
    let direct = if field.is_some() {
        rest.is_empty()
    } else {
        payload == target && matches!(rest, [a] if matches!(a.kind, Adjust::Borrow(_)))
    };
    if !direct
        || !matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl == mode)
        || deref.target != payload
        || target.has_non_region_param()
        || check.expr_ty(call) != result
    {
        return None;
    }
    let method = check.type_dependent_def_id(call.hir_id)?;
    let args = check.node_args(call.hir_id);
    let cloning = tcx.is_lang_item(method, crate::LangItem::CloneFn);
    let mut ticket = handles(types, result);
    if cloning {
        // Existing projection and direct clone services retain their ABI.
        if field.is_some()
            || cloneable(types, result)
            || args.type_at(0) != target
            || result != target
        {
            return None;
        }
        if !ticket {
            let borrow = check.type_dependent_def_id(base.hir_id)?;
            let caller = body.value.hir_id.owner.def_id.to_def_id();
            if !derived_payload(types, result)
                || !releases_in_order(tcx, caller, None, borrow, method)
            {
                return None;
            }
            ticket = true;
        }
    } else {
        // Non-generic scalar reads already use the shared method service.
        let generic_read = !exclusive && scalar(result) && field.is_none() && !args.is_empty();
        if tcx.trait_of_assoc(method).is_some()
            || !tcx.generics_of(method).own_params.is_empty()
            || !(ticket || exclusive && result.is_unit() || generic_read)
        {
            return None;
        }
        let implementation = tcx.impl_of_assoc(method)?;
        if tcx
            .type_of(implementation)
            .instantiate(tcx, args)
            .skip_normalization()
            != target
        {
            return None;
        }
    }
    let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
    let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
    let sig = tcx
        .fn_sig(method)
        .instantiate(tcx, args)
        .skip_normalization()
        .skip_binder();
    if sig.safety().is_unsafe()
        || sig.c_variadic()
        || track_caller(tcx, instance.def_id())
        || sig.output() != result
        || !matches!(sig.inputs(), [input] if matches!(*input.kind(), ty::Ref(_, inner, m) if inner == target && m == mode))
    {
        return None;
    }
    Some((
        path,
        Access::Guarded {
            field,
            method: instance.def_id(),
            exclusive,
            ticket,
        },
    ))
}
