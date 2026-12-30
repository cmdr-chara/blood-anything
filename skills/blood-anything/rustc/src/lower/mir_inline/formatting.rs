use super::*;

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {

    pub(super) fn is_fmt_result_ty(&self, ty: Ty<'tcx>) -> bool {
        let Some((ok, error)) = crate::types::result_parts(self.tcx(), ty) else {
            return false;
        };
        ok.is_unit()
            && matches!(error.kind(), ty::Adt(def, _)
                if matches!(self.tcx().def_path_str(def.did()).as_str(),
                    "core::fmt::Error" | "std::fmt::Error"))
    }

    pub(super) fn empty_piecewise_write(&mut self) -> String {
        let pieces = self.lower.unique_local("baFmtEmptyPieces".into());
        format!("{{ let {pieces}: Vec<str> = []; ((\"\").clone(), {pieces}) }}")
    }


    // Structural form of an infallible formatting-protocol method, whether it
    // is the trait declaration or the concrete implementation selected by
    // dispatch. Region parameters are erased here; only the value ABI matters.
    pub(super) fn fmt_protocol_shape(&self, method: DefId) -> bool {
        let tcx = self.tcx();
        if tcx.def_kind(method) != hir::def::DefKind::AssocFn {
            return false;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method)
                .instantiate_identity()
                .skip_normalization(),
        );
        let inputs = sig.inputs();
        if inputs.len() != 2
            || !matches!(inputs[0].kind(), ty::Ref(_, _, hir::Mutability::Not))
            || !matches!(inputs[1].kind(), ty::Ref(_, formatter, hir::Mutability::Mut)
                if matches!(formatter.kind(), ty::Adt(def, _)
                    if matches!(tcx.def_path_str(def.did()).as_str(),
                        "core::fmt::Formatter" | "std::fmt::Formatter")))
        {
            return false;
        }
        let Some((ok, error)) = crate::types::result_parts(tcx, sig.output()) else {
            return false;
        };
        ok.is_unit()
            && matches!(error.kind(), ty::Adt(def, _)
                if matches!(tcx.def_path_str(def.did()).as_str(),
                    "core::fmt::Error" | "std::fmt::Error"))
    }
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

    pub(super) fn fmt_signature(&self, method: DefId) -> Option<DefId> {
        let tcx = self.tcx();
        let owner = tcx.trait_of_assoc(method)?;
        let owner_data = tcx.generics_of(owner);
        if owner_data
            .own_params
            .iter()
            .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            .count()
            != 1
            || owner_data
                .own_params
                .iter()
                .any(|param| matches!(param.kind, ty::GenericParamDefKind::Const { .. }))
            || tcx.generics_of(method).own_params.iter().any(|param| {
                matches!(
                    param.kind,
                    ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                )
            })
        {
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
        let formatter_is = |input: Ty<'tcx>| {
            matches!(
                input.kind(),
                ty::Ref(_, formatter, hir::Mutability::Mut)
                    if matches!(formatter.kind(), ty::Adt(def, _)
                        if matches!(
                            tcx.def_path_str(def.did()).as_str(),
                            "core::fmt::Formatter" | "std::fmt::Formatter"
                        ))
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
            ty::Adt(def, _)
                if matches!(
                    tcx.def_path_str(def.did()).as_str(),
                    "core::fmt::Error" | "std::fmt::Error"
                )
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
        let env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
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

    pub(super) fn is_formatter_write_str(&self, id: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.tcx();
        if !matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
            || tcx.item_name(id).as_str() != "write_str"
            || !matches!(actual.kind(), ty::Ref(_, formatter, hir::Mutability::Mut)
                if matches!(formatter.kind(), ty::Adt(def, _)
                    if matches!(tcx.def_path_str(def.did()).as_str(), "core::fmt::Formatter" | "std::fmt::Formatter")))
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
                ty::Adt(def, _)
                    if matches!(
                        tcx.def_path_str(def.did()).as_str(),
                        "core::fmt::Error" | "std::fmt::Error"
                    )
            )
    }

    pub(super) fn is_formatter_write_fmt(&self, id: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.tcx();
        if !matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
            || tcx.item_name(id).as_str() != "write_fmt"
            || !matches!(actual.kind(), ty::Ref(_, formatter, hir::Mutability::Mut)
                if matches!(formatter.kind(), ty::Adt(def, _)
                    if matches!(tcx.def_path_str(def.did()).as_str(), "core::fmt::Formatter" | "std::fmt::Formatter")))
        {
            return false;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(id).instantiate_identity().skip_normalization(),
        );
        let inputs = sig.inputs();
        if inputs.len() != 2 || !self.lower.program.types.format_arguments(inputs[1].peel_refs()) {
            return false;
        }
        let Some((ok, error)) = crate::types::result_parts(tcx, sig.output()) else {
            return false;
        };
        ok.is_unit()
            && matches!(
                error.kind(),
                ty::Adt(def, _)
                    if matches!(
                        tcx.def_path_str(def.did()).as_str(),
                        "core::fmt::Error" | "std::fmt::Error"
                    )
            )
    }

    // Evaluate a concrete fmt-like implementation only when its normal control
    // flow leads to a single infallible `write_str` tail write. A known
    // discriminant can select a branch or a delegated Display impl. The
    // resulting text is the exact byte content that would have been appended
    // to the string formatter.
    pub(super) fn eval_single_write_fmt(
        &mut self,
        instance: ty::Instance<'tcx>,
        receiver: &MirValue<'tcx>,
    ) -> Result<String, String> {
        self.eval_write_fmt(instance.def_id(), instance.args, receiver)
    }

    pub(super) fn eval_write_fmt(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        receiver: &MirValue<'tcx>,
    ) -> Result<String, String> {
        self.eval_write_fmt_mode(id, args, receiver, false)
    }

    pub(super) fn eval_write_fmt_pieces(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        receiver: &MirValue<'tcx>,
    ) -> Result<String, String> {
        self.eval_write_fmt_mode(id, args, receiver, true)
    }

    fn eval_write_fmt_mode(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        receiver: &MirValue<'tcx>,
        piecewise: bool,
    ) -> Result<String, String> {
        let tcx = self.tcx();
        if id.is_local() && !piecewise {
            let key = Key::original(id);
            if let Some(function) = self.lower.program.functions.get(&key)
                && function.display_fmt
                && function.todo.is_none()
                && function.generics.is_empty()
                && function.params.len() == 2
                && function.output == "str"
            {
                self.lower.calls.push(crate::program::Call {
                    target: key,
                    handles_error: false,
                    origins: vec![None],
                });
                return Ok(format!("{}({})", function.name, receiver.text));
            }
        }
        if self.depth >= 7 || !tcx.is_mir_available(id) {
            return Err("fmt concrete dispatch metadata".into());
        }
        let body = tcx.optimized_mir(id);
        if body.arg_count != 2 {
            return Err("fmt concrete dispatch arity".into());
        }
        let mut inline = MirInline {
            lower: self.lower,
            body,
            args,
            depth: self.depth + 1,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
            machine: false,
            effect_machine: self.effect_machine,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: true,
            fmt_piecewise: piecewise,
            mutable_view_declarations: Vec::new(),
        };
        let receiver_ty = inline.local_ty(mir::Local::from_usize(1));
        let formatter_ty = inline.local_ty(mir::Local::from_usize(2));
        inline.enum_constraints = self
            .enum_constraints
            .iter()
            .filter(|(text, base_ty, _)| {
                *text == receiver.text && base_ty.peel_refs() == receiver_ty.peel_refs()
            })
            .cloned()
            .collect();
        let mut env = HashMap::new();
        env.insert(
            mir::Local::from_usize(1),
            MirValue {
                text: receiver.text.clone(),
                ty: receiver_ty,
                shape: match &receiver.shape {
                    shape @ MirShape::Adt { .. } => shape.clone(),
                    _ => MirShape::Plain,
                },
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
        if piecewise {
            if !matches!(result.shape, MirShape::FormattedTextPieces) {
                return Err("fmt piecewise write value".into());
            }
        } else if !matches!(result.shape, MirShape::FormattedText) || !result.ty.peel_refs().is_str() {
            return Err("fmt write value type".into());
        }
        Ok(result.text)
    }

    pub(super) fn adt_display_text(&mut self, value: &MirValue<'tcx>) -> Code {
        let ty = value.ty.peel_refs();
        if !ty.is_adt() || ty.has_non_region_param() || ty.has_escaping_bound_vars() {
            return Err("fmt unproven receiver".into());
        }
        if ty.ty_adt_def().is_some_and(|def| crate::types::is_io_error(self.tcx(), def.did())) {
            return Ok(format!("(({}).message).clone()", value.text));
        }
        let display = self.tcx().get_diagnostic_item(sym::Display).ok_or("Display")?;
        let instance = self.resolve_fmt_instance(display, ty)?;
        self.eval_single_write_fmt(instance, value)
    }

    pub(super) fn piecewise_single_write(&mut self, text: &str) -> String {
        let piece = self.lower.unique_local("baFmtWritePiece".into());
        format!(
            "{{ let {piece}: str = ({text}).clone(); (({piece}).clone(), [{piece}]) }}"
        )
    }

    pub(super) fn piecewise_arguments_write(&mut self, arguments: &str, pieces: &str) -> String {
        format!("((({arguments}).text).clone(), {pieces})")
    }

    pub(super) fn adt_display_pieces(&mut self, value: &MirValue<'tcx>) -> Code {
        let ty = value.ty.peel_refs();
        if !ty.is_adt() || ty.has_non_region_param() || ty.has_escaping_bound_vars() {
            return Err("fmt pieces unproven receiver".into());
        }
        let display = self.tcx().get_diagnostic_item(sym::Display).ok_or("Display")?;
        let instance = self.resolve_fmt_instance(display, ty)?;
        self.eval_write_fmt_pieces(instance.def_id(), instance.args, value)
    }

    pub(super) fn display_protocol(&self, object: Ty<'tcx>) -> Result<DefId, String> {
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
        Ok(trait_id)
    }

    pub(super) fn mir_dyn_display_text(
        &mut self,
        value: &MirValue<'tcx>,
        object: Ty<'tcx>,
        implementor: Ty<'tcx>,
    ) -> Result<String, String> {
        let trait_id = self.display_protocol(object)?;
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
        if matches!(value.shape, MirShape::FormatCallback) {
            self.display_protocol(ty)?;
            lines.push(format!("{buf}.push({}())", value.text));
            return Ok(());
        }
        if matches!(value.shape, MirShape::Adt { .. }) {
            let text = self.adt_display_text(value)?;
            lines.push(format!("{buf}.push({text})"));
            return Ok(());
        }
        if self.lower.program.types.format_arguments(ty) {
            lines.push(format!("{buf}.push((({}).text).clone())", value.text));
            return Ok(());
        }
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _)
                if self.tcx().is_lang_item(def.did(), LangItem::String))
        {
            lines.push(format!("{buf}.push({})", value.text));
            return Ok(());
        }
        // Cow<str> displays the text held by either variant.
        if crate::types::cow_str(self.tcx(), ty) {
            lines.push(format!("{buf}.push(baCowStrRead({}))", value.text));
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
            // A nested dependency value prints through its own Display body.
            ty::Adt(def, _) if !matches!(
                self.tcx().crate_name(def.did().krate).as_str(), "core" | "alloc" | "std"
            ) => {
                let text = self.adt_display_text(value)?;
                lines.push(format!("{buf}.push({text})"));
                Ok(())
            }
            _ => Err(format!("mir fmt argument type {ty}")),
        }
    }

    fn mir_fmt_piece_line(buf: &str, pieces: &str, value: &str, lines: &mut Vec<String>) {
        lines.push(format!("{buf}.push({value})"));
        lines.push(format!("{pieces}.push(({value}).clone())"));
    }

    // Piecewise variant of mir_fmt_push. The text rendering is duplicated in
    // a parallel vector whose elements are exactly the write_str calls made
    // by the supported Display implementation. Nested custom implementations
    // are interpreted recursively; anything whose write boundaries are not
    // proven remains an error rather than being concatenated.
    fn mir_fmt_push_piecewise(
        &mut self,
        buf: &str,
        pieces: &str,
        value: &MirValue<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let ty = value.ty.peel_refs();
        if self.lower.program.types.format_arguments(ty) {
            let MirShape::FormatArgumentsTextPieces(nested_pieces) = &value.shape else {
                return Err("fmt nested arguments pieces".into());
            };
            lines.push(format!("{buf}.push((({}).text).clone())", value.text));
            let nested = self.lower.unique_local("baFmtNestedPieces".into());
            let item = self.lower.unique_local("baFmtNestedPiece".into());
            lines.push(format!("let {nested}: Vec<str> = {nested_pieces}"));
            lines.push(format!("for {item} in move {nested} {{ {pieces}.push({item}) }}"));
            return Ok(());
        }
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _)
                if self.tcx().is_lang_item(def.did(), LangItem::String))
        {
            Self::mir_fmt_piece_line(buf, pieces, &value.text, lines);
            return Ok(());
        }
        if crate::types::cow_str(self.tcx(), ty) {
            Self::mir_fmt_piece_line(buf, pieces, &format!("baCowStrRead({})", value.text), lines);
            return Ok(());
        }
        if ty.is_bool() {
            lines.push(format!(
                "if {} {{ {buf}.push(\"true\")\n{pieces}.push((\"true\").clone()) }} else {{ {buf}.push(\"false\")\n{pieces}.push((\"false\").clone()) }}",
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
                let piece = self.lower.unique_local("baFmtScalarPiece".into());
                lines.push(format!("let {piece} = \"\".clone()"));
                lines.push(format!("std.text.push_u64(mut {piece}, {conv})"));
                Self::mir_fmt_piece_line(buf, pieces, &piece, lines);
                Ok(())
            }
            ty::Int(kind) if !matches!(kind, ty::IntTy::I128) => {
                let conv = if matches!(kind, ty::IntTy::I64 | ty::IntTy::Isize) {
                    value.text.clone()
                } else {
                    format!("({}).to_i64()", value.text)
                };
                let piece = self.lower.unique_local("baFmtScalarPiece".into());
                lines.push(format!("let {piece} = \"\".clone()"));
                lines.push(format!(
                    "if {conv} < 0i64 {{ {buf}.push(\"-\")\n{pieces}.push((\"-\").clone())\nstd.text.push_u64(mut {piece}, ({conv}).unsigned_abs()) }} else {{ std.text.push_i64(mut {piece}, {conv}) }}"
                ));
                Self::mir_fmt_piece_line(buf, pieces, &piece, lines);
                Ok(())
            }
            ty::Char => {
                let piece = self.lower.unique_local("baFmtScalarPiece".into());
                lines.push(format!("let {piece} = \"\".clone()"));
                lines.push(format!(
                    "std.text.push_char(mut {piece}, std.text.Char({}))",
                    value.text
                ));
                Self::mir_fmt_piece_line(buf, pieces, &piece, lines);
                Ok(())
            }
            ty::Adt(def, _) if !matches!(
                self.tcx().crate_name(def.did().krate).as_str(), "core" | "alloc" | "std"
            ) => {
                let evaluated = self.adt_display_pieces(value)?;
                let nested = self.lower.unique_local("baFmtCustomPieces".into());
                let item = self.lower.unique_local("baFmtCustomPiece".into());
                lines.push(format!("let {nested} = {evaluated}"));
                lines.push(format!("{buf}.push({nested}.0)"));
                lines.push(format!("for {item} in move {nested}.1 {{ {pieces}.push({item}) }}"));
                Ok(())
            }
            _ => Err(format!("mir fmt piece argument type {ty}")),
        }
    }

    fn mir_fmt_debug_push(
        &mut self,
        buf: &str,
        value: &MirValue<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // A proven Display delegation says nothing about the object's Debug impl.
        if Self::shape_has_erased_dyn(&value.shape) {
            return Err("mir fmt dynamic debug".into());
        }
        let ty = value.ty.peel_refs();
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _)
                if self.tcx().is_lang_item(def.did(), LangItem::String))
        {
            self.lower.helper("baFmtDebugText");
            lines.push(format!(
                "{buf}.push(baFmtDebugText({}, true))",
                value.text
            ));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Char) {
            self.lower.helper("baFmtDebugText");
            lines.push(format!(
                "{buf}.push(baFmtDebugText(std.text.from_scalar({}), false))",
                value.text
            ));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Float(_)) {
            return Err("mir fmt debug float".into());
        }
        // Debug and Display of an aggregate are unrelated implementations.
        if ty.is_adt() {
            return Err(format!("mir fmt debug type {ty}"));
        }
        self.mir_fmt_push(buf, value, lines)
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
        let literal = tokens.iter().all(|token| matches!(token, FmtToken::Lit(_))).then(|| {
            tokens
                .iter()
                .map(|token| match token {
                    FmtToken::Lit(piece) => piece.as_str(),
                    FmtToken::Hole { .. } => unreachable!(),
                })
                .collect::<String>()
        });
        let buf = self.lower.unique_local(format!("baMirFmt{suffix}"));
        let piece_buf = self.lower.unique_local(format!("baMirFmtPieceText{suffix}"));
        let piece_vec = self.lower.unique_local(format!("baMirFmtPieces{suffix}"));
        let mut lines = vec![format!("let {buf} = \"\".clone()")];
        let mut piece_lines = vec![
            format!("let {piece_buf} = \"\".clone()"),
            format!("let {piece_vec}: Vec<str> = []"),
        ];
        let literal_only = tokens.iter().all(|token| matches!(token, FmtToken::Lit(_)));
        for token in &tokens {
            match token {
                FmtToken::Lit(piece) => {
                    if !piece.is_empty() {
                        lines.push(format!("{buf}.push(\"{}\")", Lower::fmt_escape(piece)));
                        if self.fmt_piecewise && !literal_only {
                            Self::mir_fmt_piece_line(
                                &piece_buf,
                                &piece_vec,
                                &format!("\"{}\"", Lower::fmt_escape(piece)),
                                &mut piece_lines,
                            );
                        }
                    }
                }
                FmtToken::Hole { position, spec } => {
                    if spec.is_some() {
                        return Err("mir fmt spec".into());
                    }
                    let Some(argument) = constructors.get(*position as usize) else {
                        return Err("mir fmt hole position".into());
                    };
                    match &argument.shape {
                        MirShape::FormatArgument(value) => {
                            self.mir_fmt_push(&buf, value, &mut lines)?;
                            if self.fmt_piecewise {
                                self.mir_fmt_push_piecewise(
                                    &piece_buf,
                                    &piece_vec,
                                    value,
                                    &mut piece_lines,
                                )?;
                            }
                        }
                        MirShape::FormatArgumentDebug(value) => {
                            self.mir_fmt_debug_push(&buf, value, &mut lines)?;
                            if self.fmt_piecewise {
                                return Err("mir fmt debug pieces".into());
                            }
                        }
                        _ => return Err("mir fmt non-display argument".into()),
                    }
                }
            }
        }
        self.lower.program.types.fmt_arguments_used.set(true);
        lines.push(buf);
        let rendered = block(&lines);
        if self.fmt_piecewise && literal_only {
            let text = tokens
                .iter()
                .map(|token| match token {
                    FmtToken::Lit(piece) => piece.as_str(),
                    FmtToken::Hole { .. } => unreachable!(),
                })
                .collect::<String>();
            Self::mir_fmt_piece_line(
                &piece_buf,
                &piece_vec,
                &format!("\"{}\"", Lower::fmt_escape(&text)),
                &mut piece_lines,
            );
        }
        piece_lines.push(piece_vec);
        let pieces_rendered = block(&piece_lines);
        let literal = literal
            .map(|text| format!("Option<str>.Some(\"{}\")", Lower::fmt_escape(&text)))
            .unwrap_or_else(|| "Option<str>.None".into());
        Ok(MirValue {
            text: format!("BaFmtArguments {{ text: {rendered}, literal: {literal} }}"),
            ty: self.local_ty(mir::Local::from_usize(suffix)),
            shape: if self.fmt_piecewise {
                MirShape::FormatArgumentsTextPieces(pieces_rendered)
            } else {
                MirShape::FormatArgumentsText
            },
        })
    }
}
