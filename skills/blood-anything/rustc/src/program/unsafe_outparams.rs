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

fn maybe_uninit_as_mut_ptr(tcx: TyCtxt<'_>, method: DefId) -> bool {
    if tcx.item_name(method).as_str() != "as_mut_ptr" {
        return false;
    }
    let Some(implementation) = tcx.impl_of_assoc(method) else {
        return false;
    };
    if !matches!(
        tcx.def_kind(implementation),
        DefKind::Impl { of_trait: false }
    ) {
        return false;
    }
    let owner = tcx.type_of(implementation).skip_binder();
    owner
        .ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::MaybeUninit))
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
        seen: bool,
    }
    impl<'a, 'tcx> Scan<'a, 'tcx> {
        fn distinct_outputs(&self, args: &[Expr<'tcx>]) -> bool {
            let mut locals = HashSet::new();
            self.indexes.iter().all(|&index| {
                let Some(arg) = args.get(index) else {
                    return false;
                };
                let E::MethodCall(_, receiver, [], _) = arg.kind else {
                    return false;
                };
                // Check the unadjusted receiver. Autoderef of two different
                // pointer wrappers would not prove distinct storage.
                self.check
                    .type_dependent_def_id(arg.hir_id)
                    .is_some_and(|method| maybe_uninit_as_mut_ptr(self.tcx, method))
                    && self
                        .check
                        .expr_ty(receiver)
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::MaybeUninit))
                    && path_local(self.check, receiver).is_some_and(|local| locals.insert(local))
            })
        }
    }
    impl<'a, 'tcx> Visitor<'tcx> for Scan<'a, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if let E::Call(fun, args) = expr.kind
                && fn_def(self.check, fun) == Some(self.target)
            {
                self.seen = true;
                self.valid &= self.distinct_outputs(args);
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
            seen: false,
        };
        scan.visit_expr(body.value);
        called |= scan.seen;
        if !scan.valid {
            return false;
        }
    }
    called
}
