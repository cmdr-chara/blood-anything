use super::{E, Expr, Key, Res, normalized_signature, wide_int};
use crate::program::strip_trivial_hir;
use crate::types::Types;
use hir::def_id::DefId;
use rustc_middle::mir;
use rustc_middle::ty::{self, Ty, TypeckResults};

// An unsafe dependency is eligible only for a straight-line shared
// read. The only permitted unsafe callee is the inherent slice method,
// whose range is checked by eval_block. All calls, drops and layout
// conversions still have to pass the structured evaluator.
pub(super) fn shared_range_reader<'tcx>(
    types: &Types<'tcx>,
    body: &mir::Body<'tcx>,
    inputs: &[Ty<'tcx>],
    output: Ty<'tcx>,
) -> bool {
    let tcx = types.tcx;
    let [source, indices @ ..] = inputs else {
        return false;
    };
    if !matches!(source.kind(), ty::Ref(_, _, hir::Mutability::Not))
        || !indices
            .iter()
            .all(|t| matches!(t.kind(), ty::Uint(_)) && !wide_int(*t))
        || !types.is_copy(output)
        || super::transparent::transparent_array(tcx, output).is_none()
    {
        return false;
    }
    let mut range_read = false;
    for data in body.basic_blocks.iter() {
        match &data.terminator().kind {
            mir::TerminatorKind::Call { func, .. } => {
                let ty::FnDef(method, _) = *func.ty(&body.local_decls, tcx).kind() else {
                    return false;
                };
                if crate::program::inherent_slice_method(tcx, method, &["get_unchecked"]) {
                    range_read = true;
                } else if tcx.fn_sig(method).skip_binder().safety().is_unsafe() {
                    return false;
                }
            }
            mir::TerminatorKind::Return
            | mir::TerminatorKind::Goto { .. }
            | mir::TerminatorKind::Assert { .. } => {}
            _ => return false,
        }
    }
    range_read
}

// Allow a private unsafe expression wrapper to use the ordinary lowerer
// only when every unsafe operation is an external shared range read. The
// lowerer must then interpret the full dependency MIR, including bounds,
// before the wrapper or any caller can be emitted.
pub(crate) fn shared_read_wrapper<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    sig: ty::FnSig<'tcx>,
) -> bool {
    let tcx = types.tcx;
    let [source, rest @ ..] = sig.inputs() else {
        return false;
    };
    if tcx.visibility(id).is_public()
        || tcx.generics_of(id).count() != 0
        || !matches!(source.kind(), ty::Ref(_, _, hir::Mutability::Not))
        || !rest.iter().all(|ty| match ty.kind() {
            ty::Tuple(fields) => fields.iter().all(|field| field.is_integral()),
            _ => ty.is_integral(),
        })
        || !(sig.output().is_integral()
            || matches!(sig.output().kind(), ty::Array(element, _) if element.is_integral()))
    {
        return false;
    }
    let local = id.expect_local();
    let mut proof = ReadWrapper {
        types,
        check: tcx.typeck(local),
        env: ty::TypingEnv::post_analysis(tcx, id),
        has_read: false,
    };
    proof.accepts(tcx.hir_body_owned_by(local).value) && proof.has_read
}

struct ReadWrapper<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    has_read: bool,
}

impl<'tcx> ReadWrapper<'_, 'tcx> {
    fn accepts(&mut self, expr: &'tcx Expr<'tcx>) -> bool {
        let expr = strip_trivial_hir(expr);
        match expr.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Lit(_) => self.check.expr_ty(expr).is_integral(),
            E::Array(items) => items.iter().all(|item| self.accepts(item)),
            E::Field(base, _) => {
                matches!(self.check.expr_ty(base).kind(), ty::Tuple(_)) && self.accepts(base)
            }
            E::Cast(value, _) => {
                self.check.expr_ty(value).is_integral()
                    && self.check.expr_ty(expr).is_integral()
                    && self.accepts(value)
            }
            E::Binary(_, left, right) => {
                self.check.type_dependent_def_id(expr.hir_id).is_none()
                    && self.accepts(left)
                    && self.accepts(right)
            }
            E::Index(base, index, _) => self.accepts(base) && self.accepts(index),
            E::MethodCall(_, receiver, args, _) => {
                if !self.accepts(receiver) || !args.iter().all(|arg| self.accepts(arg)) {
                    return false;
                }
                let Some(method) = self.check.type_dependent_def_id(expr.hir_id) else {
                    return false;
                };
                let tcx = self.types.tcx;
                let Ok(Some(target)) = ty::Instance::try_resolve(
                    tcx,
                    self.env,
                    method,
                    self.check.node_args(expr.hir_id),
                ) else {
                    return false;
                };
                let id = target.def_id();
                if id.is_local() || !tcx.is_mir_available(id) {
                    return false;
                }
                let key = Key {
                    id,
                    args: Some(target.args),
                    array_views: 0,
                };
                let Ok(sig) = normalized_signature(tcx, key) else {
                    return false;
                };
                if !sig.safety().is_unsafe()
                    || !shared_range_reader(
                        self.types,
                        tcx.optimized_mir(id),
                        sig.inputs(),
                        sig.output(),
                    )
                {
                    return false;
                }
                self.has_read = true;
                true
            }
            _ => false,
        }
    }
}
