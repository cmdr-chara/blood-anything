//! A local wrapper carrying a mutable field loan and an integer counter
//! can be kept in two places. Re-lower each method over those places so
//! both continue to receive writes on every early return and failure path.
use super::*;
use crate::program::{Function, builtin_reborrow};

pub(super) struct Loan {
    pub(super) place: String,
    data: String,
    counter: String,
    unit: String,
}

struct Fields<'a, 'tcx> {
    check: &'tcx TypeckResults<'tcx>,
    receiver: hir::HirId,
    loan: &'a Loan,
    data: String,
    counter: String,
    sites: HashMap<hir::HirId, String>,
    invalid: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for Fields<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let this = |x: &Expr<'tcx>| {
            matches!(x.kind, E::Path(ref path)
            if self.check.qpath_res(path, x.hir_id) == Res::Local(self.receiver))
        };
        if let E::Field(base, field) = e.kind
            && this(base)
            && builtin_reborrow(self.check.expr_adjustments(base))
        {
            if ident(field) == self.loan.counter {
                self.sites.insert(e.hir_id, self.counter.clone());
            } else if ident(field) == self.loan.data
                && !self.check.expr_adjustments(e).is_empty()
                && builtin_reborrow(self.check.expr_adjustments(e))
            {
                self.sites.insert(e.hir_id, self.data.clone());
            } else {
                self.invalid = true;
            }
        } else if this(e) || matches!(e.kind, E::Closure(..)) {
            self.invalid = true;
        } else {
            intravisit::walk_expr(self, e);
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn bind_counted_loan(
        &mut self,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::Call(fun, [arg]) = init.kind else {
            return Ok(false);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(false);
        };
        let Some((data, counter, initial)) = self
            .program
            .functions
            .get(&Key::original(id))
            .and_then(|f| f.stateful_reborrow.as_ref())
        else {
            return Ok(false);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, field) = arg.kind else {
            return Ok(false);
        };
        let E::Field(base, _) = field.kind else {
            return Ok(false);
        };
        let ty::Adt(def, args) = *self.check.expr_ty(init).kind() else {
            return Ok(false);
        };
        if !matches!(fun.kind, E::Path(_))
            || !self.fixed_local(base)
            || !self.key.is_original()
            || self.origin(base).is_none()
            || !matches!(self.check.expr_ty(field).kind(), ty::Param(_))
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || !builtin_reborrow(self.check.expr_adjustments(arg))
            || !self.check.expr_adjustments(field).is_empty()
            || !self.check.expr_adjustments(init).is_empty()
        {
            return Ok(false);
        }
        let state = def
            .all_fields()
            .find(|f| ident(f.name) == *counter)
            .ok_or("missing loan counter")?
            .ty(self.tcx, args)
            .skip_normalization();
        if !state.is_integral() || wide_int(state) {
            return Ok(false);
        }
        let unit = self.ty(state)?;
        let place = self.expr(field)?;
        let root = self.place_root(base).ok_or("counter owner")?;
        self.aliases.insert(key, root);
        lines.push(format!("let {}: {unit} = {initial}", self.local_name(key)));
        self.counted_loans.insert(
            key,
            Loan {
                place,
                data: data.clone(),
                counter: counter.clone(),
                unit,
            },
        );
        Ok(true)
    }

    pub(super) fn counted_helper(
        &self,
        key: Key<'tcx>,
        receive: &'tcx Expr<'tcx>,
        loan: &Loan,
    ) -> Code {
        let f = &self.program.functions[&key];
        let sig = normalized_signature(self.tcx, key)?;
        let Some(ty::Ref(_, owner, _)) = sig.inputs().first().map(|t| t.kind()) else {
            return Err("counted loan receiver".into());
        };
        if !key.is_original()
            || !key.id.is_local()
            || sig.safety().is_unsafe()
            || self.tcx.trait_of_assoc(key.id).is_some()
            || !builtin_reborrow(self.check.expr_adjustments(receive))
            || owner.ty_adt_def() != self.check.expr_ty(receive).ty_adt_def()
            || f.generics.len() != 1
            || f.params.len() != sig.inputs().len()
            || !f.owned.is_empty()
            || f.shared_view_input.is_some()
            || f.caller_context.is_some()
            || self.borrowed_ty(sig.output())
        {
            return Err("unsupported counted loan method".into());
        }
        let body = self.tcx.hir_body_owned_by(key.id.expect_local());
        let PatKind::Binding(hir::BindingMode::NONE, receiver, _, None) = body.params[0].pat.kind
        else {
            return Err("counted loan binding".into());
        };
        let mut inner = Lower::new(self.program, key);
        let mut fields = Fields {
            check: self.tcx.typeck_body(body.id()),
            receiver,
            loan,
            data: inner.unique_local("baLender".into()),
            counter: f.params[0].0.clone(),
            sites: HashMap::new(),
            invalid: false,
        };
        intravisit::Visitor::visit_expr(&mut fields, body.value);
        if fields.invalid {
            return Err("unproven counter projection".into());
        }
        inner.expr_substitutions.extend(fields.sites);
        let code = inner.expr(body.value)?;
        if inner.request.is_some() || inner.blocked.is_some() || !inner.calls.is_empty() {
            return Err("unsupported counter dependency".into());
        }
        let mut params = f.params.clone();
        let mut effects = f.effects.clone();
        if effects.mutable.contains(&0) {
            effects.mutable.insert(params.len());
        }
        params[0].1 = loan.unit.clone();
        params.push((
            fields.data,
            f.generics[0].split(':').next().unwrap().to_string(),
        ));
        let helper = Function {
            name: format!("baLent_{}", f.name),
            params,
            generics: f.generics.clone(),
            output: f.output.clone(),
            effects,
            ..Function::default()
        };
        let declaration = helper.code(&inner.wrap_prologue(code), false, true, None, false);
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(helper.name.clone(), declaration);
        Ok(helper.name)
    }
}
