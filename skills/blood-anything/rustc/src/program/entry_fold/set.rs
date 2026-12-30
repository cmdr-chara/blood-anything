//! A private HashSet insertion predicate over a borrowed remaining Vec iterator.
use super::*;

pub(crate) struct AllInserted {
    item: String,
    state: String,
}

impl AllInserted {
    pub(super) fn signature(&self, function: &mut Function<'_>) {
        if self.item == "K" {
            function.generics.push(KEY_BOUND.into());
        }
        function
            .params
            .push(("items".into(), format!("Vec<{}>", self.item)));
        function.params.push(("state".into(), self.state.clone()));
        function.effects.mutable.insert(0);
        function.owned.insert(1);
        function.output = "bool".into();
    }

    // The first duplicate is consumed. No operation observes set order.
    pub(super) fn render(&self) -> String {
        format!(
            "{{
    let seen: Set<{}> = Set.new()
    while items.len() > 0 {{
        let item = match (try items.remove(0u64)) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        if !seen.insert(move item) {{ return false }}
    }}
    true
}}",
            self.item
        )
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<AllInserted> {
    let tcx = types.tcx;
    let &[borrow, state] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, source, hir::Mutability::Mut) = *borrow.kind() else {
        return None;
    };
    let body = tcx.hir_body_owned_by(key.id.as_local()?);
    let [input, builder] = body.params else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let [stmt] = block.stmts else { return None };
    let hir::StmtKind::Let(binding) = stmt.kind else {
        return None;
    };
    let init = binding.init?;
    let E::Call(constructor, [argument]) = init.kind else {
        return None;
    };
    let tail = block.expr?;
    let E::MethodCall(_, iter, [predicate], _) = tail.kind else {
        return None;
    };
    let E::Closure(closure) = predicate.kind else {
        return None;
    };
    let step = tcx.hir_body(closure.body);
    let [element] = step.params else { return None };
    let action = direct_tail(step.value).unwrap_or(step.value);
    let E::MethodCall(_, target, [value], _) = action.kind else {
        return None;
    };

    let check = tcx.typeck(key.id.as_local()?);
    let ty::Adt(set, args) = *check.expr_ty(init).kind() else {
        return None;
    };
    let ty::FnDef(new, _) = *check.expr_ty(constructor).kind() else {
        return None;
    };
    let inherent = |id: DefId, name: &str| {
        tcx.item_name(id).as_str() == name
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                tcx.type_of(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()
                    == Some(set)
            })
    };
    let method = check.type_dependent_def_id(tail.hir_id)?;
    if binding.els.is_some()
        || ![argument, iter, target, value]
            .iter()
            .all(|e| matches!(e.kind, E::Path(_)))
        || !tcx.is_diagnostic_item(sym::HashSet, set.did())
        || !types.global_allocator(args)
        || !matches!(constructor.kind, E::Path(_))
        || !inherent(new, "with_hasher")
        || local_path_binding(check, argument)? != by_value(builder.pat)?
        || !check.expr_adjustments(argument).is_empty()
        || tcx.trait_of_assoc(method)? != tcx.lang_items().iterator_trait()?
        || tcx.item_name(method).as_str() != "all"
        || local_path_binding(check, iter)? != by_value(input.pat)?
        || check.node_args(tail.hir_id).type_at(0) != check.expr_ty(iter).builtin_deref(true)?
        || !builtin_reborrow(check.expr_adjustments(iter))
        || !inherent(check.type_dependent_def_id(action.hir_id)?, "insert")
        || local_path_binding(check, target)? != by_value(binding.pat)?
        || local_path_binding(check, value)? != by_value(element.pat)?
        || !check.expr_adjustments(value).is_empty()
    {
        return None;
    }
    // Prove the default builder and key domain for each substitution.
    // User-defined Hash, Eq, BuildHasher and Iterator::all can all have effects.
    let default = tcx.generics_of(set.did()).param_at(1, tcx);
    let random = tcx
        .type_of(default.def_id)
        .instantiate(tcx, args)
        .skip_normalization();
    let item = if matches!(source.kind(), ty::Param(_)) && key.args.is_none() {
        if !matches!(state.kind(), ty::Param(_)) || state == source {
            return None;
        }
        let ty::Alias(_, projection) = *args.type_at(0).kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projection.kind else {
            return None;
        };
        if def_id != tcx.get_diagnostic_item(sym::IteratorItem)?
            || projection.args.type_at(0) != source
        {
            return None;
        }
        declare_entry_key(types);
        "K".into()
    } else {
        if state != random
            || source.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
        {
            return None;
        }
        primitive_key(types, types.vec_into_iter_item(source)?)?
    };
    Some(AllInserted {
        item,
        state: types.blood(random).ok()?,
    })
}
