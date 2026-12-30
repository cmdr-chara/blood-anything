use super::*;

impl<'tcx> Types<'tcx> {
    // Recognize only a whole getter body, so there is no other operation
    // between acquiring and dropping the guard. The accessor must itself
    // be exactly `self.field.borrow()`, with no user code or custom deref.
    pub fn cell_read(
        &self,
        body: &'tcx hir::Body<'tcx>,
    ) -> Option<(hir::HirId, &'tcx hir::Expr<'tcx>, Option<Symbol>)> {
        if let Some(read) = self.rc_cell_read(body) {
            return Some((read.field, read.receiver, None));
        }
        let (binding, tail) = getter_tail(body)?;
        let check = self.tcx.typeck_body(body.id());
        let operation = match tail.kind {
            E::Unary(hir::UnOp::Not, operand) if check.expr_ty(operand).is_bool() => operand,
            _ => tail,
        };
        let mut text = false;
        let mut read = match operation.kind {
            E::MethodCall(_, field, args, _) if matches!(field.kind, E::Field(..)) => {
                let tcx = self.tcx;
                let def = check.expr_ty(field).ty_adt_def()?;
                if !tcx.is_lang_item(def.did(), LangItem::String) {
                    return None;
                }
                let method = check.type_dependent_def_id(operation.hir_id)?;
                if let Some(tr) = tcx.trait_of_assoc(method) {
                    if !args.is_empty() || !tcx.is_lang_item(tr, LangItem::Clone) {
                        return None;
                    }
                } else {
                    // Only standard inherent observers with literal arguments.
                    // An arbitrary pattern can execute user code under the loan.
                    let owner = tcx
                        .type_of(tcx.impl_of_assoc(method)?)
                        .instantiate_identity()
                        .skip_normalization();
                    if !matches!(owner.kind(), ty::Str) && owner.ty_adt_def() != Some(def) {
                        return None;
                    }
                    match (tcx.item_name(method).as_str(), args) {
                        ("is_empty" | "len", []) => (),
                        ("contains" | "starts_with" | "ends_with", [literal])
                            if matches!(literal.kind, E::Lit(_)) =>
                        {
                            ()
                        }
                        _ => return None,
                    }
                }
                text = true;
                field
            }
            E::Cast(value, _) => value,
            E::Binary(_, value, rhs)
                if check.expr_ty(value).is_primitive() && matches!(rhs.kind, E::Lit(_)) =>
            {
                value
            }
            _ => operation,
        };
        // Copy the complete projected field before any further field access.
        // Only built-in projections can be evaluated after releasing the guard.
        while let E::Field(base, _) = read.kind
            && matches!(base.kind, E::Field(..))
            && check.expr_adjustments(base).is_empty()
        {
            read = base;
        }
        let E::Field(guard, field) = read.kind else {
            return None;
        };
        let field_ty = check.expr_ty(read);
        if !text && !self.is_copy(field_ty) || field_ty.walk().any(|arg| arg.as_region().is_some())
        {
            return None;
        }
        let (receiver, cell) = self.cell_guard(body, binding, guard, field.name, "borrow")?;
        Some((read.hir_id, receiver, Some(cell)))
    }
}
