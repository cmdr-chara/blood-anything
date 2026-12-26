use super::{Key, normalized_signature};
use crate::LangItem;
use hir::{
    self, Expr, ExprKind as E, PatKind, StmtKind,
    def::{DefKind, Res},
    def_id::DefId,
    intravisit::{self, Visitor},
};
use rustc_middle::ty::{self, TyCtxt, TypeckResults};
use std::collections::{BTreeSet, HashMap, HashSet};

// Raw mutable out-parameters are representable as Blood mutable inputs only
// after proving two independent facts from rustc data:
// 1. the private unsafe function uses each raw parameter solely as the
//    destination of ptr::write, with one unconditional write before return;
// 2. every in-crate call passes pointers derived directly from distinct
//    local MaybeUninit objects, so the pointees are valid and non-aliasing.
// This is deliberately not raw-pointer support: indirect pointers, reads,
// arithmetic, public callees and indirect calls remain outside the model.
pub fn proven<'tcx>(tcx: TyCtxt<'tcx>, ids: &[DefId]) -> HashMap<DefId, BTreeSet<usize>> {
    let mut result = HashMap::new();
    for &id in ids {
        let Some(params) = candidate(tcx, id) else {
            continue;
        };
        if body_writes(tcx, id, &params) && calls_prove_distinct_uninit(tcx, ids, id, &params) {
            result.insert(id, params);
        }
    }
    result
}

fn candidate(tcx: TyCtxt<'_>, id: DefId) -> Option<BTreeSet<usize>> {
    if !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
        return None;
    }
    if !id.is_local() || tcx.generics_of(id).count() != 0 {
        return None;
    }
    let local = id.as_local()?;
    if tcx.effective_visibilities(()).is_exported(local) {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    if !sig.safety().is_unsafe() || sig.c_variadic() {
        return None;
    }
    let mut params = BTreeSet::new();
    for (index, input) in sig.inputs().iter().enumerate() {
        if let ty::RawPtr(pointee, hir::Mutability::Mut) = *input.kind() {
            // Scalar pointees have no drop glue or references whose ownership
            // could escape through the raw memory representation.
            if pointee == tcx.types.u8
                || !matches!(
                    pointee.kind(),
                    ty::Bool | ty::Char | ty::Int(..) | ty::Uint(..) | ty::Float(..)
                )
            {
                return None;
            }
            params.insert(index);
        }
    }
    (!params.is_empty()).then_some(params)
}

fn fn_def<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
) -> Option<DefId> {
    let ty::FnDef(id, _) = *check.expr_ty(expr).kind() else {
        return None;
    };
    Some(id)
}

fn is_ptr_write(tcx: TyCtxt<'_>, id: DefId) -> bool {
    matches!(
        tcx.def_path_str(id).as_str(),
        "core::ptr::write" | "std::ptr::write"
    )
}

fn path_local(check: &TypeckResults<'_>, expr: &Expr<'_>) -> Option<hir::HirId> {
    let E::Path(path) = expr.kind else {
        return None;
    };
    let Res::Local(local) = check.qpath_res(&path, expr.hir_id) else {
        return None;
    };
    Some(local)
}

fn direct_ptr_write<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    params: &HashMap<hir::HirId, usize>,
) -> Option<usize> {
    let E::Call(fun, [dest, _value]) = expr.kind else {
        return None;
    };
    let target = fn_def(check, fun)?;
    if !is_ptr_write(tcx, target) {
        return None;
    }
    let local = path_local(check, dest)?;
    params.get(&local).copied()
}

fn param_bindings(
    tcx: TyCtxt<'_>,
    id: DefId,
    indexes: &BTreeSet<usize>,
) -> Option<HashMap<hir::HirId, usize>> {
    let body = tcx.hir_body_owned_by(id.expect_local());
    let mut result = HashMap::new();
    for &index in indexes {
        let param = body.params.get(index)?;
        let PatKind::Binding(_, _, _, None) = param.pat.kind else {
            return None;
        };
        result.insert(param.pat.hir_id, index);
    }
    Some(result)
}

