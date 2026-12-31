//! Prove the accumulator transitions of a grouped min/max reduction. The
//! new item is always the left operand, including the second comparison.
use super::*;
use hir::{BinOpKind, HirId};

fn variant(tcx: TyCtxt<'_>, res: Res) -> Option<DefId> {
    let Res::Def(DefKind::Ctor(hir::def::CtorOf::Variant, _), ctor) = res else {
        return None;
    };
    Some(tcx.parent(ctor))
}

fn unit(tcx: TyCtxt<'_>, check: &TypeckResults<'_>, pat: &hir::Pat<'_>) -> Option<DefId> {
    let PatKind::Expr(e) = pat.kind else {
        return None;
    };
    let hir::PatExprKind::Path(ref path) = e.kind else {
        return None;
    };
    variant(tcx, check.qpath_res(path, e.hir_id))
}

fn tuple<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    pat: &hir::Pat<'tcx>,
) -> Option<(DefId, &'tcx [hir::Pat<'tcx>])> {
    let PatKind::TupleStruct(ref path, fields, dots) = pat.kind else {
        return None;
    };
    if dots.as_opt_usize().is_some() {
        return None;
    }
    Some((variant(tcx, check.qpath_res(path, pat.hir_id))?, fields))
}

impl<'tcx> Proof<'tcx> {
    pub(super) fn minmax(
        &self,
        check: &TypeckResults<'tcx>,
        arg: &Expr<'tcx>,
        op: HirId,
        acc: HirId,
        key: HirId,
        value: HirId,
    ) -> Option<Step> {
        let tcx = self.tcx;
        let E::Match(input, arms @ [one, pair, none, empty], hir::MatchSource::Normal) = arg.kind
        else {
            return None;
        };
        let local = |e| local_path_binding(check, e);
        if local(input)? != acc
            || arms.iter().any(|a| a.guard.is_some())
            || !tcx.is_lang_item(unit(tcx, check, none.pat)?, crate::LangItem::OptionNone)
        {
            return None;
        }
        let some = |arm: &hir::Arm<'tcx>| {
            let (id, [inner]) = tuple(tcx, check, arm.pat)? else {
                return None;
            };
            tcx.is_lang_item(id, crate::LangItem::OptionSome)
                .then_some(inner)
        };
        let (single, [old]) = tuple(tcx, check, some(one)?)? else {
            return None;
        };
        let (both, [lo, hi]) = tuple(tcx, check, some(pair)?)? else {
            return None;
        };
        let unused = unit(tcx, check, some(empty)?)?;
        let (old, lo, hi) = (by_value(old)?, by_value(lo)?, by_value(hi)?);
        let id = tcx.parent(both);
        let def = tcx.adt_def(id);
        // NoElements cannot be reached. The table starts empty, and each
        // reachable branch below inserts exactly OneElement or MinMax.
        if !id.is_local()
            || !def.is_enum()
            || def.variants().len() != 3
            || [
                (single, "OneElement"),
                (both, "MinMax"),
                (unused, "NoElements"),
            ]
            .iter()
            .any(|&(v, name)| tcx.parent(v) != id || tcx.item_name(v).as_str() != name)
        {
            return None;
        }
        let ctor = |e: &Expr<'tcx>| {
            let E::Path(ref path) = e.kind else {
                return None;
            };
            variant(tcx, check.qpath_res(path, e.hir_id))
        };
        let insert = |e: &Expr<'tcx>, tag, fields: &[HirId]| {
            let E::Call(f, args) = strip_trivial_hir(e).kind else {
                return None;
            };
            (ctor(f)? == tag
                && args.len() == fields.len()
                && args
                    .iter()
                    .zip(fields)
                    .all(|(a, b)| local(a) == Some(*b) && check.expr_adjustments(a).is_empty()))
            .then_some(())
        };
        let branch = |e: &Expr<'tcx>, test, saved| {
            let E::If(cond, yes, Some(no)) = strip_trivial_hir(e).kind else {
                return None;
            };
            let E::Binary(bin, call, less) = strip_trivial_hir(cond).kind else {
                return None;
            };
            let E::Call(f, [k, a, b]) = call.kind else {
                return None;
            };
            let ord = tcx.lang_items().ordering_enum()?;
            let tag = ctor(less)?;
            (bin.node == test
                && tcx.parent(tag) == ord
                && tcx.item_name(tag).as_str() == "Less"
                && check.expr_ty(call).ty_adt_def()?.did() == ord
                && self.callback(check, call)
                && local(f)? == op
                && local(k)? == key
                && borrowed(check, a)? == value
                && borrowed(check, b)? == saved
                && [f, k, a, b]
                    .iter()
                    .all(|e| virtual_input::builtin_reborrow(check.expr_adjustments(e))))
            .then_some((yes, no))
        };
        insert(none.body, single, &[value])?;
        let (lower, higher) = branch(one.body, BinOpKind::Eq, old)?;
        insert(lower, both, &[value, old])?;
        insert(higher, both, &[old, value])?;
        let (lower, other) = branch(pair.body, BinOpKind::Eq, lo)?;
        insert(lower, both, &[value, hi])?;
        let (higher, unchanged) = branch(other, BinOpKind::Ne, hi)?;
        insert(higher, both, &[lo, value])?;
        insert(unchanged, both, &[lo, hi])?;
        Some(Step::Compare {
            select: Selection::Both(id),
        })
    }
}

impl GroupFold {
    pub(super) fn extrema_update(&self) -> String {
        let ty = &self.output;
        let less = |old: &str| {
            if self.ordering.is_some() {
                let op = if self.generic {
                    "BaGroupCompare.compare(mut operation, "
                } else {
                    "operation("
                };
                return format!(
                    "(match {op}key, value, {old}) {{ .Less => true, .Equal => false, .Greater => false }})"
                );
            }
            let lt = |x, y| {
                if self.generic {
                    format!("BaGroupLess.less({x}, {y})")
                } else {
                    format!("{x} < {y}")
                }
            };
            if matches!(
                self.step,
                Step::Order {
                    projection: Some(_),
                    ..
                }
            ) {
                let f = if self.generic {
                    "BaFnMutRR.invoke(mut project, "
                } else {
                    "project("
                };
                // Repeat both projections on the same mutable witness.
                format!(
                    "{{
                let left = {f}key, value)
                let right = {f}key, {old})
                {}
            }}",
                    lt("left", "right")
                )
            } else {
                lt("value", old)
            }
        };
        format!(
            "let next = match move acc {{
            .None => {ty}.OneElement {{ field0: value }},
            .Some(saved) => match move saved {{
                .NoElements => {{ assert false }},
                .OneElement {{ field0: old }} => if {} {{
                    {ty}.MinMax {{ field0: value, field1: old }}
                }} else {{
                    {ty}.MinMax {{ field0: old, field1: value }}
                }},
                .MinMax {{ field0: lo, field1: hi }} => if {} {{
                    {ty}.MinMax {{ field0: value, field1: hi }}
                }} else if {} {{
                    {ty}.MinMax {{ field0: lo, field1: hi }}
                }} else {{
                    {ty}.MinMax {{ field0: lo, field1: value }}
                }}
            }}
        }}
        result.insert(move key, move next)",
            less("old"),
            less("lo"),
            less("hi")
        )
    }
}
