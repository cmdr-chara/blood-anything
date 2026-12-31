//! Read a single projected element for a shared operation and commit the
//! replacement at the original assignment. Keep the MIR-proved slice loan
//! live across the call, so a failed producer leaves the storage untouched.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn projected_update(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let [borrow, read, write] = &b.stmts[index..] else {
            return Ok(false);
        };
        let StmtKind::Let(local) = borrow.kind else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let Some(init) = local.init else {
            return Ok(false);
        };
        let E::MethodCall(_, owner, args, _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        let Some(view) = self
            .program
            .functions
            .get(&Key::original(id))
            .and_then(|f| f.field_slice.as_ref())
            .filter(|v| v.projected_element())
        else {
            return Ok(false);
        };
        let site = self.check.node_args(init.hir_id);
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.expr_ty(init).kind() else {
            return Ok(false);
        };
        let Some(layout) = transparent::transparent_array(self.tcx, target) else {
            return Ok(false);
        };
        let StmtKind::Let(next) = read.kind else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, item, _, None) = next.pat.kind else {
            return Ok(false);
        };
        let Some(call) = next.init else {
            return Ok(false);
        };
        let E::MethodCall(_, receiver, [arg, callback], _) = call.kind else {
            return Ok(false);
        };
        let E::Closure(closure) = callback.kind else {
            return Ok(false);
        };
        let StmtKind::Semi(store) = write.kind else {
            return Ok(false);
        };
        let E::Assign(place, value, _) = store.kind else {
            return Ok(false);
        };
        let E::Unary(UnOp::Deref, place_base) = place.kind else {
            return Ok(false);
        };
        if b.expr.is_some()
            || local.els.is_some()
            || next.els.is_some()
            || site.has_non_region_param()
            || self.expr_local(owner).is_none()
            || !self.check.expr_adjustments(init).is_empty()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
            || view.element(&self.program.types, site) != Some(layout.element)
            || !layout.element.is_numeric()
            || wide_int(layout.element)
            || !self.program.types.is_copy(target)
            || self.check.expr_ty(call) != target
            || self.check.expr_ty(receiver) != target
            || self.expr_local(receiver).is_none()
            || self.expr_local(arg) != Some(key)
            || !matches!(self.check.expr_ty_adjusted(arg).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == target)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
            || !self
                .check
                .type_dependent_def_id(call.hir_id)
                .is_some_and(|id| id.is_local())
            || self
                .tcx
                .upvars_mentioned(closure.def_id)
                .is_some_and(|keys| keys.contains_key(&key))
            || self.expr_local(place_base) != Some(key)
            || self.expr_local(value) != Some(item)
            || self.check.expr_ty(value) != target
            || !self.check.expr_adjustments(value).is_empty()
        {
            return Ok(false);
        }
        let target_key = Key {
            id,
            args: Some(self.tcx.erase_and_anonymize_regions(site)),
            array_views: 0,
        };
        let inputs = std::iter::once(owner).chain(args).collect::<Vec<_>>();
        let old = self.element_consumer.replace(init.hir_id);
        let projection = self.invoke_instantiated(
            target_key,
            &inputs,
            None,
            Some(site),
            None,
            Some((init.hir_id, init.span)),
        );
        self.element_consumer = old;
        let slot = self.unique_local("baElement".into());
        let name = self.local_name(key);
        let field = ident(layout.field);
        let writes = (0..layout.width)
            .map(|i| format!("{slot}.data[{i}] = {name}.{field}[{i}]"))
            .collect::<Vec<_>>()
            .join("\n");
        lines.push(format!("let {slot} = {}", projection?));
        let snapshot = self.transparent_array_value(layout, format!("{slot}.data"))?;
        lines.push(format!("let {name} = {snapshot}"));
        self.bindings.insert(key, name);
        self.payload_stores.insert(place.hir_id, writes);

        // A Copy default first copies its receiver, invokes the required
        // mutable method on that copy with the exact same arguments, then
        // returns it. Resolve both methods on the concrete receiver so a
        // custom override cannot accidentally use the default.
        let method = self.check.type_dependent_def_id(call.hir_id).unwrap();
        let types = self.check.node_args(call.hir_id);
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if let Some(update) = self
            .program
            .functions
            .get(&Key::original(method))
            .and_then(|f| f.copied_callback)
            && !types.has_non_region_param()
            && let Ok(Some(selected)) = ty::Instance::try_resolve(self.tcx, env, method, types)
            && selected.def_id() == method
            && let Ok(Some(implementation)) =
                ty::Instance::try_resolve(self.tcx, env, update, types)
            && implementation.def_id().is_local()
            && crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
        {
            let copy = self.unique_local("baWorking".into());
            let first = self.expr(receiver)?;
            let target = self.call_key(implementation.def_id(), implementation.args)?;
            let update = self.invoke_instantiated(
                target,
                &[receiver, arg, callback],
                Some(&copy),
                Some(implementation.args),
                None,
                Some((call.hir_id, call.span)),
            )?;
            let result = block(&[format!("let {copy} = {first}"), update, copy]);
            self.expr_substitutions.insert(call.hir_id, result);
        }
        Ok(true)
    }
}
