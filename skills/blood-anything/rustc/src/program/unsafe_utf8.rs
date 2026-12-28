use crate::LangItem;
use crate::types::Types;
use hir::{
    Expr, ExprKind as E,
    Mutability::Not,
    UnOp,
    def::DefKind,
    def::Res,
    def_id::DefId,
    intravisit::{self, Visitor},
};
use rustc_middle::ty::{self, TyCtxt, TypeckResults};
use rustc_span::sym;

// The shared slice reference carries both the data and the length. Both
// raw casts must preserve that length, with the only element change being
// MaybeUninit<u8> -> u8. Never materialize a raw pointer in Blood.
pub(crate) fn byte_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    bytes: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
    let E::AddrOf(hir::BorrowKind::Ref, Not, deref) = bytes.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, raw) = deref.kind else {
        return None;
    };
    let E::Cast(uninit, _) = raw.kind else {
        return None;
    };
    let E::Cast(source, _) = uninit.kind else {
        return None;
    };
    let ty::RawPtr(output, Not) = *check.expr_ty(raw).kind() else {
        return None;
    };
    let ty::RawPtr(input, Not) = *check.expr_ty(uninit).kind() else {
        return None;
    };
    let ty::Ref(_, original, Not) = *check.expr_ty(source).kind() else {
        return None;
    };
    let ty::Slice(element) = *original.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *element.kind() else {
        return None;
    };
    (original == input
        && tcx.is_lang_item(def.did(), LangItem::MaybeUninit)
        && args.type_at(0) == tcx.types.u8
        && matches!(*output.kind(), ty::Slice(byte) if byte == tcx.types.u8))
    .then_some(source)
}

pub(crate) fn unchecked_range<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
    let E::MethodCall(_, table, [range], _) = expr.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(expr.hir_id)?;
    if !crate::program::inherent_slice_method(tcx, method, &["get_unchecked"])
        || !matches!(check.expr_ty(expr).kind(), ty::Ref(_, inner, Not) if inner.is_slice())
    {
        return None;
    }
    let range_def = check.expr_ty(range).ty_adt_def()?.did();
    (tcx.is_lang_item(range_def, LangItem::Range)
        || tcx.is_lang_item(range_def, LangItem::RangeFrom)
        || tcx.is_lang_item(range_def, LangItem::RangeFull))
    .then_some((table, range))
}

// A read-only unchecked slice element access is a checked access in Blood.
// Out-of-range input is already UB at the Rust unsafe operation, so the
// bounds trap is a sound refinement while every in-range access is exact.
pub(crate) fn unchecked_element<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
    let E::MethodCall(_, table, [index], _) = expr.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(expr.hir_id)?;
    let name = match check.expr_ty(expr).kind() {
        ty::Ref(_, _, Not) => "get_unchecked",
        ty::Ref(_, _, hir::Mutability::Mut) => "get_unchecked_mut",
        _ => return None,
    };
    if !crate::program::inherent_slice_method(tcx, method, &[name])
        || check.expr_ty(index) != tcx.types.usize
    {
        return None;
    }
    Some((table, index))
}

// An unsafe function can use the checked conversion and checked slice
// ranges or elements. Inspect the source of each conversion recursively,
// skipping only the casts and dereference that byte_source has already proved.
pub(super) fn proven(types: &Types<'_>, id: DefId) -> bool {
    proven_inner(types, id, &mut Vec::new())
}

