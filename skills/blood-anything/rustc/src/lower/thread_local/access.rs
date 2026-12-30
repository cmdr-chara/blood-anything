//! Resolve one-shot closure adapters down to their original LocalKey.
//! The host opens the key (and any RefCell loan) on the calling thread.
//! Known closure bodies use inert arguments. Generic callbacks and their
//! results cross the service boundary as separate linear tickets.
use super::*;

struct Access<'tcx> {
    key: DefId,
    state: Ty<'tcx>,
    mode: &'static str,
    path: String,
}

pub(super) fn binding(body: &hir::Body<'_>) -> Option<hir::HirId> {
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = param.pat.kind else {
        return None;
    };
    Some(id)
}

pub(super) fn local(expr: &Expr<'_>, id: hir::HirId) -> bool {
    matches!(expr.kind, E::Path(hir::QPath::Resolved(_, path)) if path.res == Res::Local(id))
}

pub(super) fn tail<'tcx>(check: &TypeckResults<'tcx>, mut expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    while let E::Block(block, None) = expr.kind {
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        expr = match (block.stmts, block.expr) {
            ([], Some(value)) => value,
            ([stmt], None)
                if let StmtKind::Semi(value) = stmt.kind
                    && check.expr_ty(value).is_unit() =>
            {
                value
            }
            _ => return None,
        };
    }
    Some(expr)
}

impl<'tcx> Access<'tcx> {
    fn borrow(
        &mut self,
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        guard: &Expr<'tcx>,
        input: hir::HirId,
    ) -> Option<()> {
        let E::MethodCall(_, target, [], _) = guard.kind else {
            return None;
        };
        let ty::Adt(cell, args) = *self.state.kind() else {
            return None;
        };
        let method = check.type_dependent_def_id(guard.hir_id)?;
        if self.mode != "Local"
            || !local(target, input)
            || !tcx.is_diagnostic_item(sym::RefCell, cell.did())
            || tcx.trait_of_assoc(method).is_some()
            || tcx
                .type_of(tcx.impl_of_assoc(method)?)
                .skip_binder()
                .ty_adt_def()?
                != cell
        {
            return None;
        }
        self.mode = match tcx.item_name(method).as_str() {
            "borrow_mut" => "Exclusive",
            "borrow" => "Shared",
            _ => return None,
        };
        self.state = args.type_at(0);
        Some(())
    }

    // Compare every projected base with the proved pointee. A user Deref,
    // indexing operation or an unrelated variable cannot introduce a field.
    fn place(
        &mut self,
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        mut expr: &'tcx Expr<'tcx>,
        input: hir::HirId,
    ) -> Option<()> {
        let mut fields = Vec::new();
        while let E::Field(base, _) = expr.kind {
            fields.push((base, expr));
            expr = base;
        }
        if !local(expr, input) {
            self.borrow(tcx, check, expr, input)?;
        }
        for (base, field) in fields.into_iter().rev() {
            if check.expr_ty_adjusted(base) != self.state || !self.state.ty_adt_def()?.is_struct() {
                return None;
            }
            self.path
                .push_str(&format!("At{}", check.field_index(field.hir_id).as_usize()));
            self.state = check.expr_ty(field);
        }
        Some(())
    }

