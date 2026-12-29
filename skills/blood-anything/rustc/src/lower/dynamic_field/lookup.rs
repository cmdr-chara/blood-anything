//! A fallible lookup produces an Rc<dyn Trait> or an owned error.
//! Prove the local higher-order adapter so the provider only has to call
//! the lookup and implement individual operations on its live object.
use super::*;

impl<'tcx> Proof<'_, 'tcx> {
    pub(super) fn lookup(
        &self,
        owner: Ty<'tcx>,
        payload: Ty<'tcx>,
        error: Ty<'tcx>,
        fun: &'tcx Expr<'tcx>,
        map: &'tcx Expr<'tcx>,
        forward: Option<(DefId, HirId)>,
    ) -> Option<DynamicField<'tcx>> {
        let tcx = self.types.tcx;
        let ty::Adt(err, params) = *error.kind() else {
            return None;
        };
        let ty::FnDef(adapter, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !params.is_empty()
            || !tcx.visibility(err.did()).is_public()
            || self.types.blood(error).is_ok()
            || !self.check.expr_adjustments(map).is_empty()
        {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(adapter.as_local()?)?;
        let check = tcx.typeck_body(body.id());
        let inner = Proof {
            types: self.types,
            body,
            check,
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [stmt] = block.stmts else { return None };
        let StmtKind::Let(local) = stmt.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = local.pat.kind else {
            return None;
        };
        let init = local.init?;
        let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind else {
            return None;
        };
        let E::Call(_, [operation]) = head.kind else {
            return None;
        };
        let E::Call(callee, [input]) = operation.kind else {
            return None;
        };
        let E::Path(_) = callee.kind else { return None };
        let ty::FnDef(function, _) = *check.expr_ty(callee).kind() else {
            return None;
        };
        let (object, failure) = result_parts(tcx, check.expr_ty(operation))?;
        self.types.rc_target(object)?;
        let (_, propagated) = result_parts(tcx, check.expr_ty(body.value))?;
        // Identity From on the same error type. Both the success object
        // and the error must pass through without coercion or conversion.
        if local.els.is_some()
            || parameter(body, input) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(input))
            || !check.expr_adjustments(operation).is_empty()
            || !check.expr_adjustments(init).is_empty()
            || check.pat_ty(local.pat) != object
            || failure != propagated
            || failure != error
            || tcx.def_kind(function) != DefKind::Fn
            || !tcx.visibility(function).is_public()
            || track_caller(tcx, function)
            || tcx
                .fn_sig(function)
                .skip_binder()
                .skip_binder()
                .safety()
                .is_unsafe()
        {
            return None;
        }
        let tail = block.expr?;
        let E::Call(ok, [invoke]) = tail.kind else {
            return None;
        };
        let E::Path(ref path) = ok.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, ok.hir_id) else {
            return None;
        };
        let E::Call(callback, [argument]) = invoke.kind else {
            return None;
        };
        let call = check.type_dependent_def_id(invoke.hir_id)?;
        if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::ResultOk)
            || parameter(body, callback) != Some(1)
            || !tcx.is_lang_item(tcx.trait_of_assoc(call)?, crate::LangItem::FnOnce)
            || !check.expr_adjustments(callback).is_empty()
            || !check.expr_adjustments(invoke).is_empty()
            || !check.expr_adjustments(tail).is_empty()
            || !builtin_reborrow(check.expr_adjustments(argument))
        {
            return None;
        }
        let E::MethodCall(_, cast, [], _) = argument.kind else {
            return None;
        };
        let unwrap = check.type_dependent_def_id(argument.hir_id)?;
        if !self.types.is_option_method(unwrap) || tcx.item_name(unwrap).as_str() != "unwrap" {
            return None;
        }
        let (method, cast_type) = inner.downcast(cast, binding)?;
        // The service identity includes the concrete type argument. No
        // additional type or const arguments can affect the lookup.
        let [param] = check.node_args(callee.hir_id).as_slice() else {
            return None;
        };
        if param.as_type()? != cast_type {
            return None;
        }
        let target = ty::EarlyBinder::bind(tcx, cast_type)
            .instantiate(tcx, self.check.node_args(fun.hir_id))
            .skip_normalization();
        let ty::Adt(dest, params) = *target.kind() else {
            return None;
        };
        if !dest.is_struct() || !params.is_empty() || !tcx.visibility(dest.did()).is_public() {
            return None;
        }
        let field = self.project(map, target, payload)?;
        Some(DynamicField {
            input: owner.ty_adt_def()?.did(),
            source: Source::Lookup {
                function,
                error: err.did(),
                projection: Projection {
                    method,
                    target: dest.did(),
                    field,
                },
            },
            payload,
            forward,
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn dynamic_lookup(&mut self, proof: &DynamicField<'tcx>) -> Code {
        let Source::Lookup {
            function,
            error,
            ref projection,
        } = proof.source
        else {
            unreachable!()
        };
        let name = format!(
            "BaLookup{}Via{}Field{}",
            identity(function),
            identity(projection.method),
            identity(projection.field)
        );
        if self.unique_local(name.clone()) != name {
            return Err("shadowed dynamic lookup provider".into());
        }
        let lease = format!("{name}Lease");
        let failure = format!("BaDynamicError{}", identity(error));
        let result = proof.result(&self.program.types)?;
        let (action, moved) = if scalar(proof.payload) {
            ("read", "")
        } else {
            ("retain", "move ")
        };
        let target = self.tcx.def_path_str(projection.target);
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\n\npub service {name} {{
    // {}::<{target}>
    fn lookup(token: u64) -> std.Result<{lease}, {failure}>;
    // {} then Any::downcast_ref::<{target}>().unwrap(). Unwind the lease on failure.
    fn downcast(move object: {lease}) -> Option<{lease}>;
    // {}. Move the result to the return place before dropping the lease.
    fn {action}(move object: {lease}) -> {result};
}}",
            self.tcx.def_path_str(function),
            self.tcx.def_path_str(projection.method),
            self.tcx.def_path_str(projection.field),
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting dynamic lookup service".into());
        }
        self.effects.needs.insert(name.clone());
        let owner = &self.program.functions[&self.key].params[0].0;
        let object = self.unique_local("baObject".into());
        let projected = self.unique_local("baProjected".into());
        let error = self.unique_local("baFailure".into());
        Ok(format!(
            "{{ match move {name}.lookup({owner}.token) {{
    .Err({error}) => .Err(move {error}),
    .Ok({object}) => match move {name}.downcast(move {object}) {{
        .None => {{ assert false }},
        .Some({projected}) => .Ok({moved}{name}.{action}(move {projected}))
    }}
}} }}"
        ))
    }
}
