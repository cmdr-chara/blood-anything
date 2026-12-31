//! A stored io::Error has a kind and a message. Neither identifies the
//! original Error::source(). Lend that optional cause alongside the input
//! when the Rust method projects it from a single I/O variant.
use super::*;
use hir::{BorrowKind, ExprKind as E, Mutability};
use rustc_span::Symbol;

pub(crate) struct Source {
    projection: String,
    variant: String,
}

impl Source {
    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &hir::Body<'tcx>,
        input: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, target, Mutability::Not) = *types.option_payload(output)?.kind() else {
            return None;
        };
        let error = tcx.get_diagnostic_item(Symbol::intern("Error"))?;
        let ty::Ref(_, owner, Mutability::Not) = *input.kind() else {
            return None;
        };
        if crate::types::dynamic(target) != Some(error)
            || !owner.ty_adt_def()?.did().is_local()
            || owner.has_non_region_param()
            || types.is_partial_view(owner)
        {
            return None;
        }
        let [param] = body.params else { return None };
        let root = entry_fold::by_value(param.pat)?;
        let check = tcx.typeck_body(body.id());
        let E::Match(subject, [arm, fallback], hir::MatchSource::Normal) =
            direct_tail(body.value)?.kind
        else {
            return None;
        };
        if arm.guard.is_some()
            || fallback.guard.is_some()
            || !matches!(fallback.pat.kind, PatKind::Wild)
            || !loan_option_none(tcx, check, fallback.body)
        {
            return None;
        }
        let E::AddrOf(BorrowKind::Ref, Mutability::Not, mut place) = subject.kind else {
            return None;
        };
        let mut fields = Vec::new();
        while let E::Field(base, name) = place.kind {
            // Only the built-in reference/Box adjustments are transparent.
            let record = check.expr_ty_adjusted(base);
            if !record.ty_adt_def()?.did().is_local()
                || types.is_partial_view(record)
                || !check.expr_adjustments(base).iter().all(|a| {
                    matches!(
                        a.kind,
                        Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)
                    )
                })
            {
                return None;
            }
            fields.push(ident(name));
            place = base;
        }
        if fields.is_empty() || loan_path_local(check, place) != Some(root) {
            return None;
        }
        fields.reverse();
        let PatKind::TupleStruct(ref path, [item], dots) = arm.pat.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = item.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, arm.pat.hir_id) else {
            return None;
        };
        let variant = tcx.parent(ctor);
        let E::MethodCall(_, receiver, [], _) = arm.body.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(arm.body.hir_id)?;
        if dots.as_opt_usize().is_some()
            || tcx.def_kind(variant) != DefKind::Variant
            || loan_path_local(check, receiver) != Some(key)
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || tcx.trait_of_assoc(method) != Some(error)
            || tcx.item_name(method).as_str() != "source"
            || !crate::types::is_io_error(
                tcx,
                check
                    .node_args(arm.body.hir_id)
                    .type_at(0)
                    .ty_adt_def()?
                    .did(),
            )
        {
            return None;
        }
        Some(Self {
            projection: fields.join("."),
            variant: ident(tcx.item_name(variant)),
        })
    }

    pub(super) fn render(&self, input: &str) -> String {
        format!("{{ match {input}.value.{} {{
    .{} {{ field0: _ }} => match {input}.io_source {{ .None => .None, .Some(cause) => .Some(cause) }},
    _ => .None
}} }}", self.projection, self.variant)
    }
}