fn proven_inner<'a, 'tcx>(
    types: &'a Types<'tcx>,
    id: DefId,
    visiting: &'a mut Vec<DefId>,
) -> bool {
    let tcx = types.tcx;
    if visiting.contains(&id) {
        return false;
    }
    let Some(local) = id.as_local() else {
        return false;
    };
    // An unsafe associated function can name a required trait method.
    // Its declaration has no HIR body and cannot establish local safety.
    let Some(body) = tcx.hir_maybe_body_owned_by(local) else {
        return false;
    };
    visiting.push(id);
    struct Scan<'a, 'tcx> {
        types: &'a Types<'tcx>,
        env: ty::TypingEnv<'tcx>,
        check: &'tcx TypeckResults<'tcx>,
        shared_inputs: bool,
        visiting: &'a mut Vec<DefId>,
        valid: bool,
    }
    impl<'tcx> Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if !self.valid {
                return;
            }
            let tcx = self.types.tcx;
            match expr.kind {
                E::Call(fun, args) => {
                    let callee_ty = self.check.expr_ty(fun);
                    if let ty::FnDef(callee, _) = *callee_ty.kind() {
                        if tcx.fn_sig(callee).skip_binder().safety().is_unsafe() {
                            if tcx.is_diagnostic_item(sym::str_from_utf8_unchecked, callee)
                                && matches!(fun.kind, E::Path(_))
                                && let [bytes] = args
                                && let Some(source) = byte_source(tcx, self.check, bytes)
                            {
                                self.visit_expr(source);
                            } else if callee.is_local()
                                && proven_inner(self.types, callee, self.visiting)
                            {
                                for arg in args {
                                    self.visit_expr(arg);
                                }
                            } else {
                                self.valid = false;
                            }
                            return;
                        }
                    } else if !match self.check.expr_ty_adjusted(fun).peel_refs().kind() {
                        ty::FnPtr(_, header) => !header.safety().is_unsafe(),
                        ty::Param(_) | ty::Closure(..) => true,
                        _ => false,
                    } {
                        self.valid = false;
                        return;
                    }
                }
                E::MethodCall(_, receiver, ..)
                    if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                        && tcx.fn_sig(method).skip_binder().safety().is_unsafe() =>
                {
                    if unchecked_range(tcx, self.check, expr).is_none()
                        && unchecked_element(tcx, self.check, expr).is_none()
                        && !((self.shared_inputs
                            || matches!(self.check.expr_ty(receiver).kind(), ty::Ref(_, _, Not)))
                            && crate::lower::shared_read_call(self.types, self.check, self.env, expr))
                    {
                        // A trait declaration alone cannot prove an unsafe
                        // wrapper. Check the selected local body or require
                        // the external trait body for the MIR lowerer.
                        let Ok(Some(instance)) = ty::Instance::try_resolve(
                            tcx, self.env, method, self.check.node_args(expr.hir_id),
                        ) else {
                            self.valid = false;
                            return;
                        };
                        let target = instance.def_id();
                        self.valid = if target.is_local() {
                            proven_inner(self.types, target, self.visiting)
                        } else {
                            tcx.trait_of_assoc(method).is_some() && tcx.is_mir_available(target)
                        };
                    }
                }
                E::Cast(source, _)
                    if self.check.expr_ty(source).is_numeric()
                        && self.check.expr_ty(expr).is_numeric() => {}
                E::Closure(_) | E::Cast(..) | E::InlineAsm(_) => self.valid = false,
                E::Unary(UnOp::Deref, ptr) if self.check.expr_ty(ptr).is_raw_ptr() => {
                    self.valid = false
                }
                E::Field(base, _)
                    if self
                        .check
                        .expr_ty(base)
                        .peel_refs()
                        .ty_adt_def()
                        .is_some_and(|d| d.is_union()) =>
                {
                    self.valid = false
                }
                E::Path(path)
                    if matches!(
                        self.check.qpath_res(&path, expr.hir_id),
                        Res::Def(DefKind::Static { .. }, _)
                    ) =>
                {
                    self.valid = false
                }
                _ => {}
            }
            intravisit::walk_expr(self, expr);
        }
    }
    // A read through an implicit reborrow of &mut T is not proof that
    // the wrapper only reads shared data.
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    let shared_inputs = matches!(sig.inputs().first(), Some(ty) if matches!(ty.kind(), ty::Ref(_, _, Not)))
        && !sig.inputs().iter().any(|input| input.is_mutable_ptr());
    let mut scan = Scan {
        shared_inputs,
        types,
        env: ty::TypingEnv::post_analysis(tcx, id),
        check: tcx.typeck(local),
        visiting,
        valid: true,
    };
    scan.visit_expr(body.value);
    let valid = scan.valid;
    drop(scan);
    visiting.pop();
    valid
}