    fn adapter(tcx: TyCtxt<'tcx>, id: DefId, visited: &mut HashSet<DefId>) -> Option<Self> {
        if !visited.insert(id) || track_caller(tcx, id) {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let check = tcx.typeck_body(body.id());
        let callback = binding(body)?;
        let call = tail(check, body.value)?;
        if !check.expr_adjustments(call).is_empty() {
            return None;
        }
        let (mut access, delegate) = match call.kind {
            E::MethodCall(_, receiver, [arg], _) => {
                let method = check.type_dependent_def_id(call.hir_id)?;
                let (key, args, _) =
                    thread_key(tcx, check, method, receiver, check.expr_ty(receiver)).ok()??;
                if tcx.item_name(method).as_str() != "with" {
                    return None;
                }
                (
                    Self {
                        key,
                        state: args.type_at(0),
                        mode: "Local",
                        path: String::new(),
                    },
                    arg,
                )
            }
            E::Call(fun, [arg]) => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, next) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                (Self::adapter(tcx, next, visited)?, arg)
            }
            _ => return None,
        };
        if !check.expr_adjustments(delegate).is_empty() {
            return None;
        }
        if local(delegate, callback) {
            return Some(access);
        }
        let E::Closure(closure) = delegate.kind else {
            return None;
        };
        let inner = tcx.hir_body(closure.body);
        let expr = tail(check, inner.value)?;
        let E::Call(callee, [arg]) = expr.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(expr.hir_id)?;
        if !local(callee, callback)
            || !tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::FnOnce)
            || !check.expr_adjustments(expr).is_empty()
        {
            return None;
        }
        let E::AddrOf(hir::BorrowKind::Ref, _, place) = arg.kind else {
            return None;
        };
        let input = binding(inner)?;
        if matches!(place.kind, E::Unary(UnOp::Deref, _)) {
            access.deref_guard(tcx, check, place, input)?;
        } else {
            access.place(tcx, check, place, input)?;
        }
        let ty::Ref(_, target, _) = *check.expr_ty_adjusted(arg).kind() else {
            return None;
        };
        (target == access.state).then_some(access)
    }

    // The first explicit dereference must dispatch on the guard returned
    // by RefCell itself. Further steps may only follow built-in Box places.
    fn deref_guard(
        &mut self,
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        mut place: &Expr<'tcx>,
        input: hir::HirId,
    ) -> Option<()> {
        let mut steps = Vec::new();
        while let E::Unary(UnOp::Deref, base) = place.kind {
            steps.push(place);
            place = base;
        }
        self.borrow(tcx, check, place, input)?;
        let guard = steps.pop()?;
        let method = check.type_dependent_def_id(guard.hir_id)?;
        let deref = if self.mode == "Exclusive" {
            tcx.lang_items().deref_mut_trait()?
        } else {
            tcx.lang_items().deref_trait()?
        };
        if tcx.trait_of_assoc(method) != Some(deref) || check.expr_ty(guard) != self.state {
            return None;
        }
        for step in steps.into_iter().rev() {
            self.state = self.state.boxed_ty()?;
            if check.expr_ty(step) != self.state
                || check.type_dependent_def_id(step.hir_id).is_some()
            {
                return None;
            }
            self.path.push_str("Box");
        }
        Some(())
    }
}

pub(crate) struct ThreadOnce {
    service: String,
    key: DefId,
}

