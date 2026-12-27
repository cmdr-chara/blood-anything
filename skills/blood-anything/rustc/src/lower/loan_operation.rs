use super::*;
use rustc_middle::mir;

// Blood cannot declare a method-generic operation on a trait. When a
// visitor consumes a loan or an owned adapter, bind the input and result on a
// separate trait at the call site. The visitor still owns the dispatch.
#[derive(PartialEq)]
pub struct LoanOperation {
    pub site: hir::HirId,
    pub name: String,
    pub receiver: String,
    pub bound: String,
    pub owned_input: bool,
}

impl<'tcx> Lower<'_, 'tcx> {
    // Prove that dependency MIR only forwards the final argument and the
    // receiver to a single trait operation, then returns its result. Track
    // origins through whole-local transfers and arbitrary straight-line
    // control flow. Reject projections, drops, cleanup edges and other effects.
    fn forwarded_target(
        &self,
        body: &mir::Body<'tcx>,
        substitutions: ty::GenericArgsRef<'tcx>,
        visitor: Ty<'tcx>,
        input: Ty<'tcx>,
    ) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        #[derive(Clone, Copy, PartialEq)]
        enum Origin {
            Visitor,
            Input,
            Result,
        }
        let tcx = self.tcx;
        let mut origins = HashMap::from([
            (mir::Local::from_usize(1), Origin::Input),
            (mir::Local::from_usize(body.arg_count), Origin::Visitor),
        ]);
        let mut called = None;
        let mut block = mir::BasicBlock::ZERO;
        let mut seen = HashSet::new();
        while seen.insert(block) {
            let data = &body.basic_blocks[block];
            for stmt in &data.statements {
                match &stmt.kind {
                    mir::StatementKind::Assign(assign) => {
                        let (dest, mir::Rvalue::Use(src, _)) = &**assign else {
                            return None;
                        };
                        let origin = origins.remove(&src.place()?.as_local()?)?;
                        if origins.insert(dest.as_local()?, origin).is_some() {
                            return None;
                        }
                    }
                    mir::StatementKind::StorageDead(local)
                    | mir::StatementKind::StorageLive(local) => {
                        origins.remove(local);
                    }
                    mir::StatementKind::Nop => (),
                    _ => return None,
                }
            }
            match &data.terminator().kind {
                mir::TerminatorKind::Goto { target } => block = *target,
                mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(target),
                    unwind: mir::UnwindAction::Continue,
                    ..
                } if called.is_none() => {
                    let [recv, arg] = args.as_ref() else {
                        return None;
                    };
                    if origins.get(&recv.node.place()?.as_local()?) != Some(&Origin::Visitor)
                        || origins.get(&arg.node.place()?.as_local()?) != Some(&Origin::Input)
                    {
                        return None;
                    }
                    let callee = ty::EarlyBinder::bind(tcx, func.ty(&body.local_decls, tcx))
                        .instantiate(tcx, substitutions)
                        .skip_normalization();
                    let ty::FnDef(method, site) = *callee.kind() else {
                        return None;
                    };
                    let site = site.skip_binder();
                    let [param] = tcx.generics_of(method).own_params.as_slice() else {
                        return None;
                    };
                    let signature = tcx
                        .fn_sig(method)
                        .instantiate_identity()
                        .skip_normalization()
                        .skip_binder();
                    if tcx.trait_of_assoc(method).is_none()
                        || site.type_at(0) != visitor
                        || site.get(param.index as usize)?.as_type()? != input
                        || signature.safety().is_unsafe()
                        || signature.c_variadic()
                        || !matches!(signature.inputs(), [this, data] if *this == tcx.types.self_param
                            && matches!(data.kind(), ty::Param(p) if p.index == param.index))
                    {
                        return None;
                    }
                    called = Some((method, site));
                    origins.clear();
                    origins.insert(destination.as_local()?, Origin::Result);
                    block = *target;
                }
                mir::TerminatorKind::Return
                    if origins.get(&mir::RETURN_PLACE) == Some(&Origin::Result) =>
                {
                    return called;
                }
                _ => return None,
            }
        }
        None
    }

    // Keep the external receiver's nominal identity. Even structurally
    // identical adapters can dispatch to different visitor methods.
    pub(super) fn forwarded_operation(
        &mut self,
        target: DefId,
        substitutions: ty::GenericArgsRef<'tcx>,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let tcx = self.tcx;
        let (last, unused) = args.split_last()?;
        let visitor = self.check.expr_ty(last);
        let input = self.check.expr_ty(receiver);
        let def = input.ty_adt_def()?;
        let function = &self.program.functions[&self.key];
        if !matches!(self.check.raw.expr_ty(last).kind(), ty::Param(_))
            || !self.is_body_tail(call)
            || !self.check.expr_adjustments(receiver).is_empty()
            || !self.check.expr_adjustments(last).is_empty()
            || def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || !self.program.types.snapshot_cloneable_data(input)
            || !matches!(receiver.kind, E::MethodCall(..) | E::Call(..))
            || !tcx.is_mir_available(target)
            || tcx.fn_sig(target).skip_binder().safety().is_unsafe()
            || substitutions.len() != tcx.generics_of(target).count()
            || unused.iter().any(|arg| {
                self.parameter_index(arg).is_none()
                    || !self.check.expr_adjustments(arg).is_empty()
                    || !matches!(
                        self.check.expr_ty(arg).kind(),
                        ty::Ref(_, _, hir::Mutability::Not)
                    )
            })
        {
            return None;
        }
        let slot = self.parameter_index(last)?;
        let output = self.check.expr_ty(call);
        let (value, error) = result_parts(tcx, output)?;
        if error.has_non_region_param()
            || self.program.types.borrowed(error)
            || tcx.erase_and_anonymize_regions(normalized_signature(tcx, self.key).ok()?.output())
                != tcx.erase_and_anonymize_regions(output)
        {
            return None;
        }
        let body = tcx.optimized_mir(target);
        if body.arg_count != args.len() + 1 {
            return None;
        }
        let (method, site) = self.forwarded_target(body, substitutions, visitor, input)?;
        if self.key.args.is_some() {
            // Reordering an inert Copy parameter load ahead of the input
            // constructor requires the latter to depend on a different slot.
            let E::Call(fun, [arg]) = receiver.kind else {
                return None;
            };
            if !matches!(fun.kind, E::Path(_))
                || !self.program.types.is_copy(visitor)
                || self.parameter_index(arg)? == slot
            {
                return None;
            }
            let (implementation, args) = self.resolved(method, site);
            if !implementation.is_local() || track_caller(tcx, implementation) {
                return None;
            }
            // A generic call here would require an external trait impl
            // that Blood does not have. Resolve it inside a monomorphic
            // implementation, limited to non-growing, closed input types.
            if !matches!(input.kind(), ty::Adt(_, params) if params.is_empty())
                || !matches!(args.as_slice(), [arg] if arg.as_type() == Some(input))
                || !matches!(visitor.kind(), ty::Adt(def, params) if def.did().is_local() && params.is_empty())
            {
                return None;
            }
            let key = Key {
                id: implementation,
                args: Some(args),
                array_views: 0,
            };
            return Some(self.invoke_instantiated(
                key,
                &[last, receiver],
                None,
                Some(args),
                None,
                None,
            ));
        }
        let ty::Param(param) = *visitor.kind() else {
            return None;
        };
        let ty::Alias(_, projection) = value.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projection.kind else {
            return None;
        };
        let owner = tcx.trait_of_assoc(method)?;
        if !function.owned.contains(&slot)
            || !function.traits.contains(&(owner, param.index))
            || tcx.parent(def_id) != owner
            || projection.args.type_at(0) != visitor
        {
            return None;
        }
        let name = format!("BaForward_{}_{}", function.name, tcx.item_name(method));
        let channel = function.error.as_ref()?.clone();
        let visitor_name = function.params[slot].0.clone();
        let input_name = self.program.types.signature_type(input).ok()?;
        let result = format!(
            "std.Result<{}, {}>",
            function.output,
            self.program.types.signature_type(error).ok()?
        );
        if self.unique_local(name.clone()) != name {
            return None;
        }
        self.loan_operations.push(LoanOperation {
            site: call.hir_id,
            receiver: type_param_name(param.name, param.index),
            bound: format!("{name}<{input_name}, {result}>"),
            name: name.clone(),
            owned_input: true,
        });
        let local = self.unique_local("baForwardInput".into());
        Some(self.expr(receiver).map(|expr| {
            block(&[
                format!("let {local}: {input_name} = {expr}"),
                format!("match move {name}.invoke(move {visitor_name}, move {local}) {{ .Ok(v) => v, .Err(e) => fail {channel} {{ value: e }} }}")
            ])
        }))
    }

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

    // The loan can be forwarded through an immediate constructor if
    // its complete HIR body just stores that parameter in the sole
    // field. Neither the call nor the field may run user adjustments.
    fn constructed_loan(
        &self,
        loan: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::Call(fun, [arg]) = loan.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        if !matches!(fun.kind, E::Path(_))
            || !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
            || tcx.trait_of_assoc(id).is_some()
            || !matches!(self.check.expr_ty(arg).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == target)
            || self.check.expr_adjustments(arg).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
        {
            return None;
        }
        let local = id.as_local()?;
        let body = tcx.hir_maybe_body_owned_by(local)?;
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
            return None;
        };
        let E::Block(block, _) = body.value.kind else {
            return None;
        };
        if !block.stmts.is_empty() {
            return None;
        }
        let value = block.expr?;
        let E::Struct(_, [field], hir::StructTailExpr::None) = value.kind else {
            return None;
        };
        let E::Path(ref path) = field.expr.kind else {
            return None;
        };
        let check = tcx.typeck(local);
        if check.qpath_res(path, field.expr.hir_id) != Res::Local(key)
            || check.expr_adjustments(field.expr).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            || check.expr_ty(value).ty_adt_def()? != self.check.expr_ty(loan).ty_adt_def()?
        {
            return None;
        }
        Some(arg)
    }

    // An explicit reborrow of a mutable field of an exclusive parameter
    // can be passed in place. Do not evaluate a base twice or discard an
    // overloaded deref, a computed index, or an adjusted wrapper field.
    fn projected_loan(&self, loan: &'tcx Expr<'tcx>, target: Ty<'tcx>) -> Option<(usize, String)> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, deref) = loan.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, field) = deref.kind else {
            return None;
        };
        let E::Field(base, name) = field.kind else {
            return None;
        };
        let ty::Ref(_, owner, hir::Mutability::Mut) = *self.check.expr_ty(base).kind() else {
            return None;
        };
        let types = &self.program.types;
        if !types.is_partial_view(owner)
            || types.exclusive_view_field(owner.ty_adt_def()?.did())? != name.name
            || !matches!(self.check.expr_ty(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == target)
            || !self.check.expr_adjustments(field).is_empty()
            || !self.check.expr_adjustments(deref).is_empty()
            || self
                .check
                .expr_adjustments(base)
                .iter()
                .any(|a| !matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
        {
            return None;
        }
        let slot = self.parameter_index(base)?;
        let param = &self.program.functions[&self.key].params[slot].0;
        Some((slot, format!("{param}.{}", ident(name))))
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

        // Forward a parameter or its checked exclusive projection.
        let actual = site.get(input.index as usize)?.as_type()?;
        let (place, target) = match *actual.kind() {
            ty::Ref(_, inner, hir::Mutability::Mut) => {
                let base = if let E::Field(base, _) = loan.kind {
                    if crate::types::loan_wrapper_inner(tcx, self.check.expr_ty(base))? != inner
                        || !self.check.expr_adjustments(base).is_empty()
                    {
                        return None;
                    }
                    base
                } else {
                    loan
                };
                (base, inner)
            }
            _ => {
                let target = crate::types::loan_wrapper_inner(tcx, actual)?;
                let place = if matches!(loan.kind, E::Call(..)) {
                    self.constructed_loan(loan, target)?
                } else if let E::Struct(_, [field], hir::StructTailExpr::None) = loan.kind {
                    if !matches!(
                        field.expr.kind,
                        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, _)
                    ) || self.check.expr_adjustments(field.expr).iter().any(|a| {
                        !matches!(
                            a.kind,
                            Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                        )
                    }) {
                        return None;
                    }
                    field.expr
                } else {
                    loan
                };
                (place, target)
            }
        };
        let types = &self.program.types;
        let target_name = types.signature_type(target).ok()?;
        let (slot, input_place) = if let Some(slot) = self.parameter_index(place) {
            if function.params[slot].1 != target_name {
                return None;
            }
            (slot, function.params[slot].0.clone())
        } else {
            self.projected_loan(place, target)?
        };
        let data = target.ty_adt_def()?;
        if !data.did().is_local()
            || data.has_dtor(tcx)
            || self.check.expr_adjustments(loan).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            || types.is_partial_view(target)
            || !function.effects.mutable.contains(&slot)
            || tcx.erase_and_anonymize_regions(actual)
                != tcx.erase_and_anonymize_regions(self.check.expr_ty(loan))
        {
            return None;
        }
        let output = normalized_signature(tcx, self.key).ok()?.output();
        let (returned, error) = result_parts(tcx, output)?;
        let result = self.check.expr_ty(call);
        let (value, call_error) = result_parts(tcx, result)?;
        let erase = |ty| tcx.erase_and_anonymize_regions(ty);
        if erase(call_error) != erase(error)
            || (erase(value) != erase(returned)
                && !types
                    .option_payload(returned)
                    .is_some_and(|inner| erase(inner) == erase(value)))
        {
            return None;
        }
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
        {
            return None;
        }
        let channel = function.error.as_ref()?;
        let mut name = format!("BaLoan_{}_{}", function.name, tcx.item_name(method));
        if matches!(loan.kind, E::Call(..) | E::Struct(..)) {
            // Distinct wrapper types can have the same Blood referent
            // and result but select different Rust implementations.
            name.push_str(&format!("_{}", call.hir_id.local_id.as_u32()));
        }
        let operation = LoanOperation {
            site: call.hir_id,
            owned_input: false,
            receiver: type_param_name(param.name, param.index),
            bound: format!(
                "{name}<{}, std.Result<{}, {}>>",
                target_name,
                types.signature_type(value).ok()?,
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
            function.params[visitor].0, input_place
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