fn body_writes(tcx: TyCtxt<'_>, id: DefId, indexes: &BTreeSet<usize>) -> bool {
    let Some(params) = param_bindings(tcx, id, indexes) else {
        return false;
    };
    let body = tcx.hir_body_owned_by(id.expect_local());
    let check = tcx.typeck(id.expect_local());

    struct UseScan<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        params: &'a HashMap<hir::HirId, usize>,
        writes: HashSet<hir::HirId>,
        bad: bool,
    }
    impl<'a, 'tcx> Visitor<'tcx> for UseScan<'a, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if matches!(expr.kind, E::Closure(_)) {
                // Closure bodies are separate HIR bodies in rustc. Keeping
                // them out of this narrow proof avoids relying on capture
                // resolution across typeck results.
                self.bad = true;
                return;
            }
            if direct_ptr_write(self.tcx, self.check, expr, self.params).is_some() {
                self.writes.insert(expr.hir_id);
                // The destination is exactly the raw parameter. The value is
                // still user code and may not use any raw parameter.
                if let E::Call(_, [_, value]) = expr.kind {
                    self.visit_expr(value);
                }
                return;
            }
            if let E::Path(path) = expr.kind
                && let Res::Local(local) = self.check.qpath_res(&path, expr.hir_id)
                && self.params.contains_key(&local)
            {
                self.bad = true;
            }
            intravisit::walk_expr(self, expr);
        }
    }
    let mut scan = UseScan {
        tcx,
        check,
        params: &params,
        writes: HashSet::new(),
        bad: false,
    };
    scan.visit_expr(body.value);
    if scan.bad {
        return false;
    }

    struct ControlScan {
        control: bool,
    }
    impl<'tcx> Visitor<'tcx> for ControlScan {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if matches!(
                expr.kind,
                E::If(..) | E::Match(..) | E::Loop(..) | E::Ret(_) | E::Break(..) | E::Continue(_)
            ) {
                self.control = true;
                return;
            }
            intravisit::walk_expr(self, expr);
        }
    }
    fn has_control(expr: &Expr<'_>) -> bool {
        let mut scan = ControlScan { control: false };
        scan.visit_expr(expr);
        scan.control
    }

    fn scan_expr<'tcx>(
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        params: &HashMap<hir::HirId, usize>,
        writes: &HashSet<hir::HirId>,
        written: &mut BTreeSet<usize>,
        valid: &mut bool,
        expr: &Expr<'tcx>,
    ) {
        if writes.contains(&expr.hir_id)
            && let Some(index) = direct_ptr_write(tcx, check, expr, params)
        {
            written.insert(index);
            return;
        }
        if let E::Block(block, _) = expr.kind {
            scan_block(tcx, check, params, writes, written, valid, block);
        }
    }
    fn scan_block<'tcx>(
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        params: &HashMap<hir::HirId, usize>,
        writes: &HashSet<hir::HirId>,
        written: &mut BTreeSet<usize>,
        valid: &mut bool,
        block: &hir::Block<'tcx>,
    ) {
        let complete = |written: &BTreeSet<usize>| params.values().all(|index| written.contains(index));
        for stmt in block.stmts {
            let expr = match stmt.kind {
                StmtKind::Expr(expr) | StmtKind::Semi(expr) => Some(expr),
                StmtKind::Let(local) => local.init,
                StmtKind::Item(_) => None,
            };
            if let Some(expr) = expr {
                // Until every out-parameter is initialized, reject any caller
                // control flow in the statement. In particular `?` lowers to a
                // match and must not bypass a later write on a normal exit.
                if !complete(written) && has_control(expr) {
                    *valid = false;
                }
                scan_expr(tcx, check, params, writes, written, valid, expr)
            }
        }
        if let Some(tail) = block.expr {
            if !complete(written) && has_control(tail) {
                *valid = false;
            }
            scan_expr(tcx, check, params, writes, written, valid, tail);
        }
    }

    let mut written = BTreeSet::new();
    let mut valid = true;
    if let E::Block(block, _) = body.value.kind {
        scan_block(
            tcx,
            check,
            &params,
            &scan.writes,
            &mut written,
            &mut valid,
            block,
        );
    } else {
        scan_expr(
            tcx,
            check,
            &params,
            &scan.writes,
            &mut written,
            &mut valid,
            body.value,
        );
    }
    valid && indexes.iter().all(|index| written.contains(index))
}

fn inherent_maybe_uninit(tcx: TyCtxt<'_>, method: DefId, name: &str) -> bool {
    if tcx.item_name(method).as_str() != name {
        return false;
    }
    let Some(implementation) = tcx.impl_of_assoc(method) else {
        return false;
    };
    if !matches!(tcx.def_kind(implementation), DefKind::Impl { of_trait: false }) {
        return false;
    }
    let owner = tcx.type_of(implementation).skip_binder();
    owner.ty_adt_def().is_some_and(|def| {
        tcx.is_lang_item(def.did(), LangItem::MaybeUninit)
    })
}

fn maybe_uninit_as_mut_ptr(tcx: TyCtxt<'_>, method: DefId) -> bool {
    inherent_maybe_uninit(tcx, method, "as_mut_ptr")
}

fn maybe_uninit_assume_init(tcx: TyCtxt<'_>, method: DefId) -> bool {
    inherent_maybe_uninit(tcx, method, "assume_init")
}