impl ThreadOnce {
    // Only a higher-ranked, consuming FnOnce can receive this temporary
    // loan. Its output is an independent type parameter, so the loan cannot
    // escape in the output even if the caller returns a captured reference.
    pub(crate) fn prove<'tcx>(
        tcx: TyCtxt<'tcx>,
        key: Key<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let id = key.id;
        let [callback] = sig.inputs() else {
            return None;
        };
        if !key.is_original()
            || !sig.output().is_param(0)
            || !callback.is_param(1)
            || tcx.generics_of(id).own_params.len() != 2
            || tcx.trait_of_assoc(id).is_some()
            || sig.safety().is_unsafe()
        {
            return None;
        }
        let mut inputs = None;
        let mut projection = None;
        for (clause, _) in tcx.explicit_clauses_of(id).clauses {
            if let Some(bound) = clause.as_trait_clause() {
                let predicate = bound.skip_binder();
                if tcx.is_lang_item(predicate.def_id(), crate::LangItem::Sized) {
                    continue;
                }
                if predicate.self_ty() != *callback
                    || !tcx.is_lang_item(predicate.def_id(), crate::LangItem::FnOnce)
                    || inputs.is_some()
                {
                    return None;
                }
                inputs = Some(bound.map_bound(|p| p.trait_ref.args.type_at(1)));
            } else if let Some(bound) = clause.as_projection_clause() {
                let bound = bound.skip_binder();
                if bound.projection_term.self_ty() != *callback
                    || !tcx.is_lang_item(tcx.parent(bound.def_id()), crate::LangItem::FnOnce)
                    || bound.term.as_type()? != sig.output()
                    || projection.is_some()
                {
                    return None;
                }
                projection = Some(bound.projection_term.args.type_at(1));
            } else {
                return None;
            }
        }
        let inputs = inputs?;
        let ty::Tuple(args) = inputs.skip_binder().kind() else {
            return None;
        };
        let [arg] = args.as_slice() else { return None };
        let ty::Ref(region, state, mode) = *arg.kind() else {
            return None;
        };
        if inputs.skip_binder() != projection? || !matches!(region.kind(), ty::ReBound(..)) {
            return None;
        }
        // A dyn object's lifetime can be bound by the same quantifier as
        // the loan. Instantiate that binder before comparing HIR types.
        let state = tcx.instantiate_bound_regions_with_erased(inputs.rebind(state));
        let access = Access::adapter(tcx, id, &mut HashSet::new())?;
        if tcx.erase_and_anonymize_regions(state) != tcx.erase_and_anonymize_regions(access.state)
            || mode.is_mut() != (access.mode == "Exclusive")
        {
            return None;
        }
        Some(Self {
            service: format!(
                "BaThreadOnce{}{}{}",
                access.mode,
                access.key.index.as_u32(),
                access.path
            ),
            key: access.key,
        })
    }

    pub(crate) fn signature(&self, f: &mut crate::program::Function<'_>) {
        f.generics.push("R: ?Discard".into());
        f.generics
            .push(format!("F: ?Discard + {}Callback<R>", self.service));
        f.params.push(("callback".into(), "F".into()));
        f.owned.insert(0);
        f.output = "R".into();
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn thread_once_body(&mut self, proof: &ThreadOnce) -> Code {
        let service = &proof.service;
        let key = self.tcx.def_path_str(proof.key);
        // wrap/unpack are pure representation changes. Transfer the callback
        // BEFORE entering the key: the host drops its captures during unwind
        // if either initialization or borrowing panics. invoke consumes the
        // callback under the loan, including its cleanup on unwind.
        let declaration = format!(
            "// Original LocalKey {key}
pub linear struct {service}Pending {{ ticket: u64 }}
pub linear struct {service}Guard {{ ticket: u64 }}
pub linear struct {service}Output {{ ticket: u64 }}
pub trait {service}Callback<R: ?Discard> {{
    fn wrap(move this: Self) -> {service}Pending
    fn unpack(move result: {service}Output) -> R
}}
pub service {service} {{
    fn enter(move callback: {service}Pending) -> Option<{service}Guard>;
    fn invoke(guard: {service}Guard) -> Option<{service}Output>;
    fn leave(move guard: {service}Guard);
}}"
        );
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(declaration);
        self.effects.needs.insert(service.clone());
        Ok(format!(
            "{{
    let pending = {service}Callback.wrap<F>(move callback)
    let guard = match {service}.enter(move pending) {{ .Some(id) => id, .None => {{ assert false }} }}
    let outcome = {service}.invoke(guard)
    {service}.leave(move guard)
    match move outcome {{ .Some(v) => {service}Callback.unpack<F>(move v), .None => {{ assert false }} }}
}}"
        ))
    }

    pub(in crate::lower) fn thread_adapter(
        &mut self,
        fun: &Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Path(ref path) = fun.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, fun.hir_id) else {
            return Ok(None);
        };
        if !id.is_local() || !self.check.expr_adjustments(callback).is_empty() {
            return Ok(None);
        }
        let Some(access) = Access::adapter(self.tcx, id, &mut HashSet::new()) else {
            return Ok(None);
        };
        self.access_call(access, callback)
    }

    pub(super) fn guarded_call(
        &mut self,
        key: DefId,
        cell: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !cell
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_diagnostic_item(sym::RefCell, def.did()))
        {
            return Ok(None);
        }
        self.access_call(
            Access {
                key,
                state: cell,
                mode: "Local",
                path: String::new(),
            },
            callback,
        )
    }

    fn access_call(
        &mut self,
        mut access: Access<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::Closure(closure) = callback.kind else {
            return Ok(None);
        };
        let body = tcx.hir_body(closure.body);
        let Some(input) = binding(body) else {
            return Ok(None);
        };
        let Some(expr) = tail(&self.check, body.value) else {
            return Ok(None);
        };
        let output = self.check.expr_ty(expr);
        if !(output.is_unit() || self.cell_value(output))
            || !self.check.expr_adjustments(expr).is_empty()
            || tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|c| !self.cell_value(c.place.base_ty))
        {
            return Ok(None);
        }
        let (place, args) = match expr.kind {
            E::MethodCall(_, receiver, operands, _) => (receiver, operands),
            E::Field(..) => (expr, &[][..]),
            E::Assign(field, value, _) if matches!(field.kind, E::Field(..)) => {
                (field, std::slice::from_ref(value))
            }
            _ => return Ok(None),
        };
        if access.place(tcx, &self.check, place, input).is_none() {
            return Ok(None);
        }
        let (tag, name) = match expr.kind {
            E::MethodCall(..) => {
                let Some(method) = self.check.type_dependent_def_id(expr.hir_id) else {
                    return Ok(None);
                };
                if tcx.trait_of_assoc(method).is_some()
                    || track_caller(tcx, method)
                    || tcx.generics_of(method).count() != 0
                    || !tcx
                        .impl_of_assoc(method)
                        .is_some_and(|imp| tcx.type_of(imp).skip_binder() == access.state)
                {
                    return Ok(None);
                }
                let sig = normalized_signature(tcx, Key::original(method))?;
                if sig.safety().is_unsafe()
                    || sig.inputs().len() != args.len() + 1
                    || !matches!(*sig.inputs()[0].kind(), ty::Ref(_, target, _) if target == access.state)
                    || sig.inputs()[1..].iter().any(|&ty| !self.cell_value(ty))
                {
                    return Ok(None);
                }
                (
                    format!("Method{}_{}", method.krate.as_u32(), method.index.as_u32()),
                    format!("call_{}", tcx.item_name(method)),
                )
            }
            E::Field(..) if access.state == output => ("Read".into(), "read".into()),
            E::Assign(_, value, _)
                if self.cell_value(access.state) && self.check.expr_ty(value) == access.state =>
            {
                ("Write".into(), "write".into())
            }
            _ => return Ok(None),
        };
        if args.iter().any(|arg| {
            !self.check.expr_adjustments(arg).is_empty()
                || !self.cell_value(self.check.expr_ty(arg))
                || !self.cell_input(arg)
        }) {
            return Ok(None);
        }
        let service = format!(
            "BaThread{}{}{}{tag}",
            access.mode,
            access.key.index.as_u32(),
            access.path
        );
        if self.unique_local(service.clone()) != service {
            return Err("shadowed thread-local operation".into());
        }
        let mut params = vec!["id: u64".to_owned()];
        let guard = self.unique_local("baAccess".into());
        let mut inputs = vec![guard.clone()];
        for (i, arg) in args.iter().enumerate() {
            params.push(format!("arg{i}: {}", self.ty(self.check.expr_ty(arg))?));
            inputs.push(self.expr(arg)?);
        }
        let result = self.ty(output)?;
        let decl = format!(
            "pub service {service} {{\n    fn enter() -> Option<u64>;\n    fn {name}({}) -> Option<{result}>;\n    fn leave(id: u64);\n}}",
            params.join(", ")
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("incompatible thread-local operation".into());
        }
        self.effects.needs.insert(service.clone());
        let outcome = self.unique_local("baOutcome".into());
        Ok(Some(block(&[
            format!(
                "let {guard} = match {service}.enter() {{ .Some(id) => id, .None => {{ assert false }} }}"
            ),
            format!("let {outcome} = {service}.{name}({})", inputs.join(", ")),
            format!("{service}.leave({guard})"),
            format!("match {outcome} {{ .Some(v) => v, .None => {{ assert false }} }}"),
        ])))
    }
}
