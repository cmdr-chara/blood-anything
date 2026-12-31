use super::*;
use crate::program::builtin_reborrow;

// A transparent wrapper returned unchanged is already represented by the
// caller's mutable argument. Require a single success site and a fixed
// binding. A different wrapper or a stored Result could redirect the loan.
pub(crate) fn loan_pair_site<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<hir::HirId> {
    let PatKind::Binding(hir::BindingMode::NONE, owner, _, None) = body.params.first()?.pat.kind
    else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let check = tcx.typeck_body(body.id());
    let constructor = |e: &Expr<'tcx>, lang| {
        if let E::Call(fun, [_]) = e.kind
            && let E::Path(ref path) = fun.kind
            && let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, fun.hir_id)
        {
            tcx.is_lang_item(tcx.parent(id), lang)
        } else {
            false
        }
    };
    let E::Call(_, [pair]) = tail.kind else {
        return None;
    };
    let E::Tup([value, returned]) = pair.kind else {
        return None;
    };
    if !constructor(tail, crate::LangItem::ResultOk)
        || !matches!(returned.kind, E::Path(ref path)
            if check.qpath_res(path, returned.hir_id) == Res::Local(owner))
        || [value, returned, pair]
            .iter()
            .any(|e| !check.expr_adjustments(e).is_empty())
        || result_exits(body.value).into_iter().any(|site| {
            site != tail.hir_id
                && site != body.value.hir_id
                && !constructor(tcx.hir_expect_expr(site), crate::LangItem::ResultErr)
        })
    {
        return None;
    }
    Some(pair.hir_id)
}

