// A fallible check over a projected owner may read a single method of
// the generic input. Recheck that call with the caller's Vec substitution,
// instead of requiring a blanket impl for every operation of the trait.
use super::*;

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub(super) fn projected_check(
        &mut self,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, [arg], _) = value.kind else {
            return Ok(None);
        };
        let caller = &self.program.functions[&self.key];
        if !caller
            .field_slice
            .as_ref()
            .is_some_and(|view| view.forwards_write())
            || self.in_closure
            || self.inline_depth != 0
            || caller.error.is_none()
            || caller.error_value
            || !self.fixed_local(receiver)
            || !self.fixed_local(arg)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        let Some(id) = self.check.type_dependent_def_id(value.hir_id) else {
            return Ok(None);
        };
        let key = Key::original(id);
        let Some(helper) = self.program.functions.get(&key) else {
            return Ok(None);
        };
        let site = self.check.node_args(value.hir_id);
        if !id.is_local()
            || tcx.trait_of_assoc(id).is_some()
            || track_caller(tcx, id)
            || helper.todo.is_some()
            || helper.params.len() != 2
            || helper.error != caller.error
            || helper.error_value
            || site.len() != 1
            || site[0].as_type() != Some(self.check.expr_ty(arg).peel_refs())
            || !site.has_aliases()
            || !self.program.types.is_copy(self.check.expr_ty(receiver))
        {
            return Ok(None);
        }
        let sig = normalized_signature(tcx, key)?;
        let [first, second] = sig.inputs() else {
            return Ok(None);
        };
        if !matches!(first.kind(), ty::Ref(_, t, hir::Mutability::Not) if !t.has_non_region_param())
            || !matches!(second.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(0))
            || !result_parts(tcx, sig.output())
                .is_some_and(|(v, e)| v.is_unit() && !e.has_non_region_param())
        {
            return Ok(None);
        }
        let body = tcx.hir_body_owned_by(id.expect_local());
        let E::Block(scope, None) = body.value.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, this, _, None) = body.params[0].pat.kind
        else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, input, _, None) = body.params[1].pat.kind
        else {
            return Ok(None);
        };
        let mut nested = Lower::new(self.program, key);
        if !scope.stmts.is_empty()
            || !nested.single_local_use(scope, input)
            || !nested.single_local_use(scope, this)
        {
            return Ok(None);
        }
        let Some(Expr {
            kind: E::If(cond, _, Some(_)),
            ..
        }) = scope.expr
        else {
            return Ok(None);
        };
        let E::MethodCall(_, predicate, [read], _) = crate::program::strip_trivial_hir(cond).kind
        else {
            return Ok(None);
        };
        let E::MethodCall(_, root, [], _) = read.kind else {
            return Ok(None);
        };
        if nested.expr_local(predicate) != Some(this)
            || nested.expr_local(root) != Some(input)
            || !nested.check.expr_adjustments(read).is_empty()
            || !crate::program::builtin_reborrow(nested.check.expr_adjustments(root))
        {
            return Ok(None);
        }
        let Some(method) = nested.check.type_dependent_def_id(read.hir_id) else {
            return Ok(None);
        };
        if !tcx.trait_of_assoc(method).is_some_and(|tr| tr.is_local()) {
            return Ok(None);
        }
        // The helper is generic over the whole receiver. Resolve this
        // operation in the caller's environment, where its projected
        // element and the bounds on that element are in scope.
        nested.check.args = Some(site);
        let instance = ty::Instance::try_resolve(
            tcx,
            ty::TypingEnv::post_analysis(tcx, self.id),
            method,
            nested.check.node_args(read.hir_id),
        )
        .ok()
        .flatten();
        let Some(instance) = instance else {
            return Err("unresolved projected check".into());
        };
        let ty::InstanceKind::Item(target) = instance.def else {
            return Err("dynamic projected reader".into());
        };
        if !target.is_local()
            || target == method
            || track_caller(tcx, target)
            || !matches!(tcx.fn_sig(target).skip_binder().inputs().skip_binder(),
               [r] if matches!(r.kind(), ty::Ref(_, _, hir::Mutability::Not)))
            || self.program.types.borrowed(nested.check.expr_ty(read))
            || !self.program.types.is_copy(nested.check.expr_ty(read))
        {
            return Err("unsupported projected reader".into());
        }
        let target = self.call_key(target, instance.args)?;
        let call =
            self.invoke_instantiated(target, &[arg], None, Some(instance.args), None, None)?;
        nested.expr_substitutions.insert(read.hir_id, call);
        nested.bindings.insert(this, self.expr(receiver)?);
        // Only the two stable input paths are substituted. In particular
        // the branch and construction of its error remain ordinary HIR.
        // Inlined returns must not escape to the enclosing function.
        nested.inline_depth = 1;
        nested.inline_root = self.inline_root;
        nested.in_closure = true;
        let code = nested.expr(body.value)?;
        if nested.blocked.is_some()
            || nested.request.is_some()
            || !nested.prologues.is_empty()
            || !nested.operations.is_empty()
            || !nested.method_witnesses.is_empty()
            || !nested.effects.mutable.is_empty()
            || !nested.effects.needs.is_empty()
            || nested.calls.iter().any(|call| {
                !call.target.is_original() || tcx.generics_of(call.target.id).count() != 0
            })
        {
            return Err("unsupported projected check dependencies".into());
        }
        for call in &mut nested.calls {
            call.origins.fill(None);
        }
        self.calls.extend(nested.calls);
        self.effects.fails.extend(nested.effects.fails);
        Ok(Some(code))
    }
}
