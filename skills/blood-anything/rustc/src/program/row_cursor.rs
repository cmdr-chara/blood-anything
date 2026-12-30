use super::*;

pub(crate) struct RowBody {
    pub code: String,
    pub output: String,
    pub lends: bool,
}

// Only whole bodies that forward one operation of an exclusive tree cursor are
// accepted: the lent row must leave through the function's own parameter.
pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    owner: &str,
) -> Option<RowBody> {
    let tcx = types.tcx;
    if !key.id.is_local() || sig.inputs().len() != 1 || !sig.inputs()[0].is_ref() {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let [param] = body.params else { return None };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else {
        return None;
    };
    let tail = direct_tail(body.value).unwrap_or(body.value);
    if check.expr_ty_adjusted(tail) != check.expr_ty(tail) {
        return None;
    }
    let source = |call: &hir::Expr<'tcx>| {
        let hir::ExprKind::MethodCall(_, receiver, [], _) = call.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(call.hir_id)?;
        let path = loan_field_path(check, receiver, root)?;
        let place = std::iter::once(owner.to_string())
            .chain(path)
            .collect::<Vec<_>>()
            .join(".");
        Some((method, check.expr_ty(receiver).peel_refs(), place))
    };
    if let hir::ExprKind::Struct(_, [field], hir::StructTailExpr::None) = tail.kind {
        let [key_ty, value] = types.row_cursor(check.expr_ty(field.expr))?;
        let (method, map, place) = source(field.expr)?;
        if types.tree_map_parts(map) != Some((key_ty, value))
            || !matches!(sig.inputs()[0].kind(), ty::Ref(_, _, hir::Mutability::Mut))
            || method.is_local()
            || !matches!(
                tcx.opt_item_name(method)?.as_str(),
                "iter_mut" | "values_mut"
            )
            || !tcx.impl_of_assoc(method).is_some_and(|id| {
                matches!(tcx.def_kind(id), DefKind::Impl { of_trait: false })
                    && tcx.type_of(id).skip_binder().ty_adt_def() == map.ty_adt_def()
            })
        {
            return None;
        }
        let output = types.blood(sig.output()).ok()?;
        let cursor = types.blood(check.expr_ty(field.expr)).ok()?;
        return Some(RowBody {
            code: format!(
                "{{\n    let baRows: u64 = {place}.len()\n    {output} {{ {}: {cursor} {{ rows: {place}[..], front: 0, back: baRows }} }}\n}}",
                ident(field.ident)
            ),
            output,
            lends: true,
        });
    }
    let (method, cursor, place) = source(tail)?;
    let [key_ty, value] = types.row_cursor(cursor)?;
    tcx.trait_of_assoc(method).filter(|id| !id.is_local())?;
    let row = format!(
        "({}, {})",
        types.blood(key_ty).ok()?,
        types.blood(value).ok()?
    );
    let step = |back: bool| {
        let advance = if back {
            format!("{place}.back -= 1\n    let baAt = {place}.back")
        } else {
            format!("let baAt = {place}.front\n    {place}.front += 1")
        };
        RowBody {
            code: format!(
                "{{\n    if {place}.front >= {place}.back {{ return .None }}\n    {advance}\n    .Some({place}.rows[baAt..baAt + 1])\n}}"
            ),
            output: format!("Option<[{row}]>"),
            lends: true,
        }
    };
    match tcx.opt_item_name(method)?.as_str() {
        "next" => Some(step(false)),
        "next_back" => Some(step(true)),
        "len" => Some(RowBody {
            code: format!("{{\n    {place}.back - {place}.front\n}}"),
            output: "u64".into(),
            lends: false,
        }),
        "size_hint" => Some(RowBody {
            code: format!(
                "{{\n    let baRows: u64 = {place}.back - {place}.front\n    (baRows, .Some(baRows))\n}}"
            ),
            output: "(u64, Option<u64>)".into(),
            lends: false,
        }),
        _ => None,
    }
}