// Blood cannot declare a method-generic operation on a trait. When a
// visitor consumes an exclusive loan, bind the input and result types on a
// separate trait at the call site. The visitor still owns the dispatch.
#[derive(PartialEq)]
pub struct VisitorOperation {
    pub site: hir::HirId,
    // Shared operations already have a declaration on the generic callee.
    pub name: Option<String>,
    pub initial_flag: Option<bool>,
    // An associated function without a receiver only borrows its input.
    pub detached: Option<DefId>,
    pub receiver: String,
    pub bound: String,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn shared_operation_call(
        &mut self,
        key: Key<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        instantiation: Option<ty::GenericArgsRef<'tcx>>,
    ) -> Option<String> {
        let [source, borrow] = *args else { return None };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, object) = borrow.kind else {
            return None;
        };
        let ty::Param(param) = *self.check.expr_ty(object).kind() else { return None };
        let [prefix @ .., last] = self.check.expr_adjustments(borrow) else { return None };
        if !matches!(last.kind, Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize))
            || !builtin_reborrow(prefix)
        {
            return None;
        }
        let source_slot = self.parameter_index(source)?;
        let object_slot = self.parameter_index(object)?;
        let caller = &self.program.functions[&self.key];
        let callee = &self.program.functions[&key];
        let op = callee.shared_operation.as_ref()?;
        let tcx = self.tcx;
        let site = instantiation?;
        let result = site.get(0)?.as_type()?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let sig = normalized_signature(tcx, key).ok()?;
        let erase = |ty| tcx.erase_and_anonymize_regions(ty);
        // Both places must be the original parameters. In particular, a
        // deref coercion on the object could invoke arbitrary Rust code.
        if !self.key.is_original()
            || !caller.owned.contains(&object_slot)
            || !caller.traits.iter().any(|&(_, index)| index == param.index)
            || caller.effects.mutable.contains(&source_slot)
            || !callee.effects.mutable.is_empty()
            || !callee.effects.fails.is_empty()
            || !callee.effects.needs.is_empty()
            || callee.todo.is_some()
            || erase(self.check.expr_ty_adjusted(source)) != sig.inputs()[0]
            || !builtin_reborrow(self.check.expr_adjustments(source))
            || !self.check.expr_adjustments(object).is_empty()
            || erase(self.check.expr_ty_adjusted(borrow)) != sig.inputs()[1]
            || result.has_non_region_param()
            || self.program.types.borrowed(result)
            || !result.is_freeze(tcx, env)
            || self.program.types.is_partial_view(result)
            || (!key.is_original() && sig.output() != erase(result))
        {
            return None;
        }
        let instance = ty::Instance::try_resolve(tcx, env, op.method, site).ok()??;
        if !matches!(instance.def, ty::InstanceKind::Item(_)) || track_caller(tcx, instance.def_id()) {
            return None;
        }
        let output = self.ty(result).ok()?;
        let receiver = type_param_name(param.name, param.index);
        let (source_name, source_ty) = caller.params.get(source_slot)?;
        let (object_name, object_ty) = caller.params.get(object_slot)?;
        if source_ty != &callee.params[0].1 || object_ty != &receiver {
            return None;
        }
        // A Blood implementor can supply only one output per witness.
        let bound = format!("{}<{output}>", op.name);
        if self.visitor_operations.iter().any(|existing| {
            existing.name.is_none() && existing.receiver == receiver && existing.bound != bound
        }) {
            return None;
        }
        let type_args = if key.is_original() {
            format!("{output}, {receiver}")
        } else {
            receiver.clone()
        };
        let call = format!("{}<{type_args}>({source_name}, {object_name})", callee.name);
        self.visitor_operations.push(VisitorOperation {
            site: borrow.hir_id,
            name: None,
            initial_flag: None,
            detached: None,
            receiver,
            bound,
        });
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![Some(source_slot), Some(object_slot)],
        });
        Some(call)
    }

    pub(super) fn parameter_index(&self, expr: &Expr<'tcx>) -> Option<usize> {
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
    ) -> Option<(&'tcx Expr<'tcx>, Option<bool>)> {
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
        let flag = crate::program::loan_initializer(&self.program.types, body, self.check.expr_ty(loan))?;
        Some((arg, flag.map(|(_, _, value)| value)))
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
        let function = &self.program.functions[&self.key];
        if function.loan_pair.is_some()
            && self.parameter_index(base) == Some(0)
            && crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(base)) == Some(target)
            && matches!(self.check.expr_ty(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == target)
            && [base, field, deref]
                .iter()
                .all(|e| self.check.expr_adjustments(e).is_empty())
        {
            return Some((0, function.params[0].0.clone()));
        }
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

    // T::deserialize(&mut de) selects its implementation from T alone. The
    // loan and the result are fixed at the call, so they are parameters of
    // a separate trait, as for a visitor.
    pub(super) fn detached_operation(
        &mut self,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        call: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let [loan] = *args else { return None };
        let tcx = self.tcx;
        let E::Call(fun, _) = call.kind else { return None };
        let ty::FnDef(_, site) = *self.check.expr_ty(fun).kind() else { return None };
        let site = site.skip_binder();
        let ty::Param(param) = *site.types().next()?.kind() else { return None };
        let owner = tcx.trait_of_assoc(method)?;
        let [input] = tcx.generics_of(method).own_params.as_slice() else { return None };
        let signature = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        let function = &self.program.functions[&self.key];
        if self.key.args.is_some()
            || signature.safety().is_unsafe()
            || signature.c_variadic()
            || !matches!(signature.inputs(), [data]
                if matches!(data.kind(), ty::Param(p) if p.index == input.index))
            || !function.traits.contains(&(owner, param.index))
        {
            return None;
        }
        let actual = site.get(input.index as usize)?.as_type()?;
        let ty::Ref(_, target, hir::Mutability::Mut) = *actual.kind() else { return None };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = loan.kind else { return None };
        let types = &self.program.types;
        let data = target.ty_adt_def()?;
        // The loan starts at a local or at a field of an exclusive
        // parameter: no user deref and no computed index is evaluated.
        let stable = match place.kind {
            E::Path(_) => self.expr_local(place).is_some(),
            E::Field(base, _) => self.parameter_index(base).is_some_and(|slot| {
                function.effects.mutable.contains(&slot)
                    && !types.is_partial_view(self.check.expr_ty(base).peel_refs())
            }) && self.check.expr_adjustments(base).iter()
                .all(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin))),
            _ => false,
        };
        if !stable
            || self.check.expr_ty(place) != target
            || !self.check.expr_adjustments(place).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(loan))
            || !data.did().is_local()
            || data.has_dtor(tcx)
            || types.is_partial_view(target)
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let result = tcx.try_normalize_erasing_regions(
            env,
            ty::Unnormalized::new_wip(self.check.expr_ty(call)),
        ).ok()?;
        let (value, error) = result_parts(tcx, result)?;
        if !matches!(value.kind(), ty::Param(p) if p.index == param.index)
            || error.has_non_region_param()
            || types.borrowed(error)
        {
            return None;
        }
        let receiver = type_param_name(param.name, param.index);
        let name = format!("BaLoan_{}_{}", function.name, tcx.item_name(method));
        let operation = VisitorOperation {
            site: call.hir_id,
            initial_flag: None,
            detached: Some(owner),
            bound: format!(
                "{name}<{}, std.Result<{receiver}, {}>>",
                types.signature_type(target).ok()?,
                types.signature_type(error).ok()?
            ),
            receiver,
            name: Some(name.clone()),
        };
        if self.unique_local(name.clone()) != name
            || self.visitor_operations.iter().any(|op| op.name == operation.name && *op != operation)
        {
            return None;
        }
        let receiver_name = operation.receiver.clone();
        let place = self.expr(place).ok()?;
        self.visitor_operations.push(operation);
        let invoke = format!("{name}.invoke<{receiver_name}>(mut {place})");
        Some(invoke)
    }

    pub(super) fn visitor_operation(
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
        let mut initial_flag = None;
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
            ty::Adt(def, args) if let Some(field) = self.program.types.exclusive_loan(actual) => {
                let field = def.all_fields().find(|f| f.name == field)?;
                let ty = tcx.type_of(field.did).instantiate(tcx, args).skip_normalization();
                let ty::Ref(_, target, hir::Mutability::Mut) = *ty.kind() else {
                    return None;
                };
                let (arg, flag) = self.constructed_loan(loan, target)?;
                initial_flag = Some(flag?);
                (arg, target)
            }
            _ => {
                let target = crate::types::loan_wrapper_inner(tcx, actual)?;
                let place = if matches!(loan.kind, E::Call(..)) {
                    self.constructed_loan(loan, target)?.0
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
        let returned = if function.loan_pair.is_some() {
            let ty::Tuple(parts) = returned.kind() else {
                return None;
            };
            parts[0]
        } else {
            returned
        };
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
        let operation = VisitorOperation {
            site: call.hir_id,
            initial_flag,
            detached: None,
            receiver: type_param_name(param.name, param.index),
            bound: format!(
                "{name}<{}, std.Result<{}, {}>>",
                target_name,
                types.signature_type(value).ok()?,
                types.signature_type(error).ok()?
            ),
            name: Some(name.clone()),
        };
        if self.unique_local(name.clone()) != name
            || self
                .visitor_operations
                .iter()
                .any(|op| op.name == operation.name && *op != operation)
        {
            return None;
        }
        self.visitor_operations.push(operation);
        let flag = initial_flag.map(|value| format!(", {value}")).unwrap_or_default();
        let invoke = format!(
            "{name}.invoke(move {}, mut {}{flag})",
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
