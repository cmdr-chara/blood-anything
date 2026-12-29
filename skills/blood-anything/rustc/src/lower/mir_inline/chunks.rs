// Lower borrowed chunk iterators at the for-loop boundary. The cursor itself
// never becomes a Blood value. Its only state is the next complete chunk.
use super::*;
use mir::{Operand, PlaceElem, Rvalue, StatementKind, TerminatorKind};

enum Step<'tcx> {
    Assign(mir::Local, &'tcx Rvalue<'tcx>),
    Call(
        mir::Local,
        DefId,
        ty::GenericArgsRef<'tcx>,
        Vec<&'tcx Operand<'tcx>>,
    ),
}

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    fn chunk_body(
        lower: &'a mut Lower<'b, 'tcx>,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        depth: usize,
    ) -> Result<Self, String> {
        let tcx = lower.tcx;
        if depth > 4
            || id.is_local()
            || !tcx.is_mir_available(id)
            || (tcx.def_kind(id) != hir::def::DefKind::Closure
                && tcx.fn_sig(id).skip_binder().safety().is_unsafe())
        {
            return Err("unproven chunk body".into());
        }
        Ok(Self {
            lower,
            body: tcx.optimized_mir(id),
            args,
            depth,
            aliases: Default::default(),
            alias_shapes: Default::default(),
            closures: Default::default(),
            closure_refs: Default::default(),
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
        })
    }

    // Follow control flow, including forwarders and let bindings. Reject
    // stores, branches, cleanup on the normal path, and any overwritten local.
    fn steps(&self) -> Result<Vec<Step<'tcx>>, String> {
        let mut seen = HashSet::new();
        let mut bb = mir::START_BLOCK;
        let mut out = Vec::new();
        let dest = |place: mir::Place<'tcx>| {
            place
                .as_local()
                .filter(|&l| self.assignments(l) == 1)
                .ok_or("chunk place write")
        };
        while seen.insert(bb) {
            let block = &self.body.basic_blocks[bb];
            for statement in &block.statements {
                match &statement.kind {
                    StatementKind::StorageLive(_)
                    | StatementKind::StorageDead(_)
                    | StatementKind::Nop => {}
                    StatementKind::Assign(pair) => out.push(Step::Assign(dest(pair.0)?, &pair.1)),
                    _ => return Err("chunk statement".into()),
                }
            }
            bb = match &block.terminator().kind {
                TerminatorKind::Return => return Ok(out),
                TerminatorKind::Goto { target } => *target,
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } => {
                    let ty::FnDef(id, site) = *self.place_ty_of(func).kind() else {
                        return Err("indirect chunk call".into());
                    };
                    out.push(Step::Call(
                        dest(*destination)?,
                        id,
                        site.skip_binder(),
                        args.iter().map(|arg| &arg.node).collect(),
                    ));
                    *next
                }
                _ => return Err("chunk control flow".into()),
            };
        }
        Err("chunk cycle".into())
    }

    // Evaluate the source and width in MIR order. Keep views rooted at the
    // original argument and materialize scalar calls once, even on empty input.
    fn chunk_source(
        &mut self,
        input: MirValue<'tcx>,
        setup: &mut Vec<String>,
        cursor: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        if self.body.arg_count != 1 {
            return Err("chunk input count".into());
        }
        let tcx = self.tcx();
        let mut env = HashMap::from([(mir::Local::from_usize(1), input)]);
        let mut cursors = HashSet::new();
        for step in self.steps()? {
            let (local, value) = match step {
                Step::Assign(local, rv) => {
                    let dest = self.local_ty(local);
                    let value = match rv {
                        Rvalue::Use(..)
                        | Rvalue::Ref(_, mir::BorrowKind::Shared, _)
                        | Rvalue::Cast(mir::CastKind::IntToInt, ..) => {
                            self.eval_rvalue(rv, dest, &env)?
                        }
                        Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place) => {
                            let value = self.eval_place(*place, &env)?;
                            if !matches!(value.shape, MirShape::MutablePlace | MirShape::MutSliceAddress { .. }) {
                                return Err("mutable chunk borrow place".into());
                            }
                            MirValue { text: value.text, ty: dest, shape: value.shape }
                        }
                        Rvalue::Aggregate(kind, operands) if operands.len() == 1 => {
                            let mir::AggregateKind::Adt(def, ..) = **kind else {
                                return Err("chunk aggregate".into());
                            };
                            let field =
                                self.eval_operand(&operands[rustc_abi::FieldIdx::ZERO], &env)?;
                            if tcx.is_lang_item(def, LangItem::RangeTo)
                                && field.ty == tcx.types.usize
                            {
                                self.value(field.text, dest)
                            } else if field.ty == cursor
                                && dest == self.local_ty(mir::RETURN_PLACE)
                                && direct_local(&operands[rustc_abi::FieldIdx::ZERO])
                                    .is_some_and(|l| cursors.contains(&l))
                            {
                                field
                            } else {
                                return Err("chunk wrapper field".into());
                            }
                        }
                        _ => return Err("chunk assignment".into()),
                    };
                    (local, value)
                }
                Step::Call(local, id, site, args) => {
                    let dest = self.local_ty(local);
                    let inputs = args
                        .iter()
                        .map(|arg| self.eval_operand(arg, &env))
                        .collect::<Result<Vec<_>, _>>()?;
                    let value = if dest == cursor && self.lower.inherent_slice_method(id, &["chunks_exact"])
                        && let [base, width] = inputs.as_slice()
                        && matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                        && width.ty == tcx.types.usize
                    {
                        cursors.insert(local);
                        let size = self.lower.chunk_local("baChunkWidth");
                        setup.push(format!("let {size}: u64 = {}", width.text));
                        setup.push(format!("assert {size} > 0"));
                        MirValue { text: size, ty: dest, shape: MirShape::Tuple(inputs) }
                    } else if dest == cursor && self.lower.inherent_slice_method(id, &["chunks_exact_mut"])
                        && let [base, width] = inputs.as_slice()
                        && matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                        && matches!(base.shape, MirShape::MutablePlace | MirShape::MutSliceAddress { .. })
                        && width.ty == tcx.types.usize
                    {
                        cursors.insert(local);
                        let size = self.lower.chunk_local("baChunkWidth");
                        setup.push(format!("let {size}: u64 = {}", width.text));
                        setup.push(format!("assert {size} > 0"));
                        MirValue { text: size, ty: dest, shape: MirShape::Tuple(inputs) }
                    } else if let [base, end] = inputs.as_slice()
                        && tcx.trait_of_assoc(id) == tcx.lang_items().index_trait()
                        && base.ty.peel_refs().is_slice()
                        && site.type_at(0).is_slice()
                        && end.ty.ty_adt_def().is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::RangeTo))
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                    {
                        let slice = self.lower.chunk_local("baChunkPrefix");
                        setup.push(format!("assert {} <= ({}).len()", end.text, base.text));
                        setup.push(format!("let {slice} = ({})[0..{}]", base.text, end.text));
                        self.value(slice, dest)
                    } else if let [base] = inputs.as_slice()
                        && tcx.trait_of_assoc(id) == tcx.lang_items().deref_trait()
                        && base.ty.peel_refs().ty_adt_def().is_some_and(|d| tcx.is_diagnostic_item(sym::Vec, d.did()))
                    {
                        self.mir_trait_operation(id, site, &inputs, dest)?.ok_or("chunk deref")?
                    } else if let [base, end] = inputs.as_slice()
                        && {
                            let owner = tcx.trait_of_assoc(id).or_else(|| {
                                let imp = tcx.impl_of_assoc(id)?;
                                matches!(tcx.def_kind(imp), hir::def::DefKind::Impl { of_trait: true })
                                    .then(|| tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().def_id)
                            });
                            owner.is_some_and(|owner| tcx.is_lang_item(owner, LangItem::IndexMut))
                        }
                        && (matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                            || matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                                if inner.ty_adt_def().is_some_and(|d| tcx.is_diagnostic_item(sym::Vec, d.did()))))
                        && end.ty.ty_adt_def().is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::RangeTo))
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                    {
                        let vec_whole = if matches!(base.shape, MirShape::MutablePlace)
                            && let ty::Ref(_, owner, hir::Mutability::Mut) = base.ty.kind()
                            && let ty::Adt(def, vec_args) = owner.kind()
                            && tcx.is_diagnostic_item(sym::Vec, def.did())
                            && self.lower.program.types.global_allocator(vec_args)
                        {
                            let element = self.normalize_ty(vec_args.type_at(0));
                            let align = self.mutable_element_alignment(element)?;
                            Some((element, align, "0u64".to_owned(), format!("{}.len()", base.text)))
                        } else {
                            None
                        };
                        let (element, align, base_start, base_end) = if let Some(whole) = vec_whole {
                            whole
                        } else {
                            self.mutable_slice_base(base)?
                        };
                        if !matches!(dest.kind(), ty::Ref(_, out, hir::Mutability::Mut)
                            if matches!(out.kind(), ty::Slice(out_element) if *out_element == element))
                        {
                            return Err("mutable chunk prefix type".into());
                        }
                        let receiver_len = format!("({base_end} - {base_start})");
                        setup.push(format!("assert {} <= {receiver_len}", end.text));
                        let add = |left: String, right: String| {
                            if left == "0u64" { right } else { format!("({left} + {right})") }
                        };
                        MirValue {
                            text: base.text.clone(),
                            ty: dest,
                            shape: MirShape::MutSliceAddress {
                                element,
                                projection: None,
                                align,
                                start: base_start.clone(),
                                end: add(base_start, end.text.clone()),
                                setup: None,
                            },
                        }
                    } else if let [base] = inputs.as_slice()
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                        && matches!(base.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                        && tcx.trait_of_assoc(id).is_some_and(|owner| tcx.lang_items().deref_mut_trait() == Some(owner))
                    {
                        self.machine_call(id, site, inputs, dest)?
                    } else if let [base] = inputs.as_slice()
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                        && matches!(base.ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                    {
                        let (method, types) = self.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(self.lower, method, types, self.depth + 1)?;
                        nested.chunk_source(base.clone(), setup, cursor)?
                    } else if let [base] = inputs.as_slice()
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                        && matches!(base.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                    {
                        let (method, types) = self.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(self.lower, method, types, self.depth + 1)?;
                        nested.chunk_source(base.clone(), setup, cursor)?
                    } else if (dest == tcx.types.usize || dest.ty_adt_def()
                        .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::Option)
                            && matches!(dest.kind(), ty::Adt(_, a) if a.type_at(0) == tcx.types.usize)))
                        && inputs.iter().all(|v| v.ty.is_integral() || v.ty.ty_adt_def()
                            .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::Option)))
                    {
                        let value = self.machine_call(id, site, inputs, dest)?;
                        let name = self.lower.chunk_local("baChunkLimit");
                        setup.push(format!("let {name}: {} = {}", self.lower.ty(dest)?, value.text));
                        self.value(name, dest)
                    } else {
                        return Err(format!("chunk dependency {}", tcx.def_path_str(id)));
                    };
                    (local, value)
                }
            };
            env.insert(local, value);
        }
        env.remove(&mir::RETURN_PLACE).ok_or("chunk result".into())
    }

    // Follow forwarding locals around a single, safe conversion. The
    // returned reference is erased only for a Copy referent. Concrete
    // instantiations must lower the selected impl with its actual checks.
    fn convert_chunk(&mut self, chunk: &str) -> Code {
        let tcx = self.tcx();
        let arg = mir::Local::from_usize(2);
        let output = self.local_ty(mir::RETURN_PLACE);
        if self.body.arg_count != 2
            || !matches!(self.local_ty(arg).kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_slice())
            || !matches!(output.kind(), ty::Ref(_, t, hir::Mutability::Not)
                if tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.lower.id), *t))
        {
            return Err("chunk map result".into());
        }
        let mut current = arg;
        let mut result = None;
        for step in self.steps()? {
            match step {
                Step::Assign(local, Rvalue::Use(source, _))
                    if direct_local(source) == Some(current) =>
                {
                    current = local;
                }
                Step::Call(local, method, site, args)
                    if result.is_none()
                        && self.local_ty(local) == output
                        && matches!(args.as_slice(), [v] if direct_local(v) == Some(current))
                        && tcx.trait_of_assoc(method).is_some()
                        && !tcx.fn_sig(method).skip_binder().safety().is_unsafe() =>
                {
                    let input = self.value(chunk.into(), self.local_ty(arg));
                    let value = if matches!(output.peel_refs().kind(), ty::Param(_)) {
                        if self.lower.component_ops.is_some() {
                            let read = self.lower.component_arg(
                                method,
                                site.type_at(0),
                                ComponentKind::Read,
                            )?;
                            self.value(format!("{read}({chunk})"), output)
                        } else {
                            self.mir_trait_operation(method, site, &[input], output)?
                                .ok_or("chunk map witness")?
                        }
                    } else {
                        self.machine_call(method, site, vec![input], output)?
                    };
                    result = Some(value.text);
                    current = local;
                }
                _ => return Err("chunk map effects".into()),
            }
        }
        if current != mir::RETURN_PLACE {
            return Err("chunk map return".into());
        }
        result.ok_or("chunk map conversion".into())
    }

    // Validate the mutable form of the single conversion used by a chunk
    // cursor. The conversion itself stays abstract: the witness operations
    // are the exact contract of a mutable projection, while this proof fixes
    // the number and order in which the cursor invokes it.
    fn convert_chunk_mut(&mut self) -> Result<(String, Ty<'tcx>), String> {
        let tcx = self.tcx();
        let arg = mir::Local::from_usize(2);
        let output = self.local_ty(mir::RETURN_PLACE);
        let ty::Ref(_, slice_ty, hir::Mutability::Mut) = *self.local_ty(arg).kind() else {
            return Err("mutable chunk map input".into());
        };
        let ty::Slice(element) = *slice_ty.kind() else {
            return Err("mutable chunk map element".into());
        };
        let ty::Ref(_, target, hir::Mutability::Mut) = *output.kind() else {
            return Err("mutable chunk map result".into());
        };
        if !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.lower.id), target) {
            return Err("mutable chunk map target".into());
        }
        let mut current = arg;
        let mut result = None;
        for step in self.steps()? {
            match step {
                Step::Assign(local, Rvalue::Use(source, _))
                    if direct_local(source) == Some(current) =>
                {
                    current = local;
                }
                Step::Call(local, method, site, args)
                    if result.is_none()
                        && self.local_ty(local) == output
                        && matches!(args.as_slice(), [v] if direct_local(v) == Some(current))
                        && tcx.trait_of_assoc(method).is_some()
                        && !tcx.fn_sig(method).skip_binder().safety().is_unsafe() =>
                {
                    result = Some((method, site, element, target));
                    current = local;
                }
                _ => return Err("mutable chunk map effects".into()),
            }
        }
        if current != mir::RETURN_PLACE {
            return Err("mutable chunk map return".into());
        }
        let (method, site, element, target) = result.ok_or("missing mutable chunk map")?;
        let Some(owner) = tcx.trait_of_assoc(method) else {
            return Err("mutable chunk map owner".into());
        };
        if site.types().collect::<Vec<_>>() != [target]
            || site.iter().any(|arg| arg.as_const().is_some())
            || !self.mir_trait_bound_proven(owner, target)
        {
            return Err("mutable chunk map witness proof".into());
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([input], ty::Ref(out, t, hir::Mutability::Mut))
                if t.is_param(0) && matches!(input.kind(),
                    ty::Ref(region, input_slice, hir::Mutability::Mut)
                    if region == out && !region.is_static() && input_slice.is_slice()))
        {
            return Err("mutable chunk map signature".into());
        }
        let witness = format!("BaView_{}_{}", trait_name(tcx, owner), ident(tcx.item_name(method)));
        let view_args = tcx.mk_args(&[target.into(), element.into()]);
        self.lower.method_witnesses.push((rustc_span::Symbol::intern(&witness), view_args));
        if element.has_non_region_param() {
            let storage = tcx.mk_args(&[element.into()]);
            self.lower.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
        }
        self.lower.program.types.witness_declarations.borrow_mut().insert(
            witness.clone(),
            format!("pub trait {witness}<T> {{
    fn prepare(mut data: [T], start: u64, end: u64, tag: Option<Self>) -> ()
    fn get(data: [T], start: u64, end: u64) -> Self
    fn put(mut data: [T], start: u64, end: u64, move value: Self) -> ()
}}"),
        );
        Ok((witness, target))
    }

    // Mutable counterpart of chunk_item: exactly one inner advance, exactly
    // one Option::map, and no captured state. The mapped conversion is not a
    // value copy; its witness is applied to the backing storage at each pull.
    fn mutable_chunk_item(&mut self, cursor: Ty<'tcx>) -> Result<(String, Ty<'tcx>), String> {
        let tcx = self.tcx();
        let mut borrow = None;
        let mut advanced = None;
        let mut mapped = None;
        let mut result = None;
        for step in self.steps()? {
            match step {
                Step::Assign(local, Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place))
                    if borrow.is_none()
                        && place.local.as_usize() == 1
                        && matches!(place.projection.as_slice(), [PlaceElem::Deref, PlaceElem::Field(i, _)] if i.as_usize() == 0)
                        && self.place_ty(*place) == cursor =>
                {
                    borrow = Some(local)
                }
                Step::Call(local, id, site, args)
                    if advanced.is_none()
                        && tcx.is_lang_item(id, LangItem::IteratorNext)
                        && site.type_at(0) == cursor
                        && matches!(args.as_slice(), [arg] if direct_local(arg).is_some_and(|l| Some(l) == borrow)) =>
                {
                    advanced = Some(local);
                }
                Step::Call(local, id, _, args)
                    if mapped.is_none()
                        && tcx.crate_name(id.krate).as_str() == "core"
                        && tcx.trait_of_assoc(id).is_none()
                        && tcx.item_name(id).as_str() == "map" =>
                {
                    let [option, closure] = args.as_slice() else {
                        return Err("mutable chunk map args".into());
                    };
                    if !direct_local(option).is_some_and(|l| Some(l) == advanced)
                        || !self
                            .place_ty_of(option)
                            .ty_adt_def()
                            .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::Option))
                    {
                        return Err("mutable chunk map receiver".into());
                    }
                    let ty::Closure(map, types) = *self.place_ty_of(closure).kind() else {
                        return Err("mutable chunk map closure".into());
                    };
                    if !types.as_closure().upvar_tys().is_empty() {
                        return Err("mutable chunk map captures".into());
                    }
                    let mut body = MirInline::chunk_body(self.lower, map, types, 1)?;
                    result = Some(body.convert_chunk_mut()?);
                    mapped = Some(local);
                }
                _ => return Err("mutable chunk iterator state".into()),
            }
        }
        if mapped != Some(mir::RETURN_PLACE) {
            return Err("mutable chunk iterator return".into());
        }
        result.ok_or("missing mutable chunk map".into())
    }

    // Track which local holds the unique cursor, its next Option, and the
    // mapped Option. A second advance, another state field, or a discarded
    // mapping would change the number or order of callback executions.
    fn chunk_item(&mut self, cursor: Ty<'tcx>, chunk: &str) -> Code {
        let tcx = self.tcx();
        let mut borrow = None;
        let mut advanced = None;
        let mut mapped = None;
        let mut result = None;
        for step in self.steps()? {
            match step {
                Step::Assign(local, Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place))
                    if borrow.is_none()
                        && place.local.as_usize() == 1
                        && matches!(place.projection.as_slice(), [PlaceElem::Deref, PlaceElem::Field(i, _)] if i.as_usize() == 0)
                        && self.place_ty(*place) == cursor =>
                {
                    borrow = Some(local)
                }
                Step::Call(local, id, site, args)
                    if advanced.is_none()
                        && tcx.is_lang_item(id, LangItem::IteratorNext)
                        && site.type_at(0) == cursor
                        && matches!(args.as_slice(), [arg] if direct_local(arg).is_some_and(|l| Some(l) == borrow)) =>
                {
                    advanced = Some(local);
                }
                Step::Call(local, id, _, args)
                    if mapped.is_none()
                        && tcx.crate_name(id.krate).as_str() == "core"
                        && tcx.trait_of_assoc(id).is_none()
                        && tcx.item_name(id).as_str() == "map" =>
                {
                    let [option, closure] = args.as_slice() else {
                        return Err("chunk map args".into());
                    };
                    if !direct_local(option).is_some_and(|l| Some(l) == advanced)
                        || !self
                            .place_ty_of(option)
                            .ty_adt_def()
                            .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::Option))
                    {
                        return Err("chunk map receiver".into());
                    }
                    let ty::Closure(map, types) = *self.place_ty_of(closure).kind() else {
                        return Err("chunk map closure".into());
                    };
                    if !types.as_closure().upvar_tys().is_empty() {
                        return Err("chunk map captures".into());
                    }
                    let mut body = MirInline::chunk_body(self.lower, map, types, 1)?;
                    result = Some(body.convert_chunk(chunk)?);
                    mapped = Some(local);
                }
                _ => return Err("chunk iterator state".into()),
            }
        }
        if mapped != Some(mir::RETURN_PLACE) {
            return Err("chunk iterator return".into());
        }
        result.ok_or("missing chunk map".into())
    }
}

