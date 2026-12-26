use super::{Key, normalized_signature};
use crate::LangItem;
use hir::{
    self, Expr, ExprKind as E, PatKind,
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
    if tcx.def_kind(id) != DefKind::Fn || !tcx.fn_sig(id).skip_binder().safety().is_unsafe() {
        return None;
    }
    if !id.is_local() || tcx.generics_of(id).count() != 0 {
        return None;
    }
    let local = id.as_local()?;
    if tcx.effective_visibilities(()).is_exported(local)
        || tcx.codegen_fn_attrs(id).contains_extern_indicator()
    {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    if sig.c_variadic() {
        return None;
    }
    let mut params = BTreeSet::new();
    for (index, input) in sig.inputs().iter().enumerate() {
        if let ty::RawPtr(pointee, hir::Mutability::Mut) = *input.kind() {
            // Scalar pointees have no drop glue or references whose ownership
            // could escape through the raw memory representation.
            if !matches!(
                pointee.kind(),
                ty::Bool | ty::Char | ty::Int(..) | ty::Uint(..) | ty::Float(..)
            ) {
                return None;
            }
            params.insert(index);
        }
    }
    (!params.is_empty()).then_some(params)
}

fn fn_def<'tcx>(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>) -> Option<DefId> {
    let E::Path(ref path) = expr.kind else {
        return None;
    };
    let Res::Def(DefKind::Fn, id) = check.qpath_res(path, expr.hir_id) else {
        return None;
    };
    Some(id)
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

// Only straight-line bodies qualify. Reject all conditional execution,
// including short circuiting, let-else, and early exits inside write values.
fn body_writes(tcx: TyCtxt<'_>, id: DefId, indexes: &BTreeSet<usize>) -> bool {
    struct Writes<'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'tcx TypeckResults<'tcx>,
        params: HashSet<hir::HirId>,
        written: HashSet<hir::HirId>,
        invalid: bool,
    }
    impl<'tcx> Visitor<'tcx> for Writes<'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            match expr.kind {
                E::Call(fun, [dest, value])
                    if let Some(target) = fn_def(self.check, fun)
                        && self.tcx.is_diagnostic_item(
                            rustc_span::Symbol::intern("ptr_write"),
                            target,
                        )
                        && let Some(local) = path_local(self.check, dest)
                        && self.params.contains(&local) =>
                {
                    self.invalid |= !self.written.insert(local);
                    self.visit_expr(value);
                }
                E::Path(_)
                    if path_local(self.check, expr)
                        .is_some_and(|local| self.params.contains(&local)) =>
                {
                    self.invalid = true;
                }
                E::Closure(_)
                | E::If(..)
                | E::Match(..)
                | E::Loop(..)
                | E::Ret(_)
                | E::Break(..)
                | E::Continue(_)
                | E::Become(_)
                | E::InlineAsm(_) => self.invalid = true,
                E::Binary(op, ..) if op.node.is_lazy() => self.invalid = true,
                _ => intravisit::walk_expr(self, expr),
            }
        }
    }

    let owner = id.expect_local();
    let body = tcx.hir_body_owned_by(owner);
    let mut params = HashSet::new();
    for &index in indexes {
        let PatKind::Binding(_, binding, _, None) = body.params[index].pat.kind else {
            return false;
        };
        params.insert(binding);
    }
    let mut scan = Writes {
        tcx,
        check: tcx.typeck(owner),
        params,
        written: HashSet::new(),
        invalid: false,
    };
    scan.visit_expr(body.value);
    !scan.invalid && scan.written == scan.params
}

// Require the unadjusted receiver to be an owned local. Autoderef of
// different wrappers does not prove that the underlying storage differs.
fn uninit_local(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    expr: &Expr<'_>,
    name: &str,
) -> Option<hir::HirId> {
    let E::MethodCall(_, receiver, [], _) = expr.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(expr.hir_id)?;
    let owner = check.expr_ty(receiver).ty_adt_def()?;
    if !tcx.is_lang_item(owner.did(), LangItem::MaybeUninit)
        || tcx.item_name(method).as_str() != name
        || tcx.trait_of_assoc(method).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .skip_binder()
            .ty_adt_def()?
            != owner
    {
        return None;
    }
    path_local(check, receiver)
}

pub(crate) fn uninit_as_mut_ptr_local(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    expr: &Expr<'_>,
) -> Option<hir::HirId> {
    uninit_local(tcx, check, expr, "as_mut_ptr")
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
        other_uses: HashSet<hir::HirId>,
    }
    impl<'a, 'tcx> Visitor<'tcx> for Scan<'a, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if let E::Call(fun, args) = expr.kind
                && fn_def(self.check, fun) == Some(self.target)
            {
                let mut locals = HashSet::new();
                for (index, arg) in args.iter().enumerate() {
                    if self.indexes.contains(&index) {
                        let Some(local) = uninit_as_mut_ptr_local(self.tcx, self.check, arg) else {
                            self.valid = false;
                            return;
                        };
                        self.valid &= locals.insert(local);
                    } else {
                        self.visit_expr(arg);
                    }
                }
                self.valid &= locals.len() == self.indexes.len();
                self.destinations.extend(locals);
                return;
            }
            // Destination reads are checked Option extractions. Every other
            // use, including taking another address, can expose an alias.
            if uninit_local(self.tcx, self.check, expr, "assume_init").is_some() {
                return;
            }
            if let Some(local) = path_local(self.check, expr) {
                self.other_uses.insert(local);
            }
            if let E::Closure(closure) = expr.kind {
                // The visitor skips nested bodies. Account for captured
                // destinations even when the closure only borrows a field.
                for capture in self.tcx.closure_captures(closure.def_id) {
                    self.other_uses.insert(capture.get_root_variable());
                }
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

    let mut called = false;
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
            other_uses: HashSet::new(),
        };
        scan.visit_expr(body.value);
        called |= !scan.destinations.is_empty();
        // A call inside a closure cannot prove exclusive use of storage
        // captured from an enclosing body.
        if !scan.valid
            || (!scan.destinations.is_empty() && tcx.def_kind(owner) == DefKind::Closure)
            || !scan.destinations.is_disjoint(&scan.other_uses)
        {
            return false;
        }
    }
    called
}
