//! A function pointer applied only to its companion trait object. Reborrow
//! the object in place. No handle or captured reference leaves the call.
use super::*;
use hir::ExprKind as E;

pub(crate) struct Callback {
    pub site: hir::HirId,
    pub result: String,
    principal: DefId,
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Callback> {
    let tcx = types.tcx;
    let [state, tag, object, callback] = sig.inputs() else {
        return None;
    };
    if body.params.len() != 4 {
        return None;
    }
    let ty::Ref(_, inner, hir::Mutability::Mut) = *object.kind() else {
        return None;
    };
    let ty::Dynamic(predicates, _) = *inner.kind() else {
        return None;
    };
    let principal = predicates.principal()?.skip_binder();
    if predicates.len() != 1
        || !principal.args.is_empty()
        || !principal.def_id.is_local()
        || !matches!(state.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        || !(types.is_copy(*tag)
            || tag.ty_adt_def().is_some_and(|adt| {
                adt.is_enum()
                    && !adt.has_dtor(tcx)
                    && adt.variants().iter().all(|v| v.fields.is_empty())
            }))
        || !matches!(callback.kind(), ty::FnPtr(..))
        || sig.safety().is_unsafe()
        || sig
            .inputs_and_output
            .iter()
            .any(|t| t.has_non_region_param())
        || types.borrowed(sig.output())
    {
        return None;
    }
    let pointer = tcx.instantiate_bound_regions_with_erased(callback.fn_sig(tcx));
    let erase = |t: Ty<'tcx>| tcx.erase_and_anonymize_regions(t);
    if pointer.safety().is_unsafe()
        || pointer.c_variadic()
        || !matches!(pointer.inputs(), [arg] if erase(*arg) == erase(*object))
        || erase(pointer.output()) != erase(sig.output())
    {
        return None;
    }
    let (ok, err) = result_parts(tcx, sig.output())?;
    let result = format!(
        "std.Result<{}, {}>",
        types.signature_type(ok).ok()?,
        types.blood(err).ok()?
    );
    let PatKind::Binding(hir::BindingMode::NONE, obj, _, None) = body.params[2].pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, fun, _, None) = body.params[3].pat.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let site = std::cell::Cell::new(None);
    let argument = std::cell::Cell::new(None);
    if !only_path_uses(body, fun, &|id| {
        let hir::Node::Expr(call) = tcx.parent_hir_node(id) else {
            return false;
        };
        let E::Call(callee, [arg]) = call.kind else {
            return false;
        };
        callee.hir_id == id
            && loan_path_local(check, arg) == Some(obj)
            && object_reborrow(check.expr_adjustments(arg))
            && erase(check.expr_ty_adjusted(arg)) == erase(*object)
            && site.replace(Some(call.hir_id)).is_none()
            && argument.replace(Some(arg.hir_id)).is_none()
    }) || !only_borrow_uses(body, obj, &HashSet::from([argument.get()?]))
    {
        return None;
    }
    Some(Callback {
        site: site.get()?,
        result,
        principal: principal.def_id,
    })
}

// The adapter owns two distinct loans. Pass the original records separately
// instead of storing snapshots of the referenced values in a new record.
pub(crate) struct Forward {
    target: DefId,
    principal: DefId,
    state_field: String,
    tag_field: String,
    query: DefId,
    method: DefId,
    tag_record: String,
    result: String,
}

pub(super) fn forward<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<(Forward, String)> {
    let tcx = types.tcx;
    let [this] = sig.inputs() else { return None };
    let [param] = body.params else { return None };
    let ty::Ref(_, owner, hir::Mutability::Mut) = *this.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    if !def.did().is_local()
        || !def.is_struct()
        || def.repr().packed()
        || def.has_dtor(tcx)
        || !args.iter().all(|arg| arg.as_region().is_some())
        || sig.safety().is_unsafe()
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    let E::Call(fun, [arg, tag, object, access]) = tail.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, slot) = arg.kind else {
        return None;
    };
    let E::Field(state, field) = slot.kind else {
        return None;
    };
    let E::Field(query, selected) = tag.kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [], _) = query.kind else {
        return None;
    };
    let ty::FnDef(target, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let ty::FnDef(method, _) = *check.expr_ty(access).kind() else {
        return None;
    };
    let query_id = check.type_dependent_def_id(query.hir_id)?;
    let project = |expr: &Expr<'tcx>| {
        let E::Field(base, name) = expr.kind else {
            return None;
        };
        (loan_path_local(check, base) == Some(root)
            && builtin_reborrow(check.expr_adjustments(base))
            && tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(base))
                == tcx.erase_and_anonymize_regions(owner))
        .then_some(name.name)
    };
    let object_field = project(object)?;
    if project(receiver)? != object_field
        || project(state)? == object_field
        || !matches!(fun.kind, E::Path(_))
        || !matches!(access.kind, E::Path(_))
        || ![state, slot, arg, receiver, query, tag, tail]
            .iter()
            .all(|expr| builtin_reborrow(check.expr_adjustments(expr)))
        || !object_reborrow(check.expr_adjustments(object))
        || !matches!(
            check.expr_ty_adjusted(receiver).kind(),
            ty::Ref(_, _, hir::Mutability::Not)
        )
        || !matches!(
            check.expr_ty(object).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        )
        || !matches!(
            check.expr_ty(state).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        )
        || track_caller(tcx, target)
    {
        return None;
    }
    let callee = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
    let signature = normalized_signature(tcx, Key::original(target)).ok()?;
    let callback = prove(types, callee, signature)?;
    let principal = callback.principal;
    let erase = |t: Ty<'tcx>| tcx.erase_and_anonymize_regions(t);
    let valid_method = |id| {
        tcx.trait_of_assoc(id) == Some(principal)
            && tcx.generics_of(id).own_params.is_empty()
            && !tcx.fn_sig(id).skip_binder().safety().is_unsafe()
            && tcx
                .opt_associated_item(id)
                .is_some_and(|item| item.is_method())
            && !track_caller(tcx, id)
    };
    let state_ty = check.expr_ty(state).peel_refs();
    let tag_ty = check.expr_ty(query);
    let record = |t: Ty<'tcx>| {
        t.ty_adt_def().is_some_and(|adt| {
            adt.is_struct() && adt.did().is_local() && !adt.repr().packed() && !adt.has_dtor(tcx)
        }) && !types.borrowed(t)
            && !types.is_partial_view(t)
    };
    if !valid_method(method)
        || !valid_method(query_id)
        || !record(state_ty)
        || !record(tag_ty)
        || erase(check.expr_ty(object)) != erase(signature.inputs()[2])
        || erase(check.expr_ty(arg)) != erase(signature.inputs()[0])
        || erase(check.expr_ty(tag)) != erase(signature.inputs()[1])
        || erase(signature.output()) != erase(sig.output())
    {
        return None;
    }
    Some((
        Forward {
            target,
            principal,
            state_field: ident(field),
            tag_field: ident(selected),
            query: query_id,
            method,
            tag_record: types.blood(tag_ty).ok()?,
            result: callback.result,
        },
        types.blood(state_ty).ok()?,
    ))
}

