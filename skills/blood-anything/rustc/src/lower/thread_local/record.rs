use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // Each field must be represented in full. The provider lends the live
    // state for exactly one callback, including the first (lazy) access.
    fn cell_record(&self, value: Ty<'tcx>, depth: usize) -> bool {
        let ty::Adt(def, args) = *value.kind() else {
            return false;
        };
        if depth > 0 && self.tcx.is_diagnostic_item(sym::Cell, def.did()) {
            return scalar_default(args.type_at(0)).is_some() && !wide_int(args.type_at(0));
        }
        if depth >= 16
            || !def.is_struct()
            || !def.did().is_local()
            || def.has_dtor(self.tcx)
            || !args.is_empty()
        {
            return false;
        }
        let fields = &def.non_enum_variant().fields;
        !fields.is_empty()
            && fields.iter().all(|field| {
                self.cell_record(field.ty(self.tcx, args).skip_normalization(), depth + 1)
            })
    }

    pub(super) fn local_record_call(
        &mut self,
        key: DefId,
        state: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Closure(closure) = callback.kind else {
            return Ok(None);
        };
        if !self.cell_record(state, 0) {
            return Ok(None);
        }
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = param.pat.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, receiver, operands, _) = body.value.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = receiver.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(body.value.hir_id) else {
            return Ok(None);
        };
        let output = self.check.expr_ty(body.value);
        if self.check.qpath_res(path, receiver.hir_id) != Res::Local(handle)
            || !id.is_local()
            || self.tcx.trait_of_assoc(id).is_some()
            || !self
                .tcx
                .impl_of_assoc(id)
                .is_some_and(|owner| self.tcx.type_of(owner).skip_binder() == state)
            || !operands.iter().all(|arg| {
                self.tls_value_expr(arg)
                    || (self.check.expr_ty(arg).is_floating_point() && self.cell_input(arg))
            })
            || !self
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .all(|capture| {
                    scalar_default(capture.place.base_ty).is_some()
                        && !wide_int(capture.place.base_ty)
                })
            || (!output.is_unit() && (scalar_default(output).is_none() || wide_int(output)))
        {
            return Ok(None);
        }

        let service = format!("BaThreadState{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local service name collision".into());
        }
        let record = self.ty(state)?;
        let input = self.unique_local("baThreadState".into());
        let mut lines = Vec::new();
        let start = self.calls.len();
        let value = self.closure(callback, &[&input], &mut lines)?;
        // A callee that accesses another service (including this key) could
        // re-enter the provider while its exclusive loan is still active.
        for call in &self.calls[start..] {
            let effects = &self.program.functions[&call.target].effects;
            if !effects.needs.is_empty() || !effects.fails.is_empty() {
                return Err("effectful thread-local state callback".into());
            }
        }
        let result = self.unique_local("baThreadResult".into());
        let action = if let Some(initial) = scalar_default(output) {
            lines.push(format!("let {result}: {} = {initial}", self.ty(output)?));
            format!("{result} = {value}")
        } else {
            value
        };
        lines.push(format!(
            "{service}.access({{ (mut {input}: {record}) -> () => {action} }})"
        ));
        if !output.is_unit() {
            lines.push(result);
        }
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| {
                format!("pub service {service} {{\n    fn access(f: (mut {record}) -> ());\n}}")
            });
        self.effects.needs.insert(service);
        Ok(Some(block(&lines)))
    }
}