fn direct_local(arg: &Operand<'_>) -> Option<mir::Local> {
    match arg {
        Operand::Move(place) | Operand::Copy(place) => place.as_local(),
        _ => None,
    }
}

impl<'b, 'tcx> Lower<'b, 'tcx> {
    // Multiple independently lowered cursors share both setup and loop
    // scope. Reserve each name before lowering the next expression.
    fn chunk_local(&self, base: &str) -> String {
        let name = self.unique_local(base.into());
        self.local_names.borrow_mut().used.insert(name.clone());
        name
    }


    // Cheap applicability gate for the projection proof. This must run
    // before callback validation: a malformed callback on an ordinary
    // iterator is not evidence about this projection path and must not
    // suppress the other `for_each` lowerings.
    fn mutable_projection_source_applicable(&self, source: &'tcx Expr<'tcx>) -> bool {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return false;
        };
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, _) = *iterator.kind() else {
            return false;
        };
        def.is_struct()
            && !def.did().is_local()
            && !def.has_dtor(self.tcx)
            && def.non_enum_variant().fields.len() == 1
            && matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
            && self.check.expr_ty(owner).peel_refs() == self.check.expr_ty_adjusted(owner).peel_refs()
            && matches!(self.check.expr_ty_adjusted(owner).kind(), ty::Ref(_, _, hir::Mutability::Mut))
    }

    // `for_each` over a proven mutable projection. The pixel is copied into
    // a temporary because the accepted callback performs exactly one final
    // assignment and cannot mutate the projected pixel before a possible
    // panic; under that proof temporary/writeback ordering is indistinguishable
    // from a direct mutable reference.
    pub(in crate::lower) fn mutable_projected_for_each(
        &mut self,
        source: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self.mutable_projection_source_applicable(source) {
            return Ok(None);
        }
        // Witness declarations are program-wide. A proof can register a view
        // and only fail later while lowering the callback, so restore the
        // global registry before the caller handles that failure.
        let witnesses = self
            .program
            .types
            .witness_declarations
            .borrow()
            .clone();
        let result = self.mutable_projected_for_each_inner(source, callback);
        if result.is_err() {
            *self.program.types.witness_declarations.borrow_mut() = witnesses;
        }
        result
    }

    fn mutable_projected_for_each_inner(
        &mut self,
        source: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Ok(None);
        };
        if !def.is_struct()
            || def.did().is_local()
            || def.has_dtor(tcx)
            || def.non_enum_variant().fields.len() != 1
            || !matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
            || self.check.expr_ty(owner).peel_refs() != self.check.expr_ty_adjusted(owner).peel_refs()
            || !matches!(self.check.expr_ty_adjusted(owner).kind(), ty::Ref(_, _, hir::Mutability::Mut))
        {
            return Ok(None);
        }

        let E::Closure(closure) = callback.kind else {
            return Ok(None);
        };
        let closure_body = self.tcx.hir_body(closure.body);
        let [param] = closure_body.params else {
            return Ok(None);
        };
        let PatKind::Binding(_, pixel_key, _, None) = param.pat.kind else {
            return Ok(None);
        };
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(param.pat).kind() else {
            return Ok(None);
        };

        let mut tail = closure_body.value;
        while let E::DropTemps(inner) | E::Use(inner, _) = tail.kind {
            tail = inner;
        }
        let assignment = if let E::Block(hir_block, _) = tail.kind {
            if hir_block.stmts.len() == 1 && hir_block.expr.is_none() {
                let (StmtKind::Expr(e) | StmtKind::Semi(e)) = hir_block.stmts[0].kind else {
                    return Err("mutable projection callback body".into());
                };
                e
            } else if hir_block.stmts.is_empty()
                && let Some(expr) = hir_block.expr
            {
                expr
            } else {
                return Err("mutable projection callback body".into());
            }
        } else {
            tail
        };
        let E::Assign(place, rhs, _) = assignment.kind else {
            return Err("mutable projection callback assignment".into());
        };
        let mut place_cursor = place;
        while let E::DropTemps(inner) | E::Use(inner, _) = place_cursor.kind {
            place_cursor = inner;
        }
        let E::Unary(UnOp::Deref, pixel_place) = place_cursor.kind else {
            return Err("mutable projection callback place".into());
        };
        let mut pixel_cursor = pixel_place;
        while let E::DropTemps(inner) | E::Use(inner, _) = pixel_cursor.kind {
            pixel_cursor = inner;
        }
        let E::Path(hir::QPath::Resolved(_, pixel_path)) = pixel_cursor.kind else {
            return Err("mutable projection callback place".into());
        };
        if pixel_path.res != Res::Local(pixel_key) {
            return Err("mutable projection callback place".into());
        }
        struct UsesLocal<'tcx> {
            tcx: TyCtxt<'tcx>,
            key: hir::HirId,
            uses: Vec<hir::HirId>,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for UsesLocal<'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::Path(hir::QPath::Resolved(_, path)) = e.kind
                    && path.res == Res::Local(self.key)
                {
                    self.uses.push(e.hir_id);
                }
                hir::intravisit::walk_expr(self, e);
            }

            fn visit_nested_body(&mut self, id: hir::BodyId) {
                self.visit_expr(self.tcx.hir_body(id).value);
            }
        }
        let mut uses = UsesLocal { tcx, key: pixel_key, uses: Vec::new() };
        hir::intravisit::Visitor::visit_expr(&mut uses, rhs);
        for use_id in uses.uses {
            let mut child = use_id;
            loop {
                let parent = self.tcx.parent_hir_node(child);
                let hir::Node::Expr(parent_expr) = parent else {
                    return Err("mutable projection callback pixel use".into());
                };
                match parent_expr.kind {
                    E::DropTemps(inner) | E::Use(inner, _) if inner.hir_id == child => {
                        child = parent_expr.hir_id;
                    }
                    E::Unary(UnOp::Deref, inner) if inner.hir_id == child => {
                        let deref_id = parent_expr.hir_id;
                        let mut owner = deref_id;
                        loop {
                            let hir::Node::Expr(owner_expr) = self.tcx.parent_hir_node(owner) else {
                                break;
                            };
                            match owner_expr.kind {
                                E::DropTemps(inner) | E::Use(inner, _) if inner.hir_id == owner => {
                                    owner = owner_expr.hir_id;
                                }
                                E::Field(inner, _) if inner.hir_id == owner => {
                                    owner = owner_expr.hir_id;
                                }
                                E::Index(inner, _, _) if inner.hir_id == owner => {
                                    owner = owner_expr.hir_id;
                                }
                                E::AddrOf(_, _, inner) if inner.hir_id == owner => {
                                    return Err("mutable projection callback reference in rhs".into());
                                }
                                E::MethodCall(_, receiver, ..) if receiver.hir_id == owner => {
                                    return Err("mutable projection callback method receiver".into());
                                }
                                E::Assign(lhs, ..) | E::AssignOp(_, lhs, ..) if lhs.hir_id == owner => {
                                    return Err("mutable projection callback write in rhs".into());
                                }
                                _ => break,
                            }
                        }
                        break;
                    }
                    _ => return Err("mutable projection callback pixel use".into()),
                }
            }
        }

        let cursor = def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, args)
            .skip_normalization();
        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("mutable projection factory")?;
        let (target_method, site) = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        let mut factory = MirInline::chunk_body(self, target_method, site, 0)?;
        let cursor = factory.normalize_ty(cursor);
        let mut input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let mut setup = Vec::new();
        let value = factory.chunk_source(input, &mut setup, cursor)?;
        let MirShape::Tuple(values) = value.shape else {
            return Err("mutable projection storage".into());
        };
        let [base, _] = values.as_slice() else {
            return Err("mutable projection chunks".into());
        };
        let width = value.text;
        let (backing, start_base, end_base) = match &base.shape {
            MirShape::MutablePlace => (
                base.text.clone(),
                "0u64".to_owned(),
                format!("{}.len()", base.text),
            ),
            MirShape::MutSliceAddress { start, end, projection: None, setup: view_setup, .. } => {
                if let Some(view_setup) = view_setup {
                    setup.push(view_setup.clone());
                }
                (base.text.clone(), start.clone(), end.clone())
            }
            _ => return Err("mutable projection provenance".into()),
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (next_impl, next_site) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
        let mut next_body = MirInline::chunk_body(self, next_impl, next_site, 0)?;
        let (witness, witness_target) = next_body.mutable_chunk_item(cursor)?;
        if witness_target != target {
            return Err("mutable projection target mismatch".into());
        }

        let target_ty = self.ty(target)?;
        let total = self.chunk_local("baMutProjectionLen");
        let ordinal = self.chunk_local("baMutProjectionAt");
        let start = self.chunk_local("baMutProjectionStart");
        let end = self.chunk_local("baMutProjectionEnd");
        let current = self.chunk_local("baMutProjectionCurrent");
        setup.push(format!("let {total}: u64 = (({end_base}) - ({start_base})) / {width}"));
        let mut callback_setup = Vec::new();
        let callback_code = self.inline_iterator_closure(closure, [(param.pat, current.as_str())], &mut callback_setup)?;
        setup.extend(callback_setup);
        let add_base = if start_base == "0u64" {
            format!("{ordinal} * {width}")
        } else {
            format!("({start_base}) + {ordinal} * {width}")
        };
        let body = block(&[
            format!("let {start}: u64 = {add_base}"),
            format!("let {end}: u64 = {start} + {width}"),
            format!("{witness}.prepare(mut {backing}, {start}, {end}, Option<{target_ty}>.None)"),
            format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end})"),
            callback_code,
            format!("{witness}.put(mut {backing}, {start}, {end}, move {current})"),
        ]);
        setup.push(format!("for {ordinal} in 0u64..{total} {body}"));
        Ok(Some(block(&setup)))
    }


    pub(in crate::lower) fn mapped_chunks(
        &mut self,
        source: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Code {
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
        {
            let id = self
                .check
                .type_dependent_def_id(source.hir_id)
                .ok_or("chunk zip")?;
            let args = self.check.node_args(source.hir_id);
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if !matches!(ty::Instance::try_resolve(self.tcx, env, id, args),
                Ok(Some(instance)) if instance.def_id() == id)
                || self.check.expr_ty(left) != self.check.expr_ty_adjusted(left)
                || self.check.expr_ty(right) != self.check.expr_ty_adjusted(right)
            {
                return Err("custom chunk zip".into());
            }

            // Zip::next polls the left iterator first, even when the right
            // is exhausted. That final conversion can panic. Evaluate both
            // factories once before entering the loop, in argument order.
            let ordinal = item.clone();
            let mut right_item = ordinal.clone();
            let mut right_steps = Vec::new();
            let left_len = self.chunk_loop(left, setup, steps, item)?;
            let right_len = self.chunk_loop(right, setup, &mut right_steps, &mut right_item)?;
            steps.push(format!("if {ordinal} >= {right_len} {{ break }}"));
            steps.extend(right_steps);
            let pair = self.chunk_local("baChunkPair");
            steps.push(format!("let {pair} = ({item}, {right_item})"));
            *item = pair;
            return Ok(format!("0..{left_len}"));
        }
        let len = self.chunk_loop(source, setup, steps, item)?;
        Ok(format!("0..{len}"))
    }

    pub(in crate::lower) fn chunk_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Err("chunk method".into());
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("chunk iterator".into());
        };
        if !def.is_struct()
            || def.did().is_local()
            || def.has_dtor(tcx)
            || def.non_enum_variant().fields.len() != 1
            || !matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
            || self.check.expr_ty(owner).peel_refs()
                != self.check.expr_ty_adjusted(owner).peel_refs()
            || !matches!(
                self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        {
            return Err("chunk iterator receiver".into());
        }
        let cursor = def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, args)
            .skip_normalization();
        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("chunk factory")?;
        let (target, site) = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        let mut factory = MirInline::chunk_body(self, target, site, 0)?;
        let cursor = factory.normalize_ty(cursor);
        let input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        let value = factory.chunk_source(input, setup, cursor)?;
        let MirShape::Tuple(values) = value.shape else {
            return Err("chunk storage".into());
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (target, site) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
        let chunk = self.chunk_local("baChunk");
        let mut body = MirInline::chunk_body(self, target, site, 0)?;
        let mapped = body.chunk_item(cursor, &chunk)?;
        let [base, _] = values.as_slice() else {
            return Err("chunk arguments".into());
        };
        let base = &base.text;
        let size = &value.text;
        let start = format!("{item} * {size}");
        steps.push(format!("let {chunk} = ({base})[{start}..{start} + {size}]"));
        *item = self.chunk_local("baMappedChunk");
        steps.push(format!("let {item} = {mapped}"));
        Ok(format!("(({base}).len() / {size})"))
    }
}
