use super::*;

// Blood cannot declare a method-generic operation on a trait. When a
// visitor consumes an exclusive loan, bind the input and result types on a
// separate trait at the call site. The visitor still owns the dispatch.
#[derive(PartialEq)]
pub struct LoanOperation {
    pub site: hir::HirId,
    pub name: String,
    pub receiver: String,
    pub bound: String,
}

impl<'tcx> Lower<'_, 'tcx> {
    fn parameter_index(&self, expr: &Expr<'tcx>) -> Option<usize> {
        let E::Path(ref path) = expr.kind else {
            return None;
        };
        let Res::Local(id) = self.check.qpath_res(path, expr.hir_id) else {
            return None;
        };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        body.params
            .iter()
            .position(|p| matches!(p.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None) if key == id))
    }

    pub(super) fn loan_operation(
        &mut self,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        call: &'tcx Expr<'tcx>,
        capture: bool,
    ) -> Option<String> {
        let [receiver, loan] = *args else { return None };
        let tcx = self.tcx;
        let site = self.check.node_args(call.hir_id);
        let ty::Param(param) = *self.check.expr_ty(receiver).kind() else {
            return None;
        };
        let function = &self.program.functions[&self.key];
        let visitor = self.parameter_index(receiver)?;
        let generic = tcx.generics_of(method);
        let [input] = generic.own_params.as_slice() else {
            return None;
        };
        let signature = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if self.key.args.is_some()
            || signature.safety().is_unsafe()
            || signature.c_variadic()
            || !matches!(signature.inputs(), [this, data] if *this == tcx.types.self_param
                && matches!(data.kind(), ty::Param(p) if p.index == input.index))
            || !function.owned.contains(&visitor)
            || !function
                .traits
                .contains(&(tcx.trait_of_assoc(method)?, param.index))
            || !self.check.expr_adjustments(receiver).is_empty()
            || site.type_at(0) != self.check.expr_ty(receiver)
        {
            return None;
        }

        // Only forward the original mutable parameter, or the sole field
        // of a transparent wrapper with no destructor. No computed places,
        // overloaded derefs, aliases or user code at the loan boundary.
        let actual = site.get(input.index as usize)?.as_type()?;
        let (place, target) = match *actual.kind() {
            ty::Ref(_, inner, hir::Mutability::Mut) => {
                let base = if let E::Field(base, _) = loan.kind {
                    if crate::types::loan_wrapper_inner(tcx, self.check.expr_ty(base))? != inner {
                        return None;
                    }
                    base
                } else {
                    loan
                };
                (base, inner)
            }
            _ => (loan, crate::types::loan_wrapper_inner(tcx, actual)?),
        };
        let slot = self.parameter_index(place)?;
        let types = &self.program.types;
        let data = target.ty_adt_def()?;
        if !data.did().is_local()
            || data.has_dtor(tcx)
            || types.is_partial_view(target)
            || !function.effects.mutable.contains(&slot)
            || tcx.erase_and_anonymize_regions(actual)
                != tcx.erase_and_anonymize_regions(self.check.expr_ty(loan))
            || function.params[slot].1 != types.signature_type(target).ok()?
        {
            return None;
        }
        let output = normalized_signature(tcx, self.key).ok()?.output();
        let (value, error) = result_parts(tcx, output)?;
        let ty::Alias(_, projection) = value.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projection.kind else {
            return None;
        };
        if tcx.parent(def_id) != tcx.trait_of_assoc(method)?
            || projection.args.type_at(0) != site.type_at(0)
            || error.has_non_region_param()
            || types.borrowed(error)
            || tcx.erase_and_anonymize_regions(output)
                != tcx.erase_and_anonymize_regions(self.check.expr_ty(call))
        {
            return None;
        }
        let channel = function.error.as_ref()?;
        let name = format!("BaLoan_{}_{}", function.name, tcx.item_name(method));
        let operation = LoanOperation {
            site: call.hir_id,
            receiver: type_param_name(param.name, param.index),
            bound: format!(
                "{name}<{}, std.Result<{}, {}>>",
                function.params[slot].1,
                function.output,
                types.signature_type(error).ok()?
            ),
            name: name.clone(),
        };
        if self.unique_local(name.clone()) != name
            || self
                .loan_operations
                .iter()
                .any(|op| op.name == name && *op != operation)
        {
            return None;
        }
        self.loan_operations.push(operation);
        let invoke = format!(
            "{name}.invoke(move {}, mut {})",
            function.params[visitor].0, function.params[slot].0
        );
        if capture {
            Some(invoke)
        } else {
            Some(format!(
                "(match {invoke} {{ .Ok(baOk) => baOk, .Err(baErr) => {{ fail {channel} {{ value: baErr }} }} }})"
            ))
        }
    }
}
