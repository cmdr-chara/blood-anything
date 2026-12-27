// Lower borrowed chunk iterators at the for-loop boundary. The cursor itself
// never becomes a Blood value. A scalar wrapper can carry coordinates
// across calls to next, including the final poll that returns None.
use super::*;
mod coordinates;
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
            closures: Default::default(),
            closure_refs: Default::default(),
            machine: false,
            has_bounds_check: false,
            fmt_tail: false,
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
                    } else if let [base] = inputs.as_slice()
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                        && matches!(base.ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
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
            let left_len = self.chunk_loop(left, setup, steps, item, false)?;
            let right_len =
                self.chunk_loop(right, setup, &mut right_steps, &mut right_item, false)?;
            steps.push(format!("if {ordinal} >= {right_len} {{ break }}"));
            steps.extend(right_steps);
            let pair = self.chunk_local("baChunkPair");
            steps.push(format!("let {pair} = ({item}, {right_item})"));
            *item = pair;
            return Ok(format!("0..{left_len}"));
        }
        self.chunk_loop(source, setup, steps, item, true)
    }

    fn chunk_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
        standalone: bool,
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
            || def.non_enum_variant().fields.is_empty()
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
        let stateful = def.non_enum_variant().fields.len() > 1;
        if stateful && !standalone {
            return Err("nested zip cursor state".into());
        }
        let inner = if stateful {
            def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
                .ty(tcx, args)
                .skip_normalization()
        } else {
            iterator
        };
        let ty::Adt(wrapper, params) = *inner.kind() else {
            return Err("cursor wrapper".into());
        };
        if !wrapper.is_struct()
            || wrapper.did().is_local()
            || wrapper.has_dtor(tcx)
            || wrapper.non_enum_variant().fields.len() != 1
        {
            return Err("unproven inner cursor".into());
        }
        let cursor = wrapper.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, params)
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
        let (value, state) = if stateful {
            factory.state_factory(input, setup, inner, cursor)?
        } else {
            (factory.chunk_source(input, setup, cursor)?, Vec::new())
        };
        let MirShape::Tuple(values) = value.shape else {
            return Err("chunk storage".into());
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (target, site) = self.resolved(next, tcx.mk_args(&[inner.into()]));
        let chunk = self.chunk_local("baChunk");
        let mut body = MirInline::chunk_body(self, target, site, 0)?;
        let mapped = body.chunk_item(cursor, &chunk)?;
        let [base, _] = values.as_slice() else {
            return Err("chunk arguments".into());
        };
        let base = &base.text;
        let size = &value.text;
        let len = format!("(({base}).len() / {size})");
        let coordinates = if stateful {
            let (target, site) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
            let mut body = MirInline::chunk_body(self, target, site, 0)?;
            let update = body.state_step(state)?;
            let pair = self.chunk_local("baCoordinates");
            // The final next can trap before it observes None. Include
            // this poll, but never construct a chunk or call the map for it.
            steps.push(format!("let {pair} = {update}"));
            steps.push(format!("if {item} == {len} {{ break }}"));
            Some(pair)
        } else {
            None
        };
        let start = format!("{item} * {size}");
        steps.push(format!("let {chunk} = ({base})[{start}..{start} + {size}]"));
        *item = self.chunk_local("baMappedChunk");
        steps.push(format!("let {item} = {mapped}"));
        if let Some(pair) = coordinates {
            let output = self.chunk_local("baLocated");
            steps.push(format!("let {output} = ({pair}.0, {pair}.1, {item})"));
            *item = output;
            Ok(format!("0..={len}"))
        } else if standalone {
            Ok(format!("0..{len}"))
        } else {
            Ok(len)
        }
    }
}
