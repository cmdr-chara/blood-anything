//! A provider executes one whole statement on the original Arc<Mutex<T>>.
//! It must catch unwind outside the guard scope. A panic in the method then
//! poisons the mutex before the provider reports failure to Blood.
use super::*;
use rustc_span::Symbol;

// Arguments cross the boundary before lock acquisition. Only inert copies
// can move across a possibly blocking or panicking lock().unwrap().
fn copy_value(ty: Ty<'_>) -> bool {
    match *ty.kind() {
        ty::Array(element, _) => scalar(element),
        ty::Tuple(fields) => fields.iter().all(copy_value),
        _ => scalar(ty),
    }
}

fn operand<'tcx>(check: &TypeckResults<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    check.expr_adjustments(expr).is_empty()
        && copy_value(check.expr_ty(expr))
        && match expr.kind {
            E::Path(ref path) => matches!(check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Lit(_) => true,
            E::Array(items) | E::Tup(items) => items.iter().all(|item| operand(check, item)),
            _ => false,
        }
}

impl<'tcx> Proof<'_, 'tcx> {
    fn deref_borrow(
        &self,
        expr: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        mode: hir::Mutability,
    ) -> bool {
        let [deref, borrow] = self.check.expr_adjustments(expr) else {
            return false;
        };
        matches!(&deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl == mode)
            && deref.target == target
            && matches!(borrow.kind, Adjust::Borrow(_))
            && matches!(*borrow.target.kind(), ty::Ref(_, ty, m) if ty == target && m == mode)
    }

    fn guard(&self, field: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let tcx = self.types.tcx;
        let check = self.check;
        let arc = check.expr_ty(field);
        let mutex = self.types.shared_handle_target(arc)?;
        let ty::Adt(def, params) = *mutex.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Arc, arc.ty_adt_def()?.did())
            || !tcx.is_diagnostic_item(Symbol::intern("Mutex"), def.did())
            || !self.deref_borrow(field, mutex, hir::Mutability::Not)
        {
            return None;
        }
        let data = params.type_at(0);
        let (lock, []) = parent_method(tcx, field)? else {
            return None;
        };
        let (unwrap, []) = parent_method(tcx, lock)? else {
            return None;
        };
        let inherent = |expr: &Expr<'_>, owner: Ty<'tcx>, name: &str| {
            let id = check.type_dependent_def_id(expr.hir_id)?;
            (tcx.trait_of_assoc(id).is_none()
                && tcx
                    .type_of(tcx.impl_of_assoc(id)?)
                    .skip_binder()
                    .ty_adt_def()
                    == owner.ty_adt_def()
                && tcx.item_name(id).as_str() == name)
                .then_some(())
        };
        let result = check.expr_ty(lock);
        let (guard, _) = result_parts(tcx, result)?;
        inherent(lock, mutex, "lock")?;
        inherent(unwrap, result, "unwrap")?;
        let ty::Adt(guard_def, args) = *guard.kind() else {
            return None;
        };
        (tcx.is_diagnostic_item(Symbol::intern("MutexGuard"), guard_def.did())
            && args.types().next() == Some(data)
            && check.expr_adjustments(lock).is_empty()
            && check.expr_ty(unwrap) == guard)
            .then_some((unwrap, data))
    }

    pub(super) fn locked(&mut self, field: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        let (guard, data) = self.guard(field)?;
        let (call, args) = parent_method(tcx, guard)?;
        // Sibling expressions could observe a live guard. Even a tail
        // expression can outlive a local destructor in older Rust editions.
        if !matches!(tcx.parent_hir_node(call.hir_id), hir::Node::Stmt(stmt)
            if matches!(stmt.kind, StmtKind::Semi(_)))
            || !check.expr_ty(call).is_unit()
            || !check.expr_adjustments(call).is_empty()
            || !args.iter().all(|arg| operand(check, arg))
        {
            return None;
        }
        let method = check.type_dependent_def_id(call.hir_id)?;
        let subst = check.node_args(call.hir_id);
        if !subst.is_empty()
            || tcx.trait_of_assoc(method).is_some()
            || !tcx.visibility(method).is_public()
            || track_caller(tcx, method)
            || tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder() != data
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.body.value.hir_id.owner.def_id);
        let instance = ty::Instance::try_resolve(tcx, env, method, subst).ok()??;
        let sig = tcx.fn_sig(method).skip_binder().skip_binder();
        let (receiver, inputs) = sig.inputs().split_first()?;
        let ty::Ref(_, target, mode) = *receiver.kind() else {
            return None;
        };
        if sig.safety().is_unsafe()
            || !matches!(instance.def, ty::InstanceKind::Item(id) if id == method)
            || target != data
            || !self.deref_borrow(guard, data, mode)
            || inputs.len() != args.len()
            || !inputs
                .iter()
                .zip(args)
                .all(|(&ty, arg)| ty == check.expr_ty(arg))
        {
            return None;
        }
        self.slots.operations.insert(
            call.hir_id,
            Slot {
                field: Location::Direct(check.field_index(field.hir_id).as_usize()),
                ty: check.expr_ty(call),
                action: Action::Locked(method, args),
            },
        );
        Some(())
    }
}
