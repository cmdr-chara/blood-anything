//! The result enum is identified by constructors and data flow. The map
//! starts empty, and only the unary and binary constructors can be inserted.
use super::*;
use hir::HirId;
use rustc_span::Symbol;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Variants {
    pub(super) owner: DefId,
    empty: Symbol,
    single: Symbol,
    pair: Symbol,
}

impl Variants {
    pub(super) fn validate<'tcx>(
        self,
        tcx: TyCtxt<'tcx>,
        result: Ty<'tcx>,
        value: Ty<'tcx>,
    ) -> Option<()> {
        let ty::Adt(def, args) = result.kind() else {
            return None;
        };
        if def.did() != self.owner
            || !self.owner.is_local()
            || !def.is_enum()
            || def.has_dtor(tcx)
            || def.variants().len() != 3
            || args.len() != 1
            || args.types().next() != Some(value)
            || !def
                .all_fields()
                .all(|field| field.ty(tcx, args).skip_normalization() == value)
        {
            return None;
        }
        Some(())
    }

    pub(super) fn render(self, output: &str, generic: bool) -> String {
        let (empty, one, pair) = (ident(self.empty), ident(self.single), ident(self.pair));
        let compare = if generic {
            "BaGroupCompare.compare(mut operation, "
        } else {
            "operation("
        };
        // Compare the new element on the left. Skip the upper comparison on
        // a new minimum, even when the comparator is inconsistent or panics.
        format!(
            "let next: {output} = match move acc {{
            .None => {output}.{one} {{ field0: value }},
            .Some(previous) => match move previous {{
                .{one} {{ field0: first }} => match {compare}key, value, first) {{
                    .Less => {output}.{pair} {{ field0: value, field1: first }},
                    _ => {output}.{pair} {{ field0: first, field1: value }}
                }},
                .{pair} {{ field0: low, field1: high }} => match {compare}key, value, low) {{
                    .Less => {output}.{pair} {{ field0: value, field1: high }},
                    _ => match {compare}key, value, high) {{
                        .Less => {output}.{pair} {{ field0: low, field1: high }},
                        _ => {output}.{pair} {{ field0: low, field1: value }}
                    }}
                }},
                .{empty} => {{ assert false
                    continue }}
            }}
        }}
        result.insert(move key, move next)"
        )
    }
}

fn variant(tcx: TyCtxt<'_>, res: Res) -> Option<DefId> {
    let Res::Def(DefKind::Ctor(..), id) = res else {
        return None;
    };
    let variant = tcx.parent(id);
    (tcx.def_kind(variant) == DefKind::Variant).then_some(variant)
}

fn unit_pattern(tcx: TyCtxt<'_>, check: &TypeckResults<'_>, pat: &hir::Pat<'_>) -> Option<DefId> {
    let PatKind::Expr(expr) = pat.kind else {
        return None;
    };
    let hir::PatExprKind::Path(ref path) = expr.kind else {
        return None;
    };
    variant(tcx, check.qpath_res(path, expr.hir_id))
}

fn tuple_pattern<'tcx>(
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

pub(super) fn prove<'tcx>(
    proof: &Proof<'tcx>,
    check: &TypeckResults<'tcx>,
    arms: &[hir::Arm<'tcx>],
    op: HirId,
    key: HirId,
    value: HirId,
) -> Option<Variants> {
    let tcx = proof.tcx;
    let [one, two, absent, empty] = arms else {
        return None;
    };
    if arms.iter().any(|arm| arm.guard.is_some())
        || !tcx.is_lang_item(
            unit_pattern(tcx, check, absent.pat)?,
            crate::LangItem::OptionNone,
        )
    {
        return None;
    }
    let some = |arm: &hir::Arm<'tcx>| {
        let (id, [pat]) = tuple_pattern(tcx, check, arm.pat)? else {
            return None;
        };
        tcx.is_lang_item(id, crate::LangItem::OptionSome)
            .then_some(pat)
    };
    let (single, [first]) = tuple_pattern(tcx, check, some(one)?)? else {
        return None;
    };
    let (pair, [low, high]) = tuple_pattern(tcx, check, some(two)?)? else {
        return None;
    };
    let empty = unit_pattern(tcx, check, some(empty)?)?;
    let owner = tcx.parent(single);
    if tcx.parent(pair) != owner || tcx.parent(empty) != owner {
        return None;
    }
    let (first, low, high) = (by_value(first)?, by_value(low)?, by_value(high)?);
    let construct = |e: &Expr<'tcx>, id, bindings: &[HirId]| {
        let E::Call(fun, args) = strip_trivial_hir(e).kind else {
            return false;
        };
        let E::Path(ref path) = fun.kind else {
            return false;
        };
        variant(tcx, check.qpath_res(path, fun.hir_id)) == Some(id)
            && args.len() == bindings.len()
            && args
                .iter()
                .zip(bindings)
                .all(|(arg, id)| local_path_binding(check, arg) == Some(*id))
    };
    let branch = |e: &Expr<'tcx>, right, kind| {
        let E::If(test, yes, Some(no)) = strip_trivial_hir(e).kind else {
            return None;
        };
        let E::Binary(bin, call, less) = strip_trivial_hir(test).kind else {
            return None;
        };
        let E::Path(ref path) = less.kind else {
            return None;
        };
        let variant = variant(tcx, check.qpath_res(path, less.hir_id))?;
        let E::Call(fun, [k, x, y]) = call.kind else {
            return None;
        };
        (bin.node == kind
            && Some(tcx.parent(variant)) == tcx.lang_items().ordering_enum()
            && tcx.item_name(variant).as_str() == "Less"
            && check.expr_ty(call) == check.expr_ty(less)
            && proof.callback(check, call)
            && local_path_binding(check, fun) == Some(op)
            && local_path_binding(check, k) == Some(key)
            && borrowed(check, x) == Some(value)
            && borrowed(check, y) == Some(right))
        .then_some((yes, no))
    };
    let (before, after) = branch(one.body, first, hir::BinOpKind::Eq)?;
    let (new_low, rest) = branch(two.body, low, hir::BinOpKind::Eq)?;
    let (new_high, keep) = branch(rest, high, hir::BinOpKind::Ne)?;
    if !construct(absent.body, single, &[value])
        || !construct(before, pair, &[value, first])
        || !construct(after, pair, &[first, value])
        || !construct(new_low, pair, &[value, high])
        || !construct(new_high, pair, &[low, value])
        || !construct(keep, pair, &[low, high])
    {
        return None;
    }
    Some(Variants {
        owner,
        empty: tcx.item_name(empty),
        single: tcx.item_name(single),
        pair: tcx.item_name(pair),
    })
}
