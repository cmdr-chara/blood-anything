//! An immutable Rc<RefCell<_>> getter can take a checked snapshot from the
//! host. Some is the payload at try_borrow, None is a conflicting borrow.
//! The allocation, guard and any drop glue stay in Rust.

use super::{E, Types, getter_tail, local_path};
use rustc_middle::ty;
use rustc_span::sym;

pub struct SnapshotRead<'tcx> {
    pub receiver: &'tcx hir::Expr<'tcx>,
    pub field: hir::HirId,
    pub input: String,
}

impl<'tcx> Types<'tcx> {
    pub(super) fn rc_cell_read(&self, body: &'tcx hir::Body<'tcx>) -> Option<SnapshotRead<'tcx>> {
        let (binding, tail) = getter_tail(body)?;
        let E::Field(guard, field) = tail.kind else {
            return None;
        };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let (receiver, payload) = self.rc_borrow(body, binding, guard, "borrow")?;
        let state = payload.ty_adt_def()?;
        let env = ty::TypingEnv::post_analysis(tcx, binding.owner.def_id);
        let value = check.expr_ty(tail);
        if check.expr_ty_adjusted(guard) != payload
            || !state.is_struct()
            || state.has_dtor(tcx)
            || !tcx.type_is_copy_modulo_regions(env, value)
            || value.walk().any(|arg| arg.as_region().is_some())
            || !self.view_field(value, env)
            || !check.expr_adjustments(tail).is_empty()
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
        let ty::Adt(cell, args) = *self.rc_target(rc)?.kind() else {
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
        Some((receiver, args.type_at(0)))
    }
}
