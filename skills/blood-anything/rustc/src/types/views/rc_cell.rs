//! An immutable Rc<RefCell<_>> getter can take a checked snapshot from the
//! host. Some is the payload at try_borrow, None is a conflicting borrow.
//! The allocation, guard and any drop glue stay in Rust.

use super::{E, Types, getter_tail, local_path};
use rustc_ast::LitKind;
use rustc_middle::ty;
use rustc_span::sym;

pub struct SnapshotRead<'tcx> {
    pub receiver: &'tcx hir::Expr<'tcx>,
    pub field: hir::HirId,
    pub input: String,
}

// With overflowing_literals allowed, Rust may truncate an integer or round
// a float to infinity. Blood rejects the original magnitude in either case.
pub(crate) fn snapshot_literal<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    ty: ty::Ty<'tcx>,
    kind: LitKind,
) -> bool {
    match kind {
        LitKind::Int(n, _) => ty
            .numeric_min_and_max_as_bits(tcx)
            .is_some_and(|(_, max)| n.get() <= max),
        LitKind::Float(n, _) => {
            let text = n.as_str().replace('_', "");
            match ty.kind() {
                ty::Float(ty::FloatTy::F32) => text.parse::<f32>().is_ok_and(f32::is_finite),
                ty::Float(ty::FloatTy::F64) => text.parse::<f64>().is_ok_and(f64::is_finite),
                _ => false,
            }
        }
        LitKind::Bool(_) | LitKind::Char(_) | LitKind::Byte(_) => true,
        _ => false,
    }
}

// Follow one unconditional read through built-in scalar operations. A literal
// on either side cannot observe the borrow. Leave the surrounding expression
// to normal lowering so the snapshot check stays at the field access.
pub(crate) fn snapshot_field<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    check: &ty::TypeckResults<'tcx>,
    expr: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    scalar_source(tcx, check, expr, |e| matches!(e.kind, E::Field(..)))
}

pub(crate) fn scalar_source<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    check: &ty::TypeckResults<'tcx>,
    mut expr: &'tcx hir::Expr<'tcx>,
    found: impl Fn(&hir::Expr<'tcx>) -> bool,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::{BinOpKind, UnOp};

    while !found(expr) {
        if !check.expr_adjustments(expr).is_empty()
            || check.type_dependent_def_id(expr.hir_id).is_some()
        {
            return None;
        }
        expr = match expr.kind {
            E::Unary(UnOp::Not, value) if check.expr_ty(value).is_primitive() => value,
            E::Unary(UnOp::Neg, value) if check.expr_ty(value).is_floating_point() => value,
            E::Cast(value, _)
                if check.expr_ty(value).is_primitive() && check.expr_ty(expr).is_numeric() =>
            {
                value
            }
            E::Binary(op, left, right) => {
                let ty = check.expr_ty(left);
                if !ty.is_primitive() || ty != check.expr_ty(right) {
                    return None;
                }
                let float_op = ty.is_floating_point()
                    && matches!(op.node, BinOpKind::Add | BinOpKind::Sub | BinOpKind::Mul);
                if !op.node.is_comparison() && !float_op {
                    return None;
                }
                match (left.kind, right.kind) {
                    (E::Lit(lit), _) if snapshot_literal(tcx, ty, lit.node) => right,
                    (_, E::Lit(lit)) if snapshot_literal(tcx, ty, lit.node) => left,
                    _ => return None,
                }
            }
            _ => return None,
        };
    }
    Some(expr)
}

