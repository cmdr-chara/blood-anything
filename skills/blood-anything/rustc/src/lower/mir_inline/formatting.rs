use super::*;

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    // Choose a unique method by the formatting protocol. The subsequent
    // dataflow check verifies the exact method selected by Display.
    fn fmt_protocol_method(&self, trait_id: DefId) -> Option<DefId> {
        let tcx = self.tcx();
        if tcx.generics_of(trait_id).count() != 1 {
            return None;
        }
        let mut methods = tcx
            .associated_items(trait_id)
            .in_definition_order()
            .filter(|item| item.is_method())
            .filter_map(|item| self.fmt_signature(item.def_id));
        let method = methods.next()?;
        methods.next().is_none().then_some(method)
    }

    fn fmt_error_def(&self) -> Option<DefId> {
        let tcx = self.tcx();
        let display = tcx.get_diagnostic_item(sym::Display)?;
        let method = tcx
            .associated_items(display)
            .in_definition_order()
            .find(|item| item.is_method())?;
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method.def_id)
                .instantiate_identity()
                .skip_normalization(),
        );
        let (_, error) = crate::types::result_parts(tcx, sig.output())?;
        match error.kind() {
            ty::Adt(def, _) => Some(def.did()),
            _ => None,
        }
    }

    fn fmt_signature(&self, method: DefId) -> Option<DefId> {
        let tcx = self.tcx();
        if tcx.generics_of(method).count() != 1 {
            return None;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method)
                .instantiate_identity()
                .skip_normalization(),
        );
        let inputs = sig.inputs();
        if inputs.len() != 2
            || !matches!(inputs[0].kind(), ty::Ref(_, receiver, hir::Mutability::Not)
                if matches!(receiver.kind(), ty::Param(param) if param.index == 0))
        {
            return None;
        }
        let formatter_type = tcx.get_diagnostic_item(sym::Formatter);
        let error_type = self.fmt_error_def();
        let formatter_is = |input: Ty<'tcx>| {
            matches!(
                input.kind(),
                ty::Ref(_, formatter, hir::Mutability::Mut)
                    if matches!(formatter.kind(), ty::Adt(def, _)
                        if Some(def.did()) == formatter_type)
            )
        };
        if !formatter_is(inputs[1]) {
            return None;
        }
        let (ok, error) = crate::types::result_parts(tcx, sig.output())?;
        if !ok.is_unit() {
            return None;
        }
        matches!(
            error.kind(),
            ty::Adt(def, _) if Some(def.did()) == error_type
        )
        .then_some(method)
    }

    fn resolve_fmt_instance(
        &self,
        trait_id: DefId,
        self_ty: Ty<'tcx>,
    ) -> Result<ty::Instance<'tcx>, String> {
        let method = self
            .fmt_protocol_method(trait_id)
            .ok_or("fmt protocol method")?;
        let env = ty::TypingEnv::fully_monomorphized();
        ty::Instance::try_resolve(
            self.tcx(),
            env,
            method,
            self.tcx().mk_args(&[self_ty.into()]),
        )
        .ok()
        .flatten()
        .ok_or_else(|| "fmt dispatch resolve".into())
    }

    fn mir_call_def(&self, body: &mir::Body<'tcx>, func: &mir::Operand<'tcx>) -> Option<DefId> {
        let func_ty = func.ty(&body.local_decls, self.tcx());
        match func_ty.kind() {
            ty::FnDef(id, _) => Some(*id),
            _ => None,
        }
    }

    pub(super) fn tail_returns(&self, body: &mir::Body<'tcx>, start: mir::BasicBlock) -> bool {
        let mut block = start;
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(block) {
                return false;
            }
            let data = &body.basic_blocks[block];
            if !data.statements.iter().all(|statement| {
                matches!(
                    statement.kind,
                    mir::StatementKind::StorageLive(_)
                        | mir::StatementKind::StorageDead(_)
                        | mir::StatementKind::Nop
                        | mir::StatementKind::FakeRead(_)
                )
            }) {
                return false;
            }
            match &data.terminator().kind {
                mir::TerminatorKind::Return => return true,
                mir::TerminatorKind::Goto { target } => block = *target,
                // Generic MIR retains drops even when the concrete argument
                // is Copy. Only use the substitution for the current body.
                mir::TerminatorKind::Drop { place, target, .. }
                    if std::ptr::eq(body, self.body)
                        && place.projection.is_empty()
                        && self.lower.program.types.is_copy(self.local_ty(place.local)) =>
                {
                    block = *target;
                }
                _ => return false,
            }
        }
    }

    // Prove that the Display implementation selected for a trait object is a
    // direct forwarding call of the object's own fmt-like trait method. The
    // proof is dataflow-based rather than a name or basic-block shape match:
    // the sole normal call must receive values derived only from the two
    // original parameters, target the trait method, produce the method result,
    // and then return without further writes or effects.
    fn prove_display_delegates(
        &self,
        display_instance: ty::Instance<'tcx>,
        trait_method: DefId,
    ) -> Result<(), String> {
        let tcx = self.tcx();
        if !tcx.is_mir_available(display_instance.def_id()) {
            return Err("fmt object dispatch metadata".into());
        }
        let body = tcx.optimized_mir(display_instance.def_id());
        if body.arg_count != 2 {
            return Err("fmt object dispatch arity".into());
        }
        let mut origins: HashMap<mir::Local, usize> = HashMap::new();
        origins.insert(mir::Local::from_usize(1), 1);
        origins.insert(mir::Local::from_usize(2), 2);

        fn place_origin<'tcx>(
            place: mir::Place<'tcx>,
            origins: &HashMap<mir::Local, usize>,
        ) -> Option<usize> {
            if !place
                .projection
                .iter()
                .all(|elem| matches!(elem, mir::PlaceElem::Deref))
            {
                return None;
            }
            origins.get(&place.local).copied()
        }
        fn operand_origin<'tcx>(
            operand: &mir::Operand<'tcx>,
            origins: &HashMap<mir::Local, usize>,
        ) -> Option<usize> {
            match operand {
                mir::Operand::Copy(place) | mir::Operand::Move(place) => {
                    place_origin(*place, origins)
                }
                mir::Operand::Constant(_) | mir::Operand::RuntimeChecks(_) => None,
            }
        }
        fn rvalue_origin<'tcx>(
            rvalue: &mir::Rvalue<'tcx>,
            origins: &HashMap<mir::Local, usize>,
        ) -> Option<usize> {
            match rvalue {
                mir::Rvalue::Use(operand, _) => operand_origin(operand, origins),
                mir::Rvalue::Ref(_, _, place) => place_origin(*place, origins),
                _ => None,
            }
        }

        let mut block = mir::BasicBlock::ZERO;
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(block) {
                return Err("fmt object dispatch cycle".into());
            }
            let data = &body.basic_blocks[block];
            for statement in &data.statements {
                if let mir::StatementKind::Assign(assign) = &statement.kind {
                    let (destination, rvalue) = &**assign;
                    if !destination.projection.is_empty() {
                        return Err("fmt object dispatch write".into());
                    }
                    let origin =
                        rvalue_origin(rvalue, &origins).ok_or("fmt object dispatch assignment")?;
                    origins.insert(destination.local, origin);
                } else if !matches!(
                    statement.kind,
                    mir::StatementKind::StorageLive(_)
                        | mir::StatementKind::StorageDead(_)
                        | mir::StatementKind::Nop
                        | mir::StatementKind::FakeRead(_)
                ) {
                    return Err("fmt object dispatch statement".into());
                }
            }
            match &data.terminator().kind {
                mir::TerminatorKind::Goto { target } => block = *target,
                mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } => {
                    if self.mir_call_def(body, func) != Some(trait_method) {
                        return Err("fmt object dispatch target".into());
                    }
                    if args.len() != 2
                        || operand_origin(&args[0].node, &origins) != Some(1)
                        || operand_origin(&args[1].node, &origins) != Some(2)
                    {
                        return Err("fmt object dispatch arguments".into());
                    }
                    if destination.local != mir::Local::ZERO
                        || !destination.projection.is_empty()
                        || !self.tail_returns(body, *next)
                    {
                        return Err("fmt object dispatch tail".into());
                    }
                    return Ok(());
                }
                mir::TerminatorKind::Call { .. } => {
                    return Err("fmt object diverging dispatch".into());
                }
                mir::TerminatorKind::Return => {
                    return Err("fmt object dispatch missing".into());
                }
                _ => return Err("fmt object dispatch control flow".into()),
            }
        }
    }

    pub(super) fn is_formatter_write_str(&self, id: DefId) -> bool {
        let tcx = self.tcx();
        if tcx.item_name(id).as_str() != "write_str" {
            return false;
        }
        let Some(formatter_type) = tcx.get_diagnostic_item(sym::Formatter) else {
            return false;
        };
        let Some(error_type) = self.fmt_error_def() else {
            return false;
        };
        let Some(imp) = tcx.impl_of_assoc(id) else {
            return false;
        };
        if tcx.impl_opt_trait_ref(imp).is_some()
            || !matches!(
                tcx.type_of(imp).instantiate_identity().skip_normalization().kind(),
                ty::Adt(def, _) if def.did() == formatter_type
            )
        {
            return false;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(id).instantiate_identity().skip_normalization(),
        );
        let inputs = sig.inputs();
        if inputs.len() != 2 || !inputs[1].peel_refs().is_str() {
            return false;
        }
        let Some((ok, error)) = crate::types::result_parts(tcx, sig.output()) else {
            return false;
        };
        ok.is_unit()
            && matches!(
                error.kind(),
                ty::Adt(def, _) if def.did() == error_type
            )
    }

    // `write_fmt` is the formatting protocol entry used by `write!`. In the
    // in-memory formatter its `Arguments` have already been reduced to exact
    // UTF-8 text by the MIR formatter, and the writer cannot fail.
    pub(super) fn is_formatter_write_fmt(
        &self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> bool {
        let tcx = self.tcx();
        let Some(write_trait) = tcx.get_diagnostic_item(rustc_span::Symbol::intern("FmtWrite"))
        else {
            return false;
        };
        let Some(formatter_type) = tcx.get_diagnostic_item(sym::Formatter) else {
            return false;
        };
        let Some(error_type) = self.fmt_error_def() else {
            return false;
        };
        let protocol = tcx.trait_of_assoc(id) == Some(write_trait)
            || tcx.impl_of_assoc(id).is_some_and(|imp| {
                let implements_write = tcx.impl_opt_trait_ref(imp).is_some_and(|tr| {
                    tr.instantiate_identity().skip_normalization().def_id == write_trait
                });
                let inherent_formatter = tcx.impl_opt_trait_ref(imp).is_none()
                    && matches!(
                        tcx.type_of(imp).instantiate_identity().skip_normalization().kind(),
                        ty::Adt(def, _) if def.did() == formatter_type
                    );
                implements_write || inherent_formatter
            });
        if !protocol || tcx.item_name(id).as_str() != "write_fmt" {
            return false;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(id).instantiate(tcx, args).skip_normalization(),
        );
        let inputs = sig.inputs();
        let formatter_receiver = matches!(
            inputs.first().map(|input| input.kind()),
            Some(ty::Ref(_, receiver, hir::Mutability::Mut))
                if matches!(receiver.kind(), ty::Adt(def, _)
                    if def.did() == formatter_type)
        );
        if inputs.len() != 2
            || !formatter_receiver
            || !matches!(inputs[1].kind(), ty::Adt(def, _)
                if tcx.is_lang_item(def.did(), LangItem::FormatArguments))
        {
            return false;
        }
        let Some((ok, error)) = crate::types::result_parts(tcx, sig.output()) else {
            return false;
        };
        ok.is_unit()
            && matches!(
                error.kind(),
                ty::Adt(def, _) if def.did() == error_type
            )
    }

    // Evaluate a concrete fmt-like implementation only when its normal control
    // flow is a single infallible `write_str` tail write. Any branch, panic
    // edge, formatter use, or other call is rejected by fmt_tail mode. The
    // resulting text is the exact byte content that would have been appended
    // to the string formatter.
    pub(super) fn eval_single_write_fmt(
        &mut self,
        instance: ty::Instance<'tcx>,
        receiver: &MirValue<'tcx>,
    ) -> Result<String, String> {
        let tcx = self.tcx();
        if !tcx.is_mir_available(instance.def_id()) {
            return Err("fmt concrete dispatch metadata".into());
        }
        let body = tcx.optimized_mir(instance.def_id());
        if body.arg_count != 2 {
            return Err("fmt concrete dispatch arity".into());
        }
        let mut inline = MirInline {
            lower: self.lower,
            body,
            args: instance.args,
            depth: self.depth + 1,
            aliases: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
            machine: false,
            has_bounds_check: false,
            fmt_tail: true,
        };
        let receiver_ty = inline.local_ty(mir::Local::from_usize(1));
        let formatter_ty = inline.local_ty(mir::Local::from_usize(2));
        let mut env = HashMap::new();
        env.insert(
            mir::Local::from_usize(1),
            MirValue {
                text: receiver.text.clone(),
                ty: receiver_ty,
                shape: MirShape::Plain,
            },
        );
        env.insert(
            mir::Local::from_usize(2),
            MirValue {
                text: "()".into(),
                ty: formatter_ty,
                shape: MirShape::Plain,
            },
        );
        let mut gas = 80;
        let mut path = HashSet::new();
        let result = inline.eval_block(mir::BasicBlock::ZERO, env, &mut gas, &mut path)?;
        if !matches!(result.shape, MirShape::FormattedText) || !result.ty.peel_refs().is_str() {
            return Err("fmt write value type".into());
        }
        Ok(result.text)
    }

    fn mir_dyn_display_text(
        &mut self,
        value: &MirValue<'tcx>,
        object: Ty<'tcx>,
        implementor: Ty<'tcx>,
    ) -> Result<String, String> {
        let ty::Dynamic(preds, ..) = object.kind() else {
            return Err("fmt object type".into());
        };
        let principal = preds.principal().ok_or("fmt object principal")?;
        let trait_id = principal.def_id();
        let display = self
            .tcx()
            .get_diagnostic_item(sym::Display)
            .ok_or("fmt display trait")?;
        let object_display = self.resolve_fmt_instance(display, object)?;
        let trait_method = self
            .fmt_protocol_method(trait_id)
            .ok_or("fmt object trait method")?;
        self.prove_display_delegates(object_display, trait_method)?;
        let concrete = self.resolve_fmt_instance(trait_id, implementor)?;
        self.eval_single_write_fmt(concrete, value)
    }

    // Push the exact plain-Display representation of a scalar or text value.
    // Custom Display implementations can observe formatter state or interior
    // mutability, so only these demonstrably pure standard implementations
    // are rendered eagerly.
    fn mir_fmt_push(
        &mut self,
        buf: &str,
        value: &MirValue<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if let MirShape::DynConcrete {
            object,
            implementor,
        } = &value.shape
        {
            let display_object = matches!(
                object.kind(),
                ty::Dynamic(preds, ..)
                    if preds.principal().is_some_and(|principal| {
                        self.tcx().is_diagnostic_item(sym::Display, principal.def_id())
                    })
            );
            if !display_object {
                let text = self.mir_dyn_display_text(value, *object, *implementor)?;
                lines.push(format!("{buf}.push({text})"));
                return Ok(());
            }
        }
        let ty = value.ty.peel_refs();
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _)
                if self.tcx().is_lang_item(def.did(), LangItem::String))
        {
            lines.push(format!("{buf}.push({})", value.text));
            return Ok(());
        }
        if ty.is_bool() {
            lines.push(format!(
                "if {} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }}",
                value.text
            ));
            return Ok(());
        }
        match ty.kind() {
            ty::Uint(kind) if !matches!(kind, ty::UintTy::U128) => {
                let conv = if matches!(kind, ty::UintTy::U64 | ty::UintTy::Usize) {
                    value.text.clone()
                } else {
                    format!("({}).to_u64()", value.text)
                };
                lines.push(format!("std.text.push_u64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Int(kind) if !matches!(kind, ty::IntTy::I128) => {
                let conv = if matches!(kind, ty::IntTy::I64 | ty::IntTy::Isize) {
                    value.text.clone()
                } else {
                    format!("({}).to_i64()", value.text)
                };
                lines.push(format!("std.text.push_i64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Char => {
                lines.push(format!(
                    "std.text.push_char(mut {buf}, std.text.Char({}))",
                    value.text
                ));
                Ok(())
            }
            _ => Err(format!("mir fmt argument type {ty}")),
        }
    }

    // Evaluate the compressed rt template used by format_args!. This is only
    // exact for holes without a format spec whose concrete Display impls are
    // the pure standard implementations accepted above.
    pub(super) fn mir_format_arguments(
        &mut self,
        template: &MirValue<'tcx>,
        args: &MirValue<'tcx>,
        suffix: usize,
    ) -> Result<MirValue<'tcx>, String> {
        let MirShape::FormatTemplate(bytes) = &template.shape else {
            return Err("mir fmt template".into());
        };
        let MirShape::Tuple(constructors) = &args.shape else {
            return Err("mir fmt constructor array".into());
        };
        let tokens = Lower::fmt_template(bytes).ok_or("mir fmt template encoding")?;
        let buf = self.lower.unique_local(format!("baMirFmt{suffix}"));
        let mut lines = vec![format!("let {buf} = \"\".clone()")];
        for token in tokens {
            match token {
                FmtToken::Lit(piece) => {
                    if !piece.is_empty() {
                        lines.push(format!("{buf}.push(\"{}\")", Lower::fmt_escape(&piece)));
                    }
                }
                FmtToken::Hole { position, spec } => {
                    if spec.is_some() {
                        return Err("mir fmt spec".into());
                    }
                    let Some(argument) = constructors.get(position as usize) else {
                        return Err("mir fmt hole position".into());
                    };
                    let MirShape::FormatArgument(value) = &argument.shape else {
                        return Err("mir fmt non-display argument".into());
                    };
                    self.mir_fmt_push(&buf, value, &mut lines)?;
                }
            }
        }
        lines.push(buf);
        Ok(MirValue {
            text: block(&lines),
            ty: self.tcx().types.str_,
            shape: MirShape::FormattedText,
        })
    }
}
