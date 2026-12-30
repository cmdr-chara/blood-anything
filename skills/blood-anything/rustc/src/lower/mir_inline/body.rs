//! Whole-body MIR fallback for a single mutable receiver whose inputs and
//! result otherwise cross the Blood boundary as Copy values. Unlike the
//! cell interpreter this uses the caller's ordinary data representation;
//! the receiver itself remains provenance and is aliased, never copied.
use super::*;

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // A borrowed closure cannot escape into a Blood function value.
    // Keep the generic receiver in scope while evaluating the callback MIR.
    pub(crate) fn has_borrowing_callback(&self) -> bool {
        if !self.key.is_original() || !self.tcx.is_mir_available(self.id) {
            return false;
        }
        let body = self.tcx.optimized_mir(self.id);
        body.return_ty().is_unit()
            && body.args_iter().next().is_some_and(|arg| {
                matches!(body.local_decls[arg].ty.kind(),
                    ty::Ref(_, inner, hir::Mutability::Mut) if matches!(inner.kind(), ty::Param(_)))
            })
            && (!self.program.functions[&self.key].callables.is_empty()
                || body.local_decls.iter().any(|decl| {
                    matches!(decl.ty.kind(), ty::Closure(_, args)
                        if args.as_closure().upvar_tys().iter().any(|ty| {
                            matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                        }))
                }))
    }

    fn declare_element_projection(&self) {
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaElementProjection".into(),
            "pub struct BaElementProjection<T, P> { data: [T], tag: Option<()> }".into(),
        );
    }

    pub(in crate::lower) fn checked_projection(
        &mut self,
        args: ty::GenericArgsRef<'tcx>,
        element: Ty<'tcx>,
        field: &'tcx hir::Expr<'tcx>,
        range: &'tcx hir::Expr<'tcx>,
        callback: &'tcx hir::Expr<'tcx>,
    ) -> Code {
        let ty::FnDef(method, site) = *self.check.expr_ty(callback).kind() else {
            return Err("expected projection function".into());
        };
        let site = site.skip_binder();
        let base = self.expr(field)?;
        let index = self.expr(range)?;
        let bounds = self.unique_local("baCheckedRange".into());
        let sig = self.tcx.fn_sig(method).instantiate(self.tcx, site).skip_normalization().skip_binder();
        let [input] = sig.inputs() else { return Err("projection arity".into()) };
        let result = sig.output();
        let target = result.peel_refs();
        let projected = format!("BaElementProjection<{}, {}>", self.ty(element)?, self.ty(target)?);
        let body = self.tcx.optimized_mir(self.id);
        let mut machine = MirInline::structured(self, body, args);
        machine.machine = true;
        machine.effect_machine = true;
        let source = MirValue {
            ty: machine.normalize_ty(*input),
            text: base.clone(),
            shape: MirShape::MutSliceAddress {
                element,
                align: machine.mutable_element_alignment(element)?,
                projection: None,
                start: format!("{bounds}.0"),
                end: format!("{bounds}.1"),
                setup: None,
            },
        };
        let value = machine.machine_call(method, site, vec![source], result)?;
        let MirShape::MutSliceAddress { element: stored, start, end, projection, setup: Some(setup), .. } =
            value.shape else { return Err("missing checked projection address".into()) };
        if value.text != base || stored != element || projection.is_some() != machine.lower.key.args.is_none() {
            return Err("checked projection provenance".into());
        }
        if projection.is_none() {
            super::super::transparent::transparent_array(machine.tcx(), target)
                .filter(|layout| layout.element == element)
                .ok_or("unproven checked projection layout")?;
        }
        let mut success = machine.mutable_view_declarations;
        success.push(setup);
        success.push(format!("Option<{projected}>.Some({projected} {{ data: {base}.slice_mut({start}, {end}), tag: .None }})"));
        self.declare_element_projection();
        Ok(block(&[
            format!("let {bounds}: (u64, u64) = {index}"),
            format!("if {bounds}.0 <= {bounds}.1 && {bounds}.1 <= {base}.len() {} else {{ Option<{projected}>.None }}", block(&success)),
        ]))
    }

    pub(crate) fn projected_element_body(
        &mut self,
        args: ty::GenericArgsRef<'tcx>,
        element: Ty<'tcx>,
    ) -> Code {
        if !self.tcx.is_mir_available(self.id) || self.key.array_views != 0 {
            return Err("missing projected element body".into());
        }
        let body = self.tcx.optimized_mir(self.id);
        let function = &self.program.functions[&self.key];
        let mut machine = MirInline::structured(self, body, args);
        machine.machine = true;
        machine.effect_machine = true;
        let mut inputs = Vec::new();
        for (index, arg) in body.args_iter().enumerate() {
            let ty = machine.local_ty(arg);
            let shape = if index == 0 && machine.assignments(arg) == 1 {
                MirShape::MutablePlace
            } else if ty.is_integral()
                || matches!(ty.kind(), ty::Tuple(fields) if fields.iter().all(|t| t.is_integral()))
            {
                MirShape::Plain
            } else {
                return Err("projected element argument".into());
            };
            inputs.push(MirValue { text: function.params[index].0.clone(), ty, shape });
        }
        let owner = inputs[0].ty.peel_refs();
        let bounds = machine.eval_machine(inputs)?;
        let base = machine.aliases.borrow_mut().remove(&mir::RETURN_PLACE)
            .ok_or("missing projected element owner")?;
        let Some(MirShape::MutSliceAddress { element: stored, projection, setup: None, .. }) =
            machine.alias_shapes.borrow_mut().remove(&mir::RETURN_PLACE) else {
            return Err("missing projected element address".into());
        };
        let ty::Adt(def, params) = *owner.kind() else {
            return Err("projected element receiver".into());
        };
        if projection.is_none() {
            let output = machine.local_ty(mir::RETURN_PLACE).peel_refs();
            super::super::transparent::transparent_array(machine.tcx(), output)
                .filter(|layout| layout.element == element)
                .ok_or("unproven projected element layout")?;
        }
        if stored != element || projection.is_some() != machine.lower.key.args.is_none()
            || !def.non_enum_variant().fields.iter().any(|field| {
                let ty = machine.normalize_ty(field.ty(machine.tcx(), params).skip_normalization());
                machine.lower.program.types.vec_element(ty) == Some(element)
                    && base == format!("{}.{}", function.params[0].0, ident(field.name))
            })
        {
            return Err("projected element storage".into());
        }
        self.declare_element_projection();
        let range = self.unique_local("baElementRange".into());
        Ok(block(&[
            format!("let {range}: (u64, u64) = {bounds}"),
            format!("{} {{ data: {base}.slice_mut({range}.0, {range}.1), tag: .None }}",
                function.output),
        ]))
    }

    pub(crate) fn local_effect_machine(&mut self) -> Code {
        if self.key.array_views != 0
            || !self.tcx.is_mir_available(self.id)
            || self.tcx.intrinsic(self.id).is_some()
        {
            return Err("unsupported machine body".into());
        }
        let signature = self.tcx.fn_sig(self.id).skip_binder();
        let write = self.program.functions[&self.key].field_slice.as_ref()
            .filter(|view| view.projected_write());
        if signature.c_variadic()
            || (signature.safety().is_unsafe() && !write.is_some_and(|view| view.unchecked_write()))
        {
            return Err("unsupported machine signature".into());
        }
        let body = self.tcx.optimized_mir(self.id);
        let params = &self.program.functions[&self.key].params;
        let record = &self.program.functions[&self.key].callback_record;
        let extra = record.len().saturating_sub(1);
        if body.arg_count + extra != params.len() || body.arg_count == 0 {
            return Err("machine body boundary".into());
        }
        let generic = self.key.args.is_none();
        // A projected assignment borrows the container under the same
        // substitution as the access method that lends its destination.
        let args = self.key.args
            .or_else(|| write.map(|view| view.args))
            .unwrap_or_else(|| ty::GenericArgs::identity_for_item(self.tcx, self.id));
        let mut machine = MirInline::structured(self, body, args);
        machine.machine = true;
        machine.effect_machine = true;
        let output = machine.instantiate_ty(body.return_ty());
        if (!generic && args.has_non_region_param())
            || output.has_non_region_param()
            || !(output.is_unit() || machine.machine_erased_copy(output, 0))
            || output.walk().any(|part| part.as_type().is_some_and(|part| part.is_ref()))
        {
            return Err("machine body output".into());
        }
        let mut env = HashMap::new();
        let mut mutable_receiver = false;
        for (index, arg) in body.args_iter().enumerate() {
            let input = machine.instantiate_ty(body.local_decls[arg].ty);
            if !generic && input.has_non_region_param() {
                return Err("machine body input".into());
            }
            if index == 0 && !record.is_empty() {
                if machine.assignments(arg) != 1 {
                    return Err("reassigned callback record".into());
                }
                let mut callbacks = params[body.arg_count..].iter();
                let mut fields = Vec::new();
                for &ty in record {
                    let (text, shape) = if ty.is_ref() {
                        (params[0].0.clone(), MirShape::MutablePlace)
                    } else {
                        let callback = callbacks.next().ok_or("missing callback parameter")?;
                        (callback.0.clone(), MirShape::FnInput)
                    };
                    fields.push(MirValue { text, ty, shape });
                }
                env.insert(arg, MirValue {
                    text: String::new(), ty: input, shape: MirShape::LoanRecord(fields),
                });
                continue;
            }
            if matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                if index != 0 || machine.assignments(arg) != 1 {
                    return Err("machine body receiver".into());
                }
                mutable_receiver = true;
                machine.aliases.borrow_mut().insert(arg, params[index].0.clone());
                machine
                    .alias_shapes
                    .borrow_mut()
                    .insert(arg, MirShape::MutablePlace);
                continue;
            }
            if let ty::Param(param) = input.kind()
                && machine.lower.program.functions[&machine.lower.key].callables.contains_key(&param.index)
                && machine.assignments(arg) == 1
            {
                env.insert(arg, MirValue {
                    text: params[index].0.clone(), ty: input, shape: MirShape::FnInput,
                });
                continue;
            }
            if input.walk().any(|part| part.as_type().is_some_and(|part| part.is_ref()))
                || !machine.machine_erased_copy(input, 0)
            {
                return Err("machine body input".into());
            }
            env.insert(
                arg,
                MirValue {
                    text: params[index].0.clone(),
                    ty: input,
                    shape: MirShape::Plain,
                },
            );
        }
        if !mutable_receiver && record.is_empty() {
            return Err("machine body effect".into());
        }
        machine.eval_machine_seeded(env, Vec::new(), None)
    }
}
