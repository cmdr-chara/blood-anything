//! Retain a shared slice next to an owned dependency value and Copy metadata.
//! Validate the declared field types before erasing regions for the expression.
use super::*;

// A non-Copy item can move directly into an output record along with a
// shared view and immutable metadata from the same dependency.
pub(crate) struct Metadata {
    pub(crate) getter: hir::HirId,
    pub(crate) literal: hir::HirId,
    pub(crate) payload: hir::HirId,
    pub(super) accessors: [DefId; 2],
}

// The external item is moved whole. Accept inert allocations and
// transparent field wrappers over handles to immutable records, using
// the same representation check as other shared data in the port.
fn movable_field<'tcx>(types: &Types<'tcx>, env: ty::TypingEnv<'tcx>, field: Ty<'tcx>) -> bool {
    let tcx = types.tcx;
    if !types.has_observable_drop(field, env) {
        return true;
    }
    let ty::Adt(def, args) = *field.kind() else {
        return false;
    };
    def.is_struct()
        && !def.has_dtor(tcx)
        && def.all_fields().count() == 1
        && def
            .all_fields()
            .all(|f| types.shared_handle_data(f.ty(tcx, args).skip_normalization()))
}

pub(crate) fn getter<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, DefId)> {
    let tcx = types.tcx;
    let ExprKind::MethodCall(_, recv, [], _) = expr.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(expr.hir_id)?;
    let args = check.node_args(expr.hir_id);
    let ty::Ref(_, input, hir::Mutability::Not) = *check.expr_ty_adjusted(recv).kind() else {
        return None;
    };
    if method.is_local()
        || tcx.trait_of_assoc(method).is_some()
        || track_caller(tcx, method)
        || args.iter().any(|arg| arg.as_region().is_none())
        || !builtin_reborrow(check.expr_adjustments(recv))
        || input != check.expr_ty(recv).peel_refs()
        || input.ty_adt_def()?.did().is_local()
    {
        return None;
    }
    let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
    let sig = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(method).instantiate(tcx, args))
            .ok()?,
    );
    if !matches!(instance.def, ty::InstanceKind::Item(id) if id == method)
        || sig.safety().is_unsafe()
        || sig.inputs() != [tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(recv))]
        || sig.output() != tcx.erase_and_anonymize_regions(check.expr_ty(expr))
    {
        return None;
    }
    Some((recv, method))
}

pub(super) struct Shape<'tcx> {
    pub(super) item: Ty<'tcx>,
    output: Ty<'tcx>,
    data: Ty<'tcx>,
}

impl<'tcx> Shape<'tcx> {
    pub(super) fn prove(
        types: &Types<'tcx>,
        env: ty::TypingEnv<'tcx>,
        data: Ty<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let output = types.option_payload(result)?;
        let ty::Adt(record, params) = *output.kind() else {
            return None;
        };
        if !(crate::types::shared_slice(data) || crate::types::shared_str(data))
            || !record.did().is_local()
            || !record.is_struct()
            || record.has_dtor(tcx)
            || record.repr().packed()
            || types.is_partial_view(output)
            || record.all_fields().count() != 3
        {
            return None;
        }
        let item = record
            .all_fields()
            .map(|f| f.ty(tcx, params).skip_normalization())
            .find(|t| t.needs_drop(tcx, env))?;
        let ty::Adt(owned, args) = *item.kind() else {
            return None;
        };
        if owned.did().is_local()
            || !owned.is_struct()
            || owned.has_dtor(tcx)
            || owned.repr().packed()
            || !args.is_empty()
            || types.is_partial_view(item)
            || !types.cloneable_data(item)
            || !owned
                .all_fields()
                .all(|f| movable_field(types, env, f.ty(tcx, args).skip_normalization()))
        {
            return None;
        }
        Some(Self { item, output, data })
    }

    pub(super) fn literal(
        &self,
        types: &Types<'tcx>,
        check: &TypeckResults<'tcx>,
        literal: &Expr<'tcx>,
        value: hir::HirId,
        (key, init): (hir::HirId, &Expr<'tcx>),
        accessors: [DefId; 2],
    ) -> Option<Metadata> {
        let tcx = types.tcx;
        let ExprKind::Struct(_, [view, moved, observed], hir::StructTailExpr::None) = literal.kind
        else {
            return None;
        };
        let ty::Adt(record, params) = *self.output.kind() else {
            return None;
        };
        let metadata = check.expr_ty(init);
        if !types.option_payload(metadata)?.is_usize()
            || !check.expr_adjustments(init).is_empty()
            || check.expr_ty(literal) != tcx.erase_and_anonymize_regions(self.output)
            || !check.expr_adjustments(literal).is_empty()
            || loan_path_local(check, moved.expr) != Some(value)
            || loan_path_local(check, observed.expr) != Some(key)
            || !builtin_reborrow(check.expr_adjustments(view.expr))
            || !check.expr_adjustments(moved.expr).is_empty()
            || !check.expr_adjustments(observed.expr).is_empty()
        {
            return None;
        }
        for (field, expected) in [(view, self.data), (moved, self.item), (observed, metadata)] {
            let ty = record.non_enum_variant().fields[check.field_index(field.hir_id)]
                .ty(tcx, params)
                .skip_normalization();
            if ty != expected {
                return None;
            }
        }
        Some(Metadata {
            getter: init.hir_id,
            literal: literal.hir_id,
            payload: moved.expr.hir_id,
            accessors,
        })
    }
}

// Logical borrowed string fields must be explicitly qualified in Blood.
// Keep the owned representation for ordinary snapshots of the Rust type.
pub(super) fn text_record<'tcx>(
    types: &Types<'tcx>,
    result: Ty<'tcx>,
) -> Result<Option<(DefId, String)>, String> {
    let Some(payload) = types.option_payload(result) else {
        return Ok(None);
    };
    let ty::Adt(record, args) = *payload.kind() else {
        return Ok(None);
    };
    if !record.is_struct() || !record.all_fields().any(|f| {
        crate::types::shared_str(f.ty(types.tcx, args).skip_normalization())
    }) {
        return Ok(None);
    }
    if args.iter().any(|arg| arg.as_region().is_none()) {
        return Err("generic text record".into());
    }
    let name = format!("BaBorrowed_{}", types.blood(payload)?);
    let mut fields = Vec::new();
    for field in record.all_fields() {
        let ty = field.ty(types.tcx, args).skip_normalization();
        let value = if crate::types::shared_str(ty) {
            "view str".into()
        } else {
            types.blood(ty)?
        };
        fields.push(format!("{}: {value}", ident(field.name)));
    }
    let declaration = format!("pub struct {name} {{ {} }}", fields.join(", "));
    types.witness_declarations.borrow_mut().insert(name.clone(), declaration);
    Ok(Some((record.did(), name)))
}