impl Forward {
    pub(super) fn signature<'tcx>(&self, tcx: TyCtxt<'tcx>, f: &mut Function<'tcx>, state: String) {
        f.params = vec![
            ("state".into(), state),
            ("object".into(), "BaObject".into()),
        ];
        f.generics
            .push(format!("BaObject: {}", trait_name(tcx, self.principal)));
        f.effects.mutable.extend([0, 1]);
        f.erased_borrows = true;
    }

    pub(super) fn render<'tcx>(
        &self,
        program: &Program<'tcx>,
        caller: Key<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
    ) -> Code {
        let key = Key::original(self.target);
        let target = program
            .functions
            .get(&key)
            .ok_or("missing object callback")?;
        if target.object_callback.is_none()
            || target.params.len() != 4
            || target.error != program.functions[&caller].error
        {
            return Err("unavailable object callback".into());
        }
        let tcx = program.types.tcx;
        let witness = trait_name(tcx, self.principal);
        for (method, mode, result, fallible) in [
            (self.query, "", &self.tag_record, false),
            (self.method, "mut ", &self.result, true),
        ] {
            let name = ident(tcx.item_name(method));
            lower.operations.push(Operation {
                owner: self.principal,
                method,
                declaration: format!("fn {name}({mode}arg0: Self) -> {result}"),
                name,
                result: result.clone(),
                arg_count: 1,
                fallible,
                error_value: fallible && target.error_value,
                projection: None,
                method_types: Vec::new(),
                constant: false,
                witness: None,
                byte_buffer_args: Vec::new(),
                nested_witness: None,
            });
        }
        lower.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![Some(0), None, Some(1), None],
        });
        let transfer = if target.owned.contains(&1) {
            "move "
        } else {
            ""
        };
        let propagate = if target.error.is_some() { "?" } else { "" };
        let read = ident(tcx.item_name(self.query));
        let method = ident(tcx.item_name(self.method));
        Ok(format!(
            "{{ let tags = {witness}.{read}(object); {}<BaObject>(mut state.{}, {transfer}tags.{}, mut object, {{ (mut item: BaObject) -> {} => {witness}.{method}(mut item) }}){propagate} }}",
            target.name, self.state_field, self.tag_field, self.result
        ))
    }
}
