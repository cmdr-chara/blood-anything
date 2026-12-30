//! A function whose only exit constructs Ok never transports its opaque error.
//! Keep the Result tag and payload, and prohibit calls through this narrowed ABI.
use super::*;
use hir::ExprKind as E;
use hir::intravisit::{self, Visitor};

#[derive(Default)]
struct OtherExit(bool);

impl<'tcx> Visitor<'tcx> for OtherExit {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        match expr.kind {
            // Includes the return inserted by the desugaring of '?'.
            E::Ret(..) | E::Become(..) | E::Closure(..) => self.0 = true,
            _ => intravisit::walk_expr(self, expr),
        }
    }
}

pub(super) fn success<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    value: Ty<'tcx>,
) -> Option<(hir::HirId, String)> {
    let tail = direct_tail(body.value)?;
    let E::Call(fun, [arg]) = tail.kind else {
        return None;
    };
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let check = types.tcx.typeck_body(body.id());
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    if !types
        .tcx
        .is_lang_item(types.tcx.parent(ctor), crate::LangItem::ResultOk)
        || check.expr_ty(arg) != value
        || !check.expr_adjustments(arg).is_empty()
        || !types.inert_snapshot_element(value)
        || !types.is_copy(value)
        || wide_int(value)
    {
        return None;
    }
    let mut exits = OtherExit::default();
    exits.visit_expr(arg);
    if exits.0 {
        return None;
    }
    let payload = types.signature_type(value).ok()?;
    Some((tail.hir_id, format!("std.Result<{payload}, ()>")))
}
