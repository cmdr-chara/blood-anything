//! Exclusive map projections are valid for the duration of one operation.
//! A generic witness exchanges the exact field, then restores it on exit.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // String references have the same value equality as owned text.
    // Standard HashSet collection observes membership alone. No callback
    // may intervene between keys() and collect() or observe their order.
    fn text_key_set(&self, output: Ty<'tcx>) -> bool {
        self.program.types.hash_set(output)
            && matches!(output.kind(), ty::Adt(_, args)
                if matches!(args.type_at(0).kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if inner.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))))
    }

    pub(super) fn collect_text_keys(
        &mut self,
        keys: &'tcx Expr<'tcx>,
        output: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, source, [], _) = keys.kind else {
            return Ok(None);
        };
        if !self.text_key_set(output) || !self.inherent_std_call(keys, "keys") {
            return Ok(None);
        }
        let ty::Ref(_, table, hir::Mutability::Not) = *self.check.expr_ty(source).kind() else {
            return Ok(None);
        };
        let ty::Adt(_, args) = *table.kind() else {
            return Ok(None);
        };
        let types = &self.program.types;
        if !types.hash_map(table)
            || !types.snapshot_cloneable_data(table)
            || !args
                .type_at(0)
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(source))
        {
            return Ok(None);
        }
        // Evaluate the shared map expression once. Materialize each key
        // before insertion so the view into the table cannot escape.
        let value = self.expr(source)?;
        let map = self.unique_local("baKeySource".into());
        let key = self.unique_local("baTextKey".into());
        let set = self.unique_local("baKeySet".into());
        Ok(Some(block(&[
            format!("let {map} = {value}"),
            format!("let {set} = Set.new<str>()"),
            format!("for {key} in {map}.keys_view() {{ {set}.insert(({key}).clone()) }}"),
            set,
        ])))
    }

    // Re-prove inherited Self operations on a concrete map wrapper.
    // Self is affine, so the ordinary Copy specialization is unavailable.
    pub(super) fn map_default_receiver(&self, target: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let ty::Adt(def, _) = *actual.kind() else {
            return false;
        };
        if !def.is_struct()
            || def.has_dtor(tcx)
            || tcx.trait_of_assoc(target).is_none()
            || tcx.generics_of(target).count() != 1
            || !tcx.defaultness(target).has_value()
        {
            return false;
        }
        let sig = tcx
            .fn_sig(target)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [receiver, ..] = sig.inputs() else {
            return false;
        };
        let ty::Ref(_, inner, mode) = *receiver.kind() else {
            return false;
        };
        let [field] = &def.non_enum_variant().fields.raw[..] else {
            return false;
        };
        let table = tcx
            .type_of(field.did)
            .instantiate_identity()
            .skip_normalization();
        let types = &self.program.types;
        matches!(inner.kind(), ty::Param(p) if p.index == 0)
            && match mode {
                hir::Mutability::Mut => !types.borrowed(sig.output()),
                hir::Mutability::Not => self.text_key_set(sig.output())
                    || target.as_local()
                        .and_then(|id| tcx.hir_maybe_body_owned_by(id))
                        .and_then(|body| MapVisit::entries(types, body, actual)).is_some(),
            }
            && types.concrete_hash_map(table)
            && !types.borrowed(table)
            && types.snapshot_cloneable_data(actual)
    }

    pub(super) fn map_destination(
        &mut self,
        map: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        if let Some(place) = self.exclusive_place(map, setup)? {
            return Ok(Some(place));
        }
        let E::MethodCall(_, receiver, [], _) = map.kind else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let Some(method) = self.check.type_dependent_def_id(map.hir_id) else {
            return Ok(None);
        };
        let Some(owner) = tcx.trait_of_assoc(method) else {
            return Ok(None);
        };
        let ty::Ref(_, table, hir::Mutability::Mut) = *self.check.expr_ty(map).kind() else {
            return Ok(None);
        };
        let types = &self.program.types;
        if !owner.is_local()
            || !types.concrete_hash_map(table)
            || types.borrowed(table)
            || !types.snapshot_cloneable_data(table)
            || tcx.generics_of(method).count() != 1
            || tcx.defaultness(method).has_value()
            || !self.fixed_local(receiver)
            || !self.mutable_parameter_root(receiver)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !matches!(
                self.check.expr_ty(receiver).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Ok(None);
        }
        let root = self.expr_local(receiver).ok_or("map projection receiver")?;
        let index = *self.origins.get(&root).ok_or("map projection origin")?;
        let base = self.expr(receiver)?;
        let ty::Adt(_, args) = *table.kind() else {
            return Ok(None);
        };
        let proof = |target| {
            let (field, ty) = crate::program::borrowed_field(tcx, target, hir::Mutability::Mut)?;
            (ty == table).then_some(field)
        };
        let actual = self.check.expr_ty(receiver).peel_refs();
        if self.check.node_args(map.hir_id).type_at(0) != actual {
            return Err("map projection through indirect receiver".into());
        }
        self.effects.mutable.insert(index);
        if !actual.has_non_region_param() {
            let (target, _) = self.resolved(method, self.check.node_args(map.hir_id));
            if method != target
                && let Some(field) = proof(target)
            {
                return Ok(Some(format!("{base}.{field}")));
            }
            return Err("unproven concrete map projection".into());
        }
        if self.bound_trait(method, actual) != Some(owner) {
            return Ok(None);
        }
        let mut fields = HashMap::new();
        for &imp in types.all_trait_impls.get(&owner).into_iter().flatten() {
            let field = tcx
                .impl_item_implementor_ids(imp)
                .get(&method)
                .copied()
                .and_then(proof)
                .ok_or("unproven map field projection")?;
            fields.insert(imp, field);
        }
        if fields.is_empty() {
            return Err("missing map projection".into());
        }
        // Keep this operation distinct from an ordinary call to the getter.
        let name = format!("baExchange_{}", tcx.item_name(method));
        if tcx
            .associated_items(owner)
            .in_definition_order()
            .any(|item| item.is_fn() && tcx.item_name(item.def_id).as_str() == name)
        {
            return Err("map exchange operation name collision".into());
        }
        let data = self.ty(table)?;
        self.operations.push(Operation {
            owner,
            method,
            declaration: format!("fn {name}(mut arg0: Self, move arg1: {data}) -> {data}"),
            name: name.clone(),
            result: data.clone(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            concrete_witness: false,
            witness: Some(Witness::MapExchange(fields)),
            nested_witness: None,
            byte_buffer_args: Vec::new(),
        });
        let temp = self.unique_local("baMapSlot".into());
        let call = format!("{}.{name}", crate::types::trait_name(tcx, owner));
        let key = self.ty(args.type_at(0))?;
        let value = self.ty(args.type_at(1))?;
        setup.push(format!(
            "let {temp}: {data} = {call}(mut {base}, Map.new<{key}, {value}>())"
        ));
        setup.push(format!("defer {call}(mut {base}, move {temp})"));
        Ok(Some(temp))
    }
}