impl<'tcx> Types<'tcx> {
    pub(super) fn rc_cell_read(&self, body: &'tcx hir::Body<'tcx>) -> Option<SnapshotRead<'tcx>> {
        let (binding, tail) = getter_tail(body)?;
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        // String::clone returns owned bytes. The field lowering clones the
        // text from a checked snapshot, so no loan escapes the getter.
        let (tail, cloned_text) = match tail.kind {
            E::MethodCall(_, field, [], _) if matches!(field.kind, E::Field(..)) => {
                let method = check.type_dependent_def_id(tail.hir_id)?;
                let def = check.expr_ty(field).ty_adt_def()?;
                if !tcx.is_lang_item(method, crate::LangItem::CloneFn)
                    || !tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || check.expr_ty(tail) != check.expr_ty(field)
                {
                    return None;
                }
                (field, true)
            }
            _ => (snapshot_field(tcx, check, tail)?, false),
        };
        let E::Field(guard, field) = tail.kind else {
            return None;
        };
        let (receiver, payload) = self.rc_borrow(body, binding, guard, "borrow")?;
        let state = payload.ty_adt_def()?;
        let env = ty::TypingEnv::post_analysis(tcx, binding.owner.def_id);
        let value = check.expr_ty(tail);
        if check.expr_ty_adjusted(guard) != payload
            || !state.is_struct()
            || state.has_dtor(tcx)
            || (!cloned_text
                && (!tcx.type_is_copy_modulo_regions(env, value)
                    || !check.expr_adjustments(tail).is_empty()))
            || value.walk().any(|arg| arg.as_region().is_some())
            || !self.view_field(value, env)
        {
            return None;
        }
        let id = state.did();
        let snapshot = if self.names.contains_key(&id) && self.view_field(payload, env) {
            self.signature_type(payload).ok()?
        } else {
            if self.views.get(&id)?.fields.get(&field.name) != Some(&None) {
                return None;
            }
            self.view_type(id, payload).ok()?
        };
        Some(SnapshotRead {
            receiver,
            field: tail.hir_id,
            input: format!("Option<{snapshot}>"),
        })
    }

    pub(super) fn rc_borrow(
        &self,
        body: &'tcx hir::Body<'tcx>,
        binding: hir::HirId,
        guard: &'tcx hir::Expr<'tcx>,
        method: &str,
    ) -> Option<(&'tcx hir::Expr<'tcx>, ty::Ty<'tcx>)> {
        let E::MethodCall(_, handle, [], _) = guard.kind else {
            return None;
        };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let (receiver, rc) = match handle.kind {
            E::Field(base, _) => {
                // The snapshot carries no field selector. Only accept a
                // single-field wrapper with no competing representation.
                let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
                    return None;
                };
                let def = owner.ty_adt_def()?;
                if !def.is_struct()
                    || def.non_enum_variant().fields.len() != 1
                    || def.has_dtor(tcx)
                    || self.names.contains_key(&def.did())
                    || self.views.contains_key(&def.did())
                    || check.expr_ty_adjusted(base) != owner
                {
                    return None;
                }
                (base, check.expr_ty(handle))
            }
            _ => {
                let ty::Ref(_, rc, hir::Mutability::Not) = *check.expr_ty(handle).kind() else {
                    return None;
                };
                (handle, rc)
            }
        };
        if !local_path(receiver, binding) {
            return None;
        }
        let payload = self.rc_guard_payload(check, guard, rc, method)?;
        Some((receiver, payload))
    }

    pub(crate) fn rc_guard_payload(
        &self,
        check: &ty::TypeckResults<'tcx>,
        guard: &'tcx hir::Expr<'tcx>,
        rc: ty::Ty<'tcx>,
        method: &str,
    ) -> Option<ty::Ty<'tcx>> {
        self.cell_guard_payload(check, guard, self.rc_target(rc)?, method)
    }

    pub(crate) fn cell_guard_payload(
        &self,
        check: &ty::TypeckResults<'tcx>,
        guard: &'tcx hir::Expr<'tcx>,
        cell: ty::Ty<'tcx>,
        method: &str,
    ) -> Option<ty::Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Adt(cell, args) = *cell.kind() else {
            return None;
        };
        let borrow = check.type_dependent_def_id(guard.hir_id)?;
        let implementation = tcx.impl_of_assoc(borrow)?;
        if !tcx.is_diagnostic_item(sym::RefCell, cell.did())
            || tcx.trait_of_assoc(borrow).is_some()
            || tcx.item_name(borrow).as_str() != method
            || tcx
                .type_of(implementation)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()?
                .did()
                != cell.did()
        {
            return None;
        }
        Some(args.type_at(0))
    }
}