// The exact direct receiver shape that makes a raw pointer valid for the
// duration of one closed call: an owned local MaybeUninit and the inherent
// as_mut_ptr method, not a trait method, temporary, cast or stored pointer.
pub fn uninit_as_mut_ptr_local(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    expr: &Expr<'_>,
) -> Option<hir::HirId> {
    let E::MethodCall(_, receiver, method_args, _) = expr.kind else {
        return None;
    };
    if !method_args.is_empty() {
        return None;
    }
    let method = check.type_dependent_def_id(expr.hir_id)?;
    if !maybe_uninit_as_mut_ptr(tcx, method) {
        return None;
    }
    let receiver_ty = check.expr_ty(receiver);
    if !receiver_ty.ty_adt_def().is_some_and(|def| {
        tcx.is_lang_item(def.did(), LangItem::MaybeUninit)
    }) {
        return None;
    }
    path_local(check, receiver)
}

fn calls_prove_distinct_uninit(
    tcx: TyCtxt<'_>,
    ids: &[DefId],
    target: DefId,
    indexes: &BTreeSet<usize>,
) -> bool {
    struct Scan<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        target: DefId,
        indexes: &'a BTreeSet<usize>,
        valid: bool,
        destinations: HashSet<hir::HirId>,
        allowed_out_args: HashSet<hir::HirId>,
    }
    impl<'a, 'tcx> Scan<'a, 'tcx> {
        fn validate_call(&mut self, args: &[Expr<'tcx>]) {
            let mut locals = HashSet::new();
            for &index in self.indexes {
                let Some(arg) = args.get(index) else {
                    self.valid = false;
                    return;
                };
                let Some(local) = uninit_as_mut_ptr_local(self.tcx, self.check, arg) else {
                    self.valid = false;
                    return;
                };
                if !locals.insert(local) {
                    self.valid = false;
                    return;
                }
                self.destinations.insert(local);
                self.allowed_out_args.insert(arg.hir_id);
            }
        }
    }
    impl<'a, 'tcx> Visitor<'tcx> for Scan<'a, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if let E::Call(fun, args) = expr.kind
                && fn_def(self.check, fun) == Some(self.target)
            {
                self.validate_call(args);
                for arg in args {
                    self.visit_expr(arg);
                }
                return;
            }
            if let E::Path(path) = expr.kind
                && let Res::Def(kind, id) = self.check.qpath_res(&path, expr.hir_id)
                && matches!(kind, DefKind::Fn | DefKind::AssocFn)
                && id == self.target
            {
                // Taking the address or passing the function indirectly would
                // defeat the closed direct-call proof.
                self.valid = false;
            }
            intravisit::walk_expr(self, expr);
        }
    }

    for &owner in ids {
        if !owner.is_local() {
            continue;
        }
        let check = tcx.typeck(owner.expect_local());
        let body = tcx.hir_body_owned_by(owner.expect_local());
        let mut scan = Scan {
            tcx,
            check,
            target,
            indexes,
            valid: true,
            destinations: HashSet::new(),
            allowed_out_args: HashSet::new(),
        };
        scan.visit_expr(body.value);
        if !scan.valid {
            return false;
        }

        struct LocalUseScan<'a, 'tcx> {
            tcx: TyCtxt<'tcx>,
            check: &'a TypeckResults<'tcx>,
            destinations: &'a HashSet<hir::HirId>,
            allowed_out_args: &'a HashSet<hir::HirId>,
            valid: bool,
        }
        impl<'a, 'tcx> Visitor<'tcx> for LocalUseScan<'a, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if matches!(expr.kind, E::Closure(_)) && !self.destinations.is_empty() {
                    // Closure bodies have separate typeck results. Do not rely on
                    // capture resolution to notice a hidden read/write of the
                    // destination during argument evaluation.
                    self.valid = false;
                    return;
                }
                if self.allowed_out_args.contains(&expr.hir_id) {
                    return;
                }
                if let E::MethodCall(_, receiver, method_args, _) = expr.kind {
                    if method_args.is_empty()
                        && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    {
                        if maybe_uninit_as_mut_ptr(self.tcx, method)
                            && let Some(local) = path_local(self.check, receiver)
                            && self.destinations.contains(&local)
                        {
                            // Any other mutable raw pointer to the same object can
                            // be stored and obscure aliasing or argument-order uses.
                            self.valid = false;
                            return;
                        }
                        if maybe_uninit_assume_init(self.tcx, method)
                            && let Some(local) = path_local(self.check, receiver)
                            && self.destinations.contains(&local)
                        {
                            // Option writeback makes this read trap before the
                            // proven initialization instead of inventing a value.
                            return;
                        }
                    }
                }
                if let E::Path(path) = expr.kind
                    && let Res::Local(local) = self.check.qpath_res(&path, expr.hir_id)
                    && self.destinations.contains(&local)
                {
                    self.valid = false;
                    return;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut uses = LocalUseScan {
            tcx,
            check,
            destinations: &scan.destinations,
            allowed_out_args: &scan.allowed_out_args,
            valid: true,
        };
        uses.visit_expr(body.value);
        if !uses.valid {
            return false;
        }
    }
    true
}
