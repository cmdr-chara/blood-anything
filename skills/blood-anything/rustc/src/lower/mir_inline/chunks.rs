// Lower borrowed chunk iterators at the for-loop boundary. The cursor itself
// never becomes a Blood value. Its only state is the next complete chunk.
use super::*;
use mir::{Operand, PlaceElem, Rvalue, StatementKind, TerminatorKind};

mod fill;
mod tuple_zip;
pub(super) use fill::Fill;

#[derive(Clone)]
struct Conversion<'tcx> {
    method: DefId,
    site: ty::GenericArgsRef<'tcx>,
    element: Ty<'tcx>,
    target: Ty<'tcx>,
    output: Ty<'tcx>,
}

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
            frame: MirInline::next_frame(),
            aliases: Default::default(),
            alias_shapes: Default::default(),
            closures: Default::default(),
            closure_refs: Default::default(),
            machine: false,
            effect_machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
        })
    }

    // Follow control flow, including forwarders and let bindings. Reject
    // stores, branches, cleanup on the normal path, and any overwritten local.
    fn steps(&self) -> Result<Vec<Step<'tcx>>, String> {
        self.linear_steps(true)
    }

    fn linear_steps(&self, single_assignment: bool) -> Result<Vec<Step<'tcx>>, String> {
        let mut seen = HashSet::new();
        let mut bb = mir::START_BLOCK;
        let mut out = Vec::new();
        let dest = |place: mir::Place<'tcx>| {
            place
                .as_local()
                .filter(|&l| !single_assignment || self.assignments(l) == 1)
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

    // A trait can reinterpret a whole mutable slice as a mutable slice of
    // another Copy element. Unlike the single-projection witness, conversion
    // happens once at the factory call. The witness returns the logical
    // element count then, while indexed get/put operations represent the
    // later iterator accesses without repeating conversion effects.
    fn projected_mut_slice(
        &mut self,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        inputs: &[MirValue<'tcx>],
        dest: Ty<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let tcx = self.tcx();
        let [input] = inputs else { return Ok(None) };
        let Some(owner) = tcx.trait_of_assoc(method) else { return Ok(None) };
        let MirShape::MutSliceAddress { element, start, end, projection: None, setup: None, .. } =
            &input.shape else { return Ok(None) };
        let ty::Ref(_, input_slice, hir::Mutability::Mut) = *input.ty.kind() else {
            return Ok(None);
        };
        let ty::Slice(input_element) = *input_slice.kind() else {
            return Ok(None);
        };
        if self.normalize_ty(input_element) != *element {
            return Ok(None);
        }
        let ty::Ref(_, output_slice, hir::Mutability::Mut) = *dest.kind() else {
            return Ok(None);
        };
        let ty::Slice(target) = *output_slice.kind() else {
            return Ok(None);
        };
        if !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.lower.id), target) {
            return Ok(None);
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([input_sig], ty::Ref(out_region, out_ty, hir::Mutability::Mut))
                if matches!(out_ty.kind(), ty::Slice(out_element) if out_element.is_param(0))
                    && matches!(input_sig.kind(),
                        ty::Ref(in_region, in_ty, hir::Mutability::Mut)
                        if in_region == out_region && !in_region.is_static() && in_ty.is_slice()))
        {
            return Ok(None);
        }
        let concrete = self.lower.key.args.is_some();
        // A consumer may inline a separately proven Vec projection. Verify
        // the substitution in the factory's environment, not the caller's.
        if concrete && !self.lower.program.functions[&self.lower.key].field_slice.as_ref()
            .is_some_and(|view| view.projected_storage())
        {
            let factory = Key::original(self.body.source.def_id());
            let storage = self.lower.program.functions.get(&factory)
                .and_then(|f| f.field_slice.as_ref())
                .filter(|view| view.projected())
                .and_then(|view| view.element(&self.lower.program.types, self.args));
            if storage != Some(*element) {
                return Ok(None);
            }
        }
        if site.types().collect::<Vec<_>>() != [target]
            || site.iter().any(|arg| arg.as_const().is_some())
            || !self.mir_trait_bound_proven(owner, target)
        {
            return Ok(None);
        }
        let witness = format!("BaSliceView_{}_{}", trait_name(tcx, owner), ident(tcx.item_name(method)));
        let len = if concrete {
            // A concrete call must use the selected implementation. Only a
            // transparent whole-array cast can replace the prepare operation.
            let (id, args) = self.lower.resolved(method, site);
            let key = Key { id, args: Some(args), array_views: 0 };
            let width = crate::lower::transparent::mutable_pack_width(tcx, key, *element, target)
                .ok_or("unproven concrete mutable slice layout")?;
            format!("({end} - {start}) / {width}u64")
        } else {
            let view_args = tcx.mk_args(&[target.into(), (*element).into()]);
            self.lower.method_witnesses.push((rustc_span::Symbol::intern(&witness), view_args));
            if element.has_non_region_param() {
                let storage = tcx.mk_args(&[(*element).into()]);
                self.lower.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
            }
            self.lower.program.types.witness_declarations.borrow_mut().insert(
                witness.clone(),
                format!("pub trait {witness}<T> {{
    fn prepare(mut data: [T], start: u64, end: u64, tag: Option<Self>) -> u64
    fn get(data: [T], start: u64, end: u64, at: u64) -> Self
    fn put(mut data: [T], start: u64, end: u64, at: u64, move value: Self) -> ()
}}"),
            );
            let len = self.lower.chunk_local("baSliceProjectionLen");
            let parameter = self.lower.ty(target)?;
            setup.push(format!(
                "let {len}: u64 = {witness}.prepare(mut {}, {start}, {end}, Option<{parameter}>.None)",
                input.text
            ));
            len
        };
        let view = MirValue {
            text: input.text.clone(),
            ty: dest,
            shape: MirShape::MutSliceAddress {
                element: *element,
                align: None,
                projection: Some(witness),
                start: start.clone(),
                end: end.clone(),
                setup: None,
            },
        };
        let len_value = self.value(len, tcx.types.u64);
        Ok(Some(MirValue {
            text: input.text.clone(),
            ty: dest,
            shape: MirShape::Tuple(vec![view, len_value]),
        }))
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
                    } else if let Some(projected) = self.projected_mut_slice(id, site, &inputs, dest, setup)? {
                        projected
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
    fn chunk_conversion(&mut self) -> Result<Conversion<'tcx>, String> {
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
        Ok(Conversion { method, site, element, target, output })
    }

    fn mutable_chunk_item(&mut self, cursor: Ty<'tcx>) -> Result<(String, Ty<'tcx>), String> {
        let Conversion { method, site, element, target, .. } = self.chunk_mapping(cursor)?;
        let tcx = self.tcx();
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
    fn chunk_mapping(&mut self, cursor: Ty<'tcx>) -> Result<Conversion<'tcx>, String> {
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
                    result = Some(body.chunk_conversion()?);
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

// Symbolic scalar/aggregate values used only to prove a row-major cursor's
// state transition. They never become Blood text; the generated loop repeats
// the proven transition with ordinary checked arithmetic.
#[derive(Clone, Debug, PartialEq)]
enum GridSym<'tcx> {
    Const(u128),
    Field(usize),
    MutField(usize),
    CheckedAdd(Box<GridSym<'tcx>>, Box<GridSym<'tcx>>),
    Overflow(Box<GridSym<'tcx>>),
    Ge(Box<GridSym<'tcx>>, Box<GridSym<'tcx>>),
    Not(Box<GridSym<'tcx>>),
    Tuple(Vec<GridSym<'tcx>>),
    Closure(DefId, ty::GenericArgsRef<'tcx>, Vec<GridSym<'tcx>>),
    InnerNext,
    Mapped(DefId, ty::GenericArgsRef<'tcx>, Vec<GridSym<'tcx>>),
    Capture(usize),
    Item,
}

#[derive(Clone)]
struct GridState<'tcx> {
    env: HashMap<mir::Local, GridSym<'tcx>>,
    fields: HashMap<usize, GridSym<'tcx>>,
    branch: Option<(GridSym<'tcx>, bool)>,
    checked_adds: Vec<GridSym<'tcx>>,
    nexts: usize,
    maps: usize,
    advanced_field: Option<usize>,
}

impl<'tcx> GridState<'tcx> {
    fn new() -> Self {
        Self {
            env: HashMap::new(),
            fields: HashMap::new(),
            branch: None,
            checked_adds: Vec::new(),
            nexts: 0,
            maps: 0,
            advanced_field: None,
        }
    }

    fn field(&self, index: usize) -> GridSym<'tcx> {
        self.fields.get(&index).cloned().unwrap_or(GridSym::Field(index))
    }
}

struct GridRoles {
    x: usize,
    y: usize,
    width: usize,
}

struct EnumeratedMutableProjection {
    setup: Vec<String>,
    backing: String,
    start_base: String,
    end_base: String,
    width: String,
    witness: String,
    target_ty: String,
    coordinate_type: String,
    x_state: String,
    y_state: String,
    width_state: String,
    total: String,
    ordinal: String,
    start: String,
    end: String,
    current: String,
    x_value: String,
    y_value: String,
    direct_slice: bool,
}

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    fn grid_constant(&mut self, constant: &mir::ConstOperand<'tcx>) -> Result<GridSym<'tcx>, String> {
        let tcx = self.tcx();
        let konst: mir::Const<'tcx> = self.instantiate(constant.const_);
        let ty = self.normalize_ty(konst.ty());
        let env = ty::TypingEnv::post_analysis(tcx, self.lower.id);
        let value = konst
            .eval(tcx, env, constant.span)
            .map_err(|_| "grid unevaluated constant")?;
        let Some(width) = self.lower.scalar_width(ty) else {
            return Err("grid constant type".into());
        };
        let bits = value
            .try_to_bits(rustc_abi::Size::from_bits(width))
            .ok_or("grid scalar constant")?;
        Ok(GridSym::Const(bits))
    }

    fn grid_place(
        &mut self,
        place: mir::Place<'tcx>,
        state: &GridState<'tcx>,
    ) -> Result<GridSym<'tcx>, String> {
        let mut value = if place.local == mir::Local::from_usize(1) {
            None
        } else {
            state.env.get(&place.local).cloned()
        };
        let mut self_owned = place.local == mir::Local::from_usize(1);
        for elem in place.projection {
            match elem {
                PlaceElem::Deref if self_owned => {
                    self_owned = true;
                }
                PlaceElem::Deref => {}
                PlaceElem::Field(index, _) if self_owned => {
                    value = Some(state.field(index.as_usize()));
                    self_owned = false;
                }
                PlaceElem::Field(index, _) => {
                    let current = value.ok_or("grid local projection")?;
                    value = Some(match current {
                        GridSym::CheckedAdd(left, right) if index.as_usize() == 0 => {
                            GridSym::CheckedAdd(left, right)
                        }
                        GridSym::CheckedAdd(left, right) if index.as_usize() == 1 => {
                            GridSym::Overflow(Box::new(GridSym::CheckedAdd(left, right)))
                        }
                        GridSym::Tuple(values) => values
                            .get(index.as_usize())
                            .cloned()
                            .ok_or("grid tuple projection")?,
                        _ => return Err("grid projection".into()),
                    });
                }
                _ => return Err("grid place projection".into()),
            }
        }
        if self_owned {
            return Err("whole grid state".into());
        }
        value.ok_or_else(|| {
            if place.local == mir::Local::from_usize(1) {
                "whole grid state".into()
            } else {
                "grid unknown local".into()
            }
        })
    }

    fn grid_operand(
        &mut self,
        operand: &Operand<'tcx>,
        state: &GridState<'tcx>,
    ) -> Result<GridSym<'tcx>, String> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => self.grid_place(*place, state),
            Operand::Constant(constant) => self.grid_constant(constant),
            Operand::RuntimeChecks(_) => Err("grid runtime checks".into()),
        }
    }

    fn grid_rvalue(
        &mut self,
        rv: &'tcx Rvalue<'tcx>,
        state: &GridState<'tcx>,
    ) -> Result<GridSym<'tcx>, String> {
        match rv {
            Rvalue::Use(..) => {
                let Rvalue::Use(operand, _) = rv else { unreachable!() };
                self.grid_operand(operand, state)
            }
            Rvalue::CopyForDeref(place) => self.grid_place(*place, state),
            Rvalue::Ref(_, mir::BorrowKind::Shared, place) => self.grid_place(*place, state),
            Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, _) => return Err("grid mutable borrow".into()),
            Rvalue::BinaryOp(op, operands) => {
                let (left, right) = &**operands;
                let left = self.grid_operand(left, state)?;
                let right = self.grid_operand(right, state)?;
                match op {
                    mir::BinOp::AddWithOverflow => {
                        Ok(GridSym::CheckedAdd(Box::new(left), Box::new(right)))
                    }
                    mir::BinOp::Ge => Ok(GridSym::Ge(Box::new(left), Box::new(right))),
                    _ => Err("grid binary operation".into()),
                }
            }
            Rvalue::UnaryOp(mir::UnOp::Not, operand) => {
                Ok(GridSym::Not(Box::new(self.grid_operand(operand, state)?)))
            }
            Rvalue::Aggregate(kind, operands) => {
                let values = operands
                    .iter()
                    .map(|operand| self.grid_operand(operand, state))
                    .collect::<Result<Vec<_>, _>>()?;
                match &**kind {
                    mir::AggregateKind::Tuple => Ok(GridSym::Tuple(values)),
                    mir::AggregateKind::Closure(id, args) => {
                        Ok(GridSym::Closure(*id, *args, values))
                    }
                    _ => Err("grid aggregate".into()),
                }
            }
            _ => Err("grid assignment".into()),
        }
    }

    fn grid_walk(
        &mut self,
        bb: mir::BasicBlock,
        mut state: GridState<'tcx>,
        paths: &mut Vec<GridState<'tcx>>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 48 || paths.len() > 8 {
            return Err("grid control flow".into());
        }
        let body = self.body;
        let block = &body.basic_blocks[bb];
        for statement in &block.statements {
            match &statement.kind {
                StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {}
                StatementKind::Assign(pair) => {
                    let (dest, rv) = &**pair;
                    if dest.local == mir::Local::from_usize(1)
                        && let [PlaceElem::Deref, PlaceElem::Field(index, _)] = dest.projection.as_slice()
                    {
                        let value = self.grid_rvalue(rv, &state)?;
                        state.fields.insert(index.as_usize(), value);
                        continue;
                    }
                    if dest.projection.is_empty() {
                        if state.env.contains_key(&dest.local) {
                            return Err("grid local overwrite".into());
                        }
                        let value = if let Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place) = rv {
                            if place.local != mir::Local::from_usize(1)
                                || !matches!(place.projection.as_slice(), [PlaceElem::Deref, PlaceElem::Field(..)])
                            {
                                return Err("grid mutable borrow".into());
                            }
                            let [PlaceElem::Deref, PlaceElem::Field(index, _)] = place.projection.as_slice() else {
                                return Err("grid mutable borrow".into());
                            };
                            GridSym::MutField(index.as_usize())
                        } else {
                            self.grid_rvalue(rv, &state)?
                        };
                        state.env.insert(dest.local, value);
                        continue;
                    }
                    return Err("grid write".into());
                }
                _ => return Err("grid statement".into()),
            }
        }
        let terminator = block.terminator().kind.clone();
        match terminator {
            TerminatorKind::Return => {
                paths.push(state);
                Ok(())
            }
            TerminatorKind::Goto { target } => self.grid_walk(target, state, paths, depth + 1),
            TerminatorKind::SwitchInt { discr, targets } => {
                let condition = self.grid_operand(&discr, &state)?;
                let mut arms = targets.iter().collect::<Vec<_>>();
                if arms.len() != 1 || !matches!(arms[0].0, 0 | 1) {
                    return Err("grid branch shape".into());
                }
                let (value, explicit) = arms.remove(0);
                let otherwise = targets.otherwise();
                for (taken, target) in [(value != 0, explicit), (value == 0, otherwise)] {
                    let mut branch = state.clone();
                    branch.branch = Some((condition.clone(), taken));
                    self.grid_walk(target, branch, paths, depth + 1)?;
                }
                Ok(())
            }
            TerminatorKind::Assert { cond, expected, target, .. } => {
                let GridSym::Overflow(sum) = self.grid_operand(&cond, &state)? else {
                    return Err("grid assertion".into());
                };
                // The inner cursor can write through the slice before yielding
                // a pixel. Blood checks both coordinates before that conversion.
                if expected || state.nexts != 0 {
                    return Err("grid overflow check order".into());
                }
                state.checked_adds.push(*sum);
                self.grid_walk(target, state, paths, depth + 1)
            }
            TerminatorKind::Call { func, args, destination, target: Some(target), .. } => {
                let ty::FnDef(id, _site) = *self.place_ty_of(&func).kind() else {
                    return Err("grid indirect call".into());
                };
                let inputs = args
                    .iter()
                    .map(|arg| self.grid_operand(&arg.node, &state))
                    .collect::<Result<Vec<_>, _>>()?;
                let tcx = self.tcx();
                let value = if tcx.is_lang_item(id, LangItem::IteratorNext) {
                    let Some(GridSym::MutField(field)) = inputs.first() else {
                        return Err("grid cursor advance".into());
                    };
                    if state.nexts != 0 || inputs.len() != 1 {
                        return Err("grid cursor advance".into());
                    }
                    state.nexts += 1;
                    state.advanced_field = Some(*field);
                    GridSym::InnerNext
                } else if tcx.crate_name(id.krate).as_str() == "core"
                    && tcx.trait_of_assoc(id).is_none()
                    && tcx.item_name(id).as_str() == "map"
                {
                    if state.maps != 0 || inputs.len() != 2 || !matches!(inputs[0], GridSym::InnerNext) {
                        return Err("grid option map".into());
                    }
                    let GridSym::Closure(closure, closure_args, captures) = inputs[1].clone() else {
                        return Err("grid option closure".into());
                    };
                    state.maps += 1;
                    GridSym::Mapped(closure, closure_args, captures)
                } else {
                    return Err(format!("grid call {}", tcx.def_path_str(id)));
                };
                if destination.projection.is_empty() {
                    state.env.insert(destination.local, value);
                } else {
                    return Err("grid call destination".into());
                }
                self.grid_walk(target, state, paths, depth + 1)
            }
            _ => Err("grid terminator".into()),
        }
    }

    fn grid_closure_output(&mut self, id: DefId, args: ty::GenericArgsRef<'tcx>) -> Result<(), String> {
        let upvars = args.as_closure().upvar_tys();
        if upvars.len() != 2
            || !upvars.iter().all(|ty| matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_integral()))
        {
            return Err("grid closure captures".into());
        }
        let mut body = MirInline::chunk_body(self.lower, id, args, 1)?;
        if body.body.arg_count != 2 {
            return Err("grid closure args".into());
        }
        let mut env = HashMap::from([
            (mir::Local::from_usize(1), GridSym::Tuple(vec![GridSym::Capture(0), GridSym::Capture(1)])),
            (mir::Local::from_usize(2), GridSym::Item),
        ]);
        for step in body.steps()? {
            let Step::Assign(local, rv) = step else {
                return Err("grid closure effects".into());
            };
            let value = match rv {
                Rvalue::Use(..) => {
                    let Rvalue::Use(operand, _) = rv else { unreachable!() };
                    body.grid_closure_operand(operand, &env)?
                }
                Rvalue::CopyForDeref(place) => body.grid_closure_place(*place, &env)?,
                Rvalue::Aggregate(kind, operands) if matches!(&**kind, mir::AggregateKind::Tuple) => {
                    let values = operands
                        .iter()
                        .map(|operand| body.grid_closure_operand(operand, &env))
                        .collect::<Result<Vec<_>, _>>()?;
                    GridSym::Tuple(values)
                }
                _ => return Err("grid closure assignment".into()),
            };
            env.insert(local, value);
        }
        let result = env.remove(&mir::RETURN_PLACE).ok_or("grid closure return")?;
        if !matches!(result,
            GridSym::Tuple(values)
            if values.len() == 3
                && values[0] == GridSym::Capture(0)
                && values[1] == GridSym::Capture(1)
                && values[2] == GridSym::Item)
        {
            return Err("grid closure order".into());
        }
        Ok(())
    }

    fn grid_closure_operand(
        &mut self,
        operand: &Operand<'tcx>,
        env: &HashMap<mir::Local, GridSym<'tcx>>,
    ) -> Result<GridSym<'tcx>, String> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => self.grid_closure_place(*place, env),
            Operand::Constant(_) | Operand::RuntimeChecks(_) => Err("grid closure constant".into()),
        }
    }

    fn grid_closure_place(
        &mut self,
        place: mir::Place<'tcx>,
        env: &HashMap<mir::Local, GridSym<'tcx>>,
    ) -> Result<GridSym<'tcx>, String> {
        let mut value = env
            .get(&place.local)
            .cloned()
            .ok_or("grid closure local")?;
        for elem in place.projection {
            match elem {
                PlaceElem::Deref => {}
                PlaceElem::Field(index, _) => {
                    let GridSym::Tuple(values) = value else {
                        return Err("grid closure projection".into());
                    };
                    value = values.get(index.as_usize()).cloned().ok_or("grid closure field")?;
                }
                _ => return Err("grid closure place".into()),
            }
        }
        Ok(value)
    }

    fn grid_roles(
        &mut self,
        cursor_field: usize,
        scalar_fields: &[usize],
    ) -> Result<GridRoles, String> {
        let mut paths = Vec::new();
        self.grid_walk(mir::START_BLOCK, GridState::new(), &mut paths, 0)?;
        if paths.len() != 2 {
            return Err("grid path count".into());
        }
        let mut branch_condition = None;
        let mut outcomes = Vec::new();
        for path in &paths {
            let Some((condition, taken)) = &path.branch else {
                return Err("grid branch missing".into());
            };
            let GridSym::Ge(left, right) = condition else {
                return Err("grid comparison".into());
            };
            let (GridSym::Field(x), GridSym::Field(width)) = (&**left, &**right) else {
                return Err("grid comparison fields".into());
            };
            if branch_condition.is_none() {
                branch_condition = Some((*x, *width));
            } else if branch_condition != Some((*x, *width)) {
                return Err("grid branch mismatch".into());
            }
            if path.nexts != 1 || path.maps != 1 || path.advanced_field != Some(cursor_field) {
                return Err("grid cursor use".into());
            }
            let result = path.env.get(&mir::RETURN_PLACE).ok_or("grid result")?;
            let GridSym::Mapped(closure, closure_args, captures) = result else {
                return Err("grid return".into());
            };
            if captures.len() != 2 {
                return Err("grid capture count".into());
            }
            outcomes.push((*x, *width, *taken, path, *closure, *closure_args, captures.clone()));
        }
        let Some((x, width)) = branch_condition else {
            return Err("grid roles".into());
        };
        let ys = scalar_fields
            .iter()
            .copied()
            .filter(|field| *field != x && *field != width && *field != cursor_field)
            .collect::<Vec<_>>();
        let [y] = ys.as_slice() else {
            return Err("grid row field".into());
        };
        if x == width || x == *y || width == *y {
            return Err("grid aliased state".into());
        }
        for (px, pwidth, taken, path, closure, closure_args, captures) in outcomes {
            if px != x || pwidth != width {
                return Err("grid role mismatch".into());
            }
            for (field, _) in &path.fields {
                if *field != x && *field != *y {
                    return Err("grid extra state write".into());
                }
            }
            let one = GridSym::Const(1);
            let zero = GridSym::Const(0);
            let add = |value: GridSym<'tcx>| {
                GridSym::CheckedAdd(Box::new(value), Box::new(one.clone()))
            };
            let (pre_x, pre_y, final_x, final_y) = if taken {
                (
                    zero.clone(),
                    add(GridSym::Field(*y)),
                    add(zero),
                    add(GridSym::Field(*y)),
                )
            } else {
                (
                    GridSym::Field(x),
                    GridSym::Field(*y),
                    add(GridSym::Field(x)),
                    GridSym::Field(*y),
                )
            };
            let checks_match = if taken {
                path.checked_adds == [final_y.clone(), final_x.clone()]
            } else {
                path.checked_adds.as_slice() == std::slice::from_ref(&final_x)
            };
            if !checks_match
                || path.field(x) != final_x
                || path.field(*y) != final_y
                || path.field(width) != GridSym::Field(width)
                || captures[0] != pre_x
                || captures[1] != pre_y
            {
                return Err("grid coordinate transition".into());
            }
            self.grid_closure_output(closure, closure_args)?;
        }
        Ok(GridRoles { x, y: *y, width })
    }

    fn erase_cursor_regions(&self, value: Ty<'tcx>) -> Ty<'tcx> {
        let tcx = self.tcx();
        let env = if value.has_non_region_param() {
            ty::TypingEnv::post_analysis(tcx, self.lower.id)
        } else {
            ty::TypingEnv::fully_monomorphized()
        };
        tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(value))
            .unwrap_or(value)
    }

    // Evaluate a four-field row-major cursor factory. Exactly one field is
    // the nested chunk cursor; the other three scalar fields are returned in
    // struct-field order and their roles are established by the `next` proof.
    fn enumerate_source(
        &mut self,
        input: MirValue<'tcx>,
        setup: &mut Vec<String>,
        cursor: Ty<'tcx>,
        chunk_cursor: Ty<'tcx>,
        outer: Ty<'tcx>,
    ) -> Result<Vec<MirValue<'tcx>>, String> {
        if self.body.arg_count != 1 {
            return Err("enumerate input count".into());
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
                        | Rvalue::CopyForDeref(..)
                        | Rvalue::Ref(_, mir::BorrowKind::Shared, _)
                        | Rvalue::Cast(mir::CastKind::IntToInt, ..) => {
                            self.eval_rvalue(rv, dest, &env)?
                        }
                        Rvalue::Aggregate(kind, operands)
                            if self.erase_cursor_regions(dest) == self.erase_cursor_regions(outer) && operands.len() == 4 =>
                        {
                            let mir::AggregateKind::Adt(..) = **kind else {
                                return Err("enumerate aggregate".into());
                            };
                            let mut values = Vec::new();
                            let mut cursor_count = 0;
                            for operand in operands {
                                let value = self.eval_operand(operand, &env)?;
                                if direct_local(operand).is_some_and(|l| cursors.contains(&l)) {
                                    cursor_count += 1;
                                }
                                values.push(value);
                            }
                            if cursor_count != 1 {
                                return Err("enumerate cursor field".into());
                            }
                            MirValue { text: String::new(), ty: dest, shape: MirShape::Tuple(values) }
                        }
                        _ => return Err("enumerate assignment".into()),
                    };
                    (local, value)
                }
                Step::Call(local, id, site, args) => {
                    let dest = self.local_ty(local);
                    let mut inputs = Vec::new();
                    for arg in args {
                        inputs.push(self.eval_operand(arg, &env)?);
                    }
                    let value = if self.erase_cursor_regions(dest) == self.erase_cursor_regions(cursor)
                        && self.lower.inherent_slice_method(id, &["iter_mut"])
                    {
                        let [base] = inputs.as_slice() else {
                            return Err("enumerate cursor input".into());
                        };
                        if !matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice()) {
                            return Err("enumerate slice cursor input".into());
                        }
                        let MirShape::Tuple(parts) = &base.shape else {
                            return Err("enumerate slice cursor storage".into());
                        };
                        let [view, len] = parts.as_slice() else {
                            return Err("enumerate slice cursor view".into());
                        };
                        if !matches!(view.shape, MirShape::MutSliceAddress { projection: Some(_), .. })
                            || len.ty != tcx.types.u64
                        {
                            return Err("enumerate slice cursor projection".into());
                        }
                        cursors.insert(local);
                        MirValue { text: base.text.clone(), ty: dest, shape: base.shape.clone() }
                    } else if self.erase_cursor_regions(dest) == self.erase_cursor_regions(cursor) {
                        let [base] = inputs.as_slice() else {
                            return Err("enumerate cursor input".into());
                        };
                        let (method, types) = self.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(self.lower, method, types, self.depth + 1)?;
                        let value = nested.chunk_source(base.clone(), setup, chunk_cursor)?;
                        cursors.insert(local);
                        value
                    } else if matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                        && inputs.len() == 1
                    {
                        let (method, types) = self.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(self.lower, method, types, self.depth + 1)?;
                        nested.chunk_source(inputs[0].clone(), setup, chunk_cursor)?
                    } else if dest.is_integral()
                        && inputs.iter().all(|v| v.ty.is_integral())
                    {
                        let value = self.machine_call(id, site, inputs, dest)?;
                        let name = self.lower.chunk_local("baEnumerateScalar");
                        setup.push(format!("let {name}: {} = {}", self.lower.ty(dest)?, value.text));
                        self.value(name, dest)
                    } else {
                        return Err(format!("enumerate dependency {}", tcx.def_path_str(id)));
                    };
                    (local, value)
                }
            };
            env.insert(local, value);
        }
        let result = env.remove(&mir::RETURN_PLACE).ok_or("enumerate result")?;
        let MirShape::Tuple(values) = result.shape else {
            return Err("enumerate storage".into());
        };
        Ok(values)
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

    // The factory can register a view before the rest of the proof fails.
    // Only publish requirements for projections that actually lower.
    fn with_projection_witnesses<T>(
        &mut self,
        prove: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let witnesses = self.program.types.witness_declarations.borrow().clone();
        let method_witnesses = self.method_witnesses.len();
        let result = prove(self);
        if result.is_err() {
            *self.program.types.witness_declarations.borrow_mut() = witnesses;
            self.method_witnesses.truncate(method_witnesses);
        }
        result
    }

    // Keep the same view used by a fused loop alive across a function
    // boundary. The conversion runs once before returning the descriptor.
    pub(in crate::lower) fn owned_prefix_place(
        &mut self,
        arg: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Code {
        let function = &self.program.functions[&self.key];
        let lender = self.check.type_dependent_def_id(arg.hir_id).ok_or("missing slice method")?;
        let E::MethodCall(_, base, [], _) = arg.kind else { return Err("missing prefix owner".into()) };
        let place = self.expr(base)?;
        let args = self.check.node_args(arg.hir_id);
        let mut factory = MirInline::chunk_body(self, lender, args, 0)?;
        let slice = factory.local_ty(mir::RETURN_PLACE);
        let owner = factory.local_ty(mir::Local::from_usize(1));
        let mut input = factory.value(place, owner);
        input.shape = MirShape::MutablePlace;
        let value = factory.chunk_source(input, setup, slice)?;
        let MirShape::MutSliceAddress { element, start, end, setup: None, projection: None, .. } =
            value.shape else { return Err("unproven mutable prefix".into()) };
        if start != "0u64" || !function.field_slice.as_ref().is_some_and(|v| v.element == element) {
            return Err("unproven prefix element".into());
        }
        Ok(format!("{}[{start}..{end}]", value.text))
    }

    pub(crate) fn projected_slice_body(&mut self, args: ty::GenericArgsRef<'tcx>) -> Code {
        self.projected_slice_value(self.id, args)
    }

    pub(in crate::lower) fn projected_cursor_value(
        &mut self,
        lender: DefId,
        fields: &'tcx [hir::ExprField<'tcx>],
        ty: Ty<'tcx>,
    ) -> Code {
        let function = &self.program.functions[&self.key];
        let view = function.field_slice.as_ref().ok_or("missing cursor lender")?;
        let def = ty.ty_adt_def().ok_or("missing projected cursor record")?;
        let name = format!("BaProjected_{}", self.program.types.name(def.did())?);
        let mut declarations = Vec::new();
        let mut entries = Vec::new();
        for field in fields {
            let field_name = ident(field.ident);
            let (field_ty, value) = if view.chunk_holder(field.expr.hir_id) {
                let E::MethodCall(_, receiver, [], _) = field.expr.kind else {
                    return Err("missing projected chunk receiver".into());
                };
                let key = Key { id: lender, ..self.key };
                if key.args.is_none() {
                    self.propagation_edges.borrow_mut().push((key, view.args));
                }
                let at = Some((field.expr.hir_id, field.expr.span));
                let call = self.invoke_instantiated(key, &[receiver], None, Some(view.args), None, at)?;
                // Reborrow the complete channel range at the return site. Blood
                // cannot transfer a view by moving the intermediate aggregate.
                let ty::Adt(_, args) = *ty.kind() else {
                    return Err("missing projected cursor arguments".into());
                };
                let channel = self.ty(view.element)?;
                let target = self.ty(args.type_at(1))?;
                let value = block(&[
                    format!("let baChunks = {call}"),
                    format!("BaProjectedChunks<{channel}, {target}> {{ \
                        data: BaSliceProjection<{channel}, {target}> {{ \
                            data: baChunks.data.data[..], len: baChunks.data.len, tag: .None }}, \
                        width: baChunks.width, front: baChunks.front, back: baChunks.back }}"),
                ]);
                ("BaProjectedChunks<T, P>".to_string(), value)
            } else if field.expr.hir_id == view.borrow {
                let slice = self.projected_slice_value(lender, view.args)?;
                ("(BaSliceProjection<T, P>, u64)".to_string(), format!("({slice}, 0u64)"))
            } else {
                (self.ty(self.check.expr_ty_adjusted(field.expr))?, self.value(field.expr)?)
            };
            declarations.push(format!("{field_name}: {field_ty}"));
            entries.push(format!("{field_name}: {value}"));
        }
        self.program.types.witness_declarations.borrow_mut().insert(name.clone(),
            format!("pub struct {name}<T, P> {{ {} }}", declarations.join(", ")));
        Ok(format!("{} {{ {} }}", function.output, entries.join(", ")))
    }

    pub(in crate::lower) fn projected_slice_value(&mut self, lender_id: DefId, args: ty::GenericArgsRef<'tcx>) -> Code {
        self.with_projection_witnesses(|lower| {
            let function = &lower.program.functions[&lower.key];
            let mut lines = Vec::new();
            let mut factory = MirInline::chunk_body(lower, lender_id, args, 0)?;
            let slice = factory.local_ty(mir::RETURN_PLACE);
            let owner = factory.local_ty(mir::Local::from_usize(1));
            let mut input = factory.value(function.params[0].0.clone(), owner);
            input.shape = MirShape::MutablePlace;
            let projection = factory.chunk_source(input, &mut lines, slice)?;
            let MirShape::Tuple(parts) = projection.shape else {
                return Err("projected slice storage".into());
            };
            let [base, len] = parts.as_slice() else {
                return Err("projected slice length".into());
            };
            let MirShape::MutSliceAddress { element, start, end, projection: Some(_), setup: None, .. } =
                &base.shape else {
                return Err("projected slice provenance".into());
            };
            let lender = function.field_slice.as_ref().ok_or("missing field slice")?;
            if start != "0u64" || *element != lender.element
                || factory.normalize_ty(base.ty.peel_refs()) != factory.normalize_ty(slice.peel_refs())
            {
                return Err("projected slice type".into());
            }
            lower.program.types.witness_declarations.borrow_mut().insert(
                "BaSliceProjection".into(),
                "pub struct BaSliceProjection<T, P> { data: [T], len: u64, tag: Option<P> }".into(),
            );
            let ty::Slice(target) = *slice.peel_refs().kind() else {
                return Err("projected slice target".into());
            };
            lines.push(format!("BaSliceProjection<{}, {}> {{ data: {}[{start}..{end}], len: {}, tag: .None }}",
                lower.ty(*element)?, lower.ty(target)?, base.text, len.text));
            Ok(block(&lines))
        })
    }

    // Copy does not imply a trivial Clone::clone_from. The provider must
    // update the live destination (including writes before a panic). Only
    // the final element gets the original value by plain assignment.
    pub(in crate::lower) fn fill_projected_slice(
        &mut self,
        source: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        self.with_projection_witnesses(|lower| lower.fill_projected_slice_inner(source, target, value))
    }

    fn fill_projected_slice_inner(
        &mut self,
        source: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Err("projected fill source".into());
        };
        if !matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
            || !matches!(*self.check.expr_ty_adjusted(owner).kind(), ty::Ref(_, base, hir::Mutability::Mut)
                if base == self.check.expr_ty(owner).peel_refs())
            || !matches!(*self.check.expr_ty(source).kind(), ty::Ref(_, slice, hir::Mutability::Mut)
                if matches!(*slice.kind(), ty::Slice(t) if t == target))
            || self.check.expr_ty(value) != target
            || !self.check.expr_adjustments(value).is_empty()
        {
            return Err("projected fill receiver or value".into());
        }
        let id = self.check.type_dependent_def_id(source.hir_id).ok_or("projected fill factory")?;
        let (method, site) = self.resolved(id, self.check.node_args(source.hir_id));
        if track_caller(self.tcx, id) || track_caller(self.tcx, method) {
            return Err("tracked projected fill factory".into());
        }
        let mut lines = Vec::new();
        let receiver = self.exclusive_place(owner, &mut lines)?.ok_or("projected fill owner")?;
        let slice = self.check.expr_ty(source);
        let mut factory = MirInline::chunk_body(self, method, site, 0)?;
        let mut input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let projection = factory.chunk_source(input, &mut lines, slice)?;
        // A resolved conversion may simply return its input prefix. The
        // selected MIR must preserve the address and the scalar element.
        if let MirShape::MutSliceAddress {
            element, start, end, projection: None, setup: None, ..
        } = &projection.shape
            && *element == target
            && !target.has_non_region_param()
            && factory.normalize_ty(projection.ty.peel_refs()) == factory.normalize_ty(slice.peel_refs())
        {
            let held = self.chunk_local("baFillValue");
            let at = self.chunk_local("baFillAt");
            let data = projection.text;
            lines.push(format!("let {held}: {} = {}", self.ty(target)?, self.expr(value)?));
            lines.push(format!("for {at} in {start}..{end} {{ {data}[{at}] = {held} }}"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        let MirShape::Tuple(parts) = projection.shape else {
            return Err("projected fill storage".into());
        };
        let [base, len] = parts.as_slice() else {
            return Err("projected fill length".into());
        };
        let MirShape::MutSliceAddress { element, start, end, projection: Some(view), setup: None, .. } =
            &base.shape else {
            return Err("projected fill provenance".into());
        };
        if factory.normalize_ty(base.ty.peel_refs()) != factory.normalize_ty(slice.peel_refs()) {
            return Err("projected fill element".into());
        }
        let clone = format!("BaCloneFrom_{view}");
        let args = self.tcx.mk_args(&[target.into(), (*element).into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern(&clone), args));
        self.program.types.witness_declarations.borrow_mut().insert(
            clone.clone(),
            format!("pub trait {clone}<T> {{
    fn clone_from(mut data: [T], start: u64, end: u64, at: u64, value: Self) -> ()
}}"),
        );
        let held = self.chunk_local("baFillValue");
        let at = self.chunk_local("baFillAt");
        let data = &base.text;
        let count = &len.text;
        lines.push(format!("let {held}: {} = {}", self.ty(target)?, self.expr(value)?));
        lines.push(format!("if {count} > 0u64 {{
    for {at} in 0u64..({count} - 1u64) {{
        {clone}.clone_from(mut {data}, {start}, {end}, {at}, {held})
    }}
    {view}.put(mut {data}, {start}, {end}, {count} - 1u64, move {held})
}}"));
        lines.push("()".into());
        Ok(block(&lines))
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
        let ty::Adt(def, args) = *iterator.kind() else {
            return false;
        };
        if !def.is_struct() || def.has_dtor(self.tcx) {
            return false;
        }
        let fields = &def.non_enum_variant().fields;
        let shape = match fields.len() {
            1 => true,
            4 => {
                let mut cursors = 0;
                let mut scalar_ty = None;
                let mut scalars = 0;
                for field in fields {
                    let field_ty = field.ty(self.tcx, args).skip_normalization();
                    if matches!(field_ty.kind(), ty::Adt(cursor_def, _) if cursor_def.is_struct() && !cursor_def.has_dtor(self.tcx)) {
                        cursors += 1;
                    } else if matches!(field_ty.kind(), ty::Int(_) | ty::Uint(_)) && !wide_int(field_ty) {
                        if scalar_ty.is_none() {
                            scalar_ty = Some(field_ty);
                        }
                        if scalar_ty == Some(field_ty) {
                            scalars += 1;
                        }
                    }
                }
                cursors == 1 && scalars == 3
            }
            _ => false,
        };
        shape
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
        self.with_projection_witnesses(|lower| lower.mutable_projected_for_each_inner(source, callback))
    }

    fn mutable_projection_assignment_rhs(
        &mut self,
        assignment: &'tcx Expr<'tcx>,
        pixel_key: hir::HirId,
    ) -> Result<&'tcx Expr<'tcx>, String> {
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
            captured: bool,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for UsesLocal<'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                // walk_expr skips nested bodies. A nested callback can
                // write the real pixel before the outer assignment traps.
                if let E::Closure(inner) = e.kind {
                    self.captured |= self.tcx.closure_captures(inner.def_id).iter()
                        .any(|capture| capture.get_root_variable() == self.key);
                }
                if let E::Path(hir::QPath::Resolved(_, path)) = e.kind
                    && path.res == Res::Local(self.key)
                {
                    self.uses.push(e.hir_id);
                }
                hir::intravisit::walk_expr(self, e);
            }
        }
        let mut uses = UsesLocal {
            tcx: self.tcx,
            key: pixel_key,
            uses: Vec::new(),
            captured: false,
        };
        hir::intravisit::Visitor::visit_expr(&mut uses, rhs);
        if uses.captured {
            return Err("mutable projection captured by nested callback".into());
        }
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
                                E::Field(base, _) | E::Index(base, ..) if base.hir_id == owner => {
                                    return Err("mutable projection subplace in rhs".into());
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

        Ok(rhs)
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
            || def.has_dtor(tcx)
            || !matches!(def.non_enum_variant().fields.len(), 1 | 4)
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
        let mut tuple_callback = false;
        let (pixel_key, target) = match param.pat.kind {
            PatKind::Binding(_, key, _, None) => {
                let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(param.pat).kind() else {
                    return Ok(None);
                };
                (key, target)
            }
            PatKind::Tuple([x_pat, y_pat, pixel_pat], _) => {
                tuple_callback = true;
                for coordinate in [x_pat, y_pat] {
                    if !matches!(coordinate.kind, PatKind::Binding(_, _, _, None))
                        || !matches!(self.check.pat_ty(coordinate).kind(), ty::Int(_) | ty::Uint(_))
                        || wide_int(self.check.pat_ty(coordinate))
                    {
                        return Ok(None);
                    }
                }
                let PatKind::Binding(_, key, _, None) = pixel_pat.kind else {
                    return Ok(None);
                };
                let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(pixel_pat).kind() else {
                    return Ok(None);
                };
                (key, target)
            }
            _ => return Ok(None),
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
        let _rhs = self.mutable_projection_assignment_rhs(assignment, pixel_key)?;

        if def.non_enum_variant().fields.len() == 4 {
            if !tuple_callback {
                return Err("enumerated mutable projection callback".into());
            }
            return self
                .mutable_enumerated_projected_for_each(source, closure, param.pat, target)
                .map(Some);
        }
        if tuple_callback {
            return Err("mutable projection callback tuple".into());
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


    // Mutable row-major enumerated cursor. The outer grid proof fixes the
    // coordinate roles and transition, while the inner mutable chunk proof
    // fixes conversion order. A consuming scan performs one last coordinate
    // transition in the final `next` after all element iterations.
    fn enumerated_mutable_projection(
        &mut self,
        source: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
    ) -> Result<EnumeratedMutableProjection, String> {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Err("enumerated mutable projection method".into());
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("enumerated mutable projection iterator".into());
        };
        if def.non_enum_variant().fields.len() != 4 {
            return Err("enumerated mutable projection fields".into());
        }
        let mut cursor_field = None;
        let mut scalar_fields = Vec::new();
        let mut scalar_ty = None;
        for (index, field) in def.non_enum_variant().fields.iter_enumerated() {
            let field_ty = field.ty(tcx, args).skip_normalization();
            let opaque_cursor = matches!(field_ty.kind(), ty::Adt(cursor_def, _)
                if cursor_def.is_struct() && !cursor_def.has_dtor(tcx));
            if opaque_cursor {
                if cursor_field.replace(index.as_usize()).is_some() {
                    return Err("enumerated mutable cursor count".into());
                }
            } else if field_ty.is_integral() && !wide_int(field_ty) {
                if let Some(previous) = scalar_ty {
                    if previous != field_ty {
                        return Err("enumerated mutable scalar types".into());
                    }
                } else {
                    scalar_ty = Some(field_ty);
                }
                scalar_fields.push(index.as_usize());
            } else {
                return Err("enumerated mutable field".into());
            }
        }
        let Some(cursor_field) = cursor_field else {
            return Err("enumerated mutable cursor missing".into());
        };
        let Some(coordinate_ty) = scalar_ty else {
            return Err("enumerated mutable scalar missing".into());
        };
        if scalar_fields.len() != 3 {
            return Err("enumerated mutable scalar count".into());
        }
        let cursor_ty = def.non_enum_variant().fields[rustc_abi::FieldIdx::from_usize(cursor_field)]
            .ty(tcx, args)
            .skip_normalization();
        let ty::Adt(cursor_def, cursor_args) = *cursor_ty.kind() else {
            return Err("enumerated mutable cursor type".into());
        };
        let cursor_is_chunk = cursor_def.non_enum_variant().fields.len() == 1;
        let inner_cursor = if cursor_is_chunk {
            cursor_def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
                .ty(tcx, cursor_args)
                .skip_normalization()
        } else {
            cursor_ty
        };
        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("enumerated mutable projection factory")?;
        let (factory_method, site) = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        let mut factory = MirInline::chunk_body(self, factory_method, site, 0)?;
        let cursor_ty = factory.normalize_ty(cursor_ty);
        let inner_cursor = factory.normalize_ty(inner_cursor);
        let outer_ty = factory.normalize_ty(iterator);
        let mut input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let mut setup = Vec::new();
        let values = factory.enumerate_source(input, &mut setup, cursor_ty, inner_cursor, outer_ty)?;
        let Some(cursor_value) = values.get(cursor_field) else {
            return Err("enumerated mutable cursor value".into());
        };
        let MirShape::Tuple(parts) = &cursor_value.shape else {
            return Err("enumerated mutable cursor storage".into());
        };
        let mut direct_slice = false;
        let (backing, start_base, end_base, width, slice_witness, slice_len) = if cursor_is_chunk {
            let [base, _] = parts.as_slice() else {
                return Err("enumerated mutable chunks".into());
            };
            let provenance = match &base.shape {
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
                _ => return Err("enumerated mutable projection provenance".into()),
            };
            (provenance.0, provenance.1, provenance.2, cursor_value.text.clone(), None, None)
        } else {
            let [base, len] = parts.as_slice() else {
                return Err("enumerated mutable slice cursor".into());
            };
            let ty::Ref(_, slice_ty, hir::Mutability::Mut) = *base.ty.kind() else {
                return Err("enumerated mutable slice type".into());
            };
            let ty::Slice(view_target) = *slice_ty.kind() else {
                return Err("enumerated mutable slice element".into());
            };
            if factory.normalize_ty(view_target) != factory.normalize_ty(target) {
                return Err("enumerated mutable projection target mismatch".into());
            }
            let MirShape::MutSliceAddress { start, end, projection: Some(witness), setup: view_setup, .. } =
                &base.shape else {
                return Err("enumerated mutable projection provenance".into());
            };
            if let Some(view_setup) = view_setup {
                setup.push(view_setup.clone());
            }
            direct_slice = true;
            (
                base.text.clone(),
                start.clone(),
                end.clone(),
                String::new(),
                Some(witness.clone()),
                Some(len.text.clone()),
            )
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (next_impl, next_site) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
        let mut outer_next = MirInline::chunk_body(self, next_impl, next_site, 0)?;
        let roles = outer_next.grid_roles(cursor_field, &scalar_fields)?;
        let witness = if let Some(witness) = slice_witness {
            witness
        } else {
            let (inner_impl, inner_site) = self.resolved(next, tcx.mk_args(&[cursor_ty.into()]));
            let mut inner_next = MirInline::chunk_body(self, inner_impl, inner_site, 0)?;
            let (witness, witness_target) = inner_next.mutable_chunk_item(inner_cursor)?;
            if witness_target != target {
                return Err("enumerated mutable projection target mismatch".into());
            }
            witness
        };

        let coordinate_type = self.ty(coordinate_ty)?;
        let x_state = self.chunk_local("baMutGridX");
        let y_state = self.chunk_local("baMutGridY");
        let width_state = self.chunk_local("baMutGridWidth");
        for (name, field) in [
            (x_state.as_str(), roles.x),
            (y_state.as_str(), roles.y),
            (width_state.as_str(), roles.width),
        ] {
            let Some(initial) = values.get(field) else {
                return Err("enumerated mutable initial state".into());
            };
            if initial.ty != coordinate_ty {
                return Err("enumerated mutable initial type".into());
            }
            setup.push(format!("let {name}: {coordinate_type} = {}", initial.text));
        }
        let target_ty = self.ty(target)?;
        let total = self.chunk_local("baMutProjectionLen");
        let ordinal = self.chunk_local("baMutProjectionAt");
        let start = self.chunk_local("baMutProjectionStart");
        let end = self.chunk_local("baMutProjectionEnd");
        let current = self.chunk_local("baMutProjectionCurrent");
        let x_value = self.chunk_local("baMutGridXValue");
        let y_value = self.chunk_local("baMutGridYValue");
        let width = width;
        if direct_slice {
            let len = slice_len.ok_or("enumerated mutable slice length")?;
            setup.push(format!("let {total}: u64 = {len}"));
        } else {
            setup.push(format!("let {total}: u64 = (({end_base}) - ({start_base})) / {width}"));
        }
        Ok(EnumeratedMutableProjection {
            setup,
            backing,
            start_base,
            end_base,
            width,
            witness,
            target_ty,
            coordinate_type,
            x_state,
            y_state,
            width_state,
            total,
            ordinal,
            start,
            end,
            current,
            x_value,
            y_value,
            direct_slice,
        })
    }

    fn enumerated_mutable_projection_code(
        projection: EnumeratedMutableProjection,
        actions: Vec<String>,
    ) -> String {
        let EnumeratedMutableProjection {
            mut setup,
            backing,
            start_base,
            end_base,
            width,
            witness,
            target_ty,
            coordinate_type,
            x_state,
            y_state,
            width_state,
            total,
            ordinal,
            start,
            end,
            current,
            x_value,
            y_value,
            direct_slice,
        } = projection;
        let zero = format!("0{coordinate_type}");
        let one = format!("1{coordinate_type}");
        let add_base = if start_base == "0u64" {
            format!("{ordinal} * {width}")
        } else {
            format!("({start_base}) + {ordinal} * {width}")
        };
        let mut lines = vec![
            format!("if {x_state} >= {width_state} {{\n{x_state} = {zero}\n{y_state} = {y_state} + {one}\n}}"),
            format!("let {x_value}: {coordinate_type} = {x_state}"),
            format!("let {y_value}: {coordinate_type} = {y_state}"),
            format!("{x_state} = {x_state} + {one}"),
        ];
        if direct_slice {
            lines.push(format!("let {start}: u64 = {start_base}"));
            lines.push(format!("let {end}: u64 = {end_base}"));
        } else {
            lines.push(format!("let {start}: u64 = {add_base}"));
            lines.push(format!("let {end}: u64 = {start} + {width}"));
        }
        if direct_slice {
            lines.push(format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end}, {ordinal})"));
        } else {
            lines.push(format!("{witness}.prepare(mut {backing}, {start}, {end}, Option<{target_ty}>.None)"));
            lines.push(format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end})"));
        }
        lines.extend(actions);
        if direct_slice {
            lines.push(format!("{witness}.put(mut {backing}, {start}, {end}, {ordinal}, move {current})"));
        } else {
            lines.push(format!("{witness}.put(mut {backing}, {start}, {end}, move {current})"));
        }
        let body = block(&lines);
        setup.push(format!("for {ordinal} in 0u64..{total} {body}"));
        setup.push(format!(
            "if {x_state} >= {width_state} {{\n{x_state} = {zero}\n{y_state} = {y_state} + {one}\n}}\n{x_state} = {x_state} + {one}"
        ));
        block(&setup)
    }

    fn mutable_enumerated_projected_for_each(
        &mut self,
        source: &'tcx Expr<'tcx>,
        closure: &'tcx hir::Closure<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        target: Ty<'tcx>,
    ) -> Result<String, String> {
        let mut projection = self.enumerated_mutable_projection(source, target)?;
        let x_value = projection.x_value.clone();
        let y_value = projection.y_value.clone();
        let current = projection.current.clone();
        let PatKind::Tuple([x_pat, y_pat, pixel_pat], _) = pattern.kind else {
            return Err("enumerated mutable projection tuple".into());
        };
        let mut callback_setup = Vec::new();
        let callback_code = self.inline_iterator_closure(
            closure,
            [
                (x_pat, x_value.as_str()),
                (y_pat, y_value.as_str()),
                (pixel_pat, current.as_str()),
            ],
            &mut callback_setup,
        )?;
        projection.setup.extend(callback_setup);
        Ok(Self::enumerated_mutable_projection_code(projection, vec![callback_code]))
    }


    fn into_iter_identity_conversion(
        &self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
    ) -> bool {
        if self.check.expr_ty(head) != self.check.expr_ty(source) {
            return false;
        }
        let E::Call(fun, [_]) = head.kind else {
            return false;
        };
        let method = if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() {
            Some(id)
        } else if let E::Path(path) = fun.kind {
            self.check.qpath_res(&path, fun.hir_id).opt_def_id()
        } else {
            None
        };
        method.is_some_and(|id| self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter))
    }

    // Fuse two adjacent single-use bindings with the loop. Their initializers
    // run in source order before the first read, even for an empty zip.
    pub(in crate::lower) fn bound_projected_zip(
        &mut self, block: &'tcx hir::Block<'tcx>, index: usize, first: &'tcx hir::LetStmt<'tcx>
    ) -> Result<Option<String>, String> {
        let Some(left) = first.init else { return Ok(None) };
        let E::MethodCall(_, factory, [], _) = left.kind else { return Ok(None) };
        if !self.check.type_dependent_def_id(left.hir_id)
            .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
            || !self.check.type_dependent_def_id(factory.hir_id)
                .and_then(|id| self.program.functions.get(&Key::original(id)))
                .and_then(|f| f.field_slice.as_ref()).is_some_and(|view| view.projected())
        {
            return Ok(None);
        }
        let Some(StmtKind::Let(second)) = block.stmts.get(index + 1).map(|s| s.kind) else { return Ok(None) };
        let Some(StmtKind::Expr(loop_expr) | StmtKind::Semi(loop_expr)) =
            block.stmts.get(index + 2).map(|s| s.kind) else { return Ok(None) };
        let Some(source) = second.init else { return Ok(None) };
        let PatKind::Binding(hir::BindingMode::NONE, iter_id, _, None) = first.pat.kind else { return Ok(None) };
        let PatKind::Binding(hir::BindingMode::NONE, slice_id, _, None) = second.pat.kind else { return Ok(None) };
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) = crate::program::strip_trivial_hir(loop_expr).kind
            else { return Ok(None) };
        let E::Call(_, [zip]) = head.kind else { return Ok(None) };
        let E::MethodCall(_, dest, [right], _) = zip.kind else { return Ok(None) };
        let E::MethodCall(_, src, [], _) = right.kind else { return Ok(None) };
        if first.els.is_some() || second.els.is_some()
            || !self.single_local_use(block, iter_id) || !self.single_local_use(block, slice_id)
            || !self.into_iter_identity_conversion(head, zip) || !self.iterator_method(zip, "zip")
            || self.expr_local(dest) != Some(iter_id) || self.expr_local(src) != Some(slice_id)
            || !self.check.expr_adjustments(dest).is_empty()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(src))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(factory))
            || !self.check.expr_adjustments(source).is_empty()
            || !self.check.type_dependent_def_id(right.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
        {
            return Err("zip sites".into());
        }
        let E::Loop(b, None, LoopSource::ForLoop, _) = outer.body.kind else { return Ok(None) };
        let (_, arm) = Self::for_loop_step(b)?;
        let PatKind::Struct(_, [field], _) = arm.pat.kind else { return Ok(None) };
        self.with_projection_witnesses(|lower| lower.projected_zip(factory, source, field.pat, arm.body)).map(Some)
    }

    // Zip a projected mutable slice of a local owner with a shared snapshot.
    // A single call consuming the two bindings for one iteration cannot
    // retain either loan. Write the updated value back before advancing.
    fn projected_zip(
        &mut self,
        factory_expr: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = factory_expr.kind else {
            return Err("projected zip owner".into());
        };
        let PatKind::Tuple([left, right], _) = pattern.kind else {
            return Err("projected zip pair".into());
        };
        let (PatKind::Binding(hir::BindingMode::NONE, to, _, None),
             PatKind::Binding(hir::BindingMode::NONE, from, _, None)) = (left.kind, right.kind)
        else {
            return Err("projected zip bindings".into());
        };
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(left).kind() else {
            return Err("projected zip destination".into());
        };
        let ty::Ref(_, item, hir::Mutability::Not) = *self.check.pat_ty(right).kind() else {
            return Err("projected zip input".into());
        };
        let mut action = crate::program::strip_trivial_hir(body);
        if let E::Block(block, None) = action.kind
            && block.expr.is_none()
            && let [stmt] = block.stmts
            && let StmtKind::Semi(expr) = stmt.kind
        {
            action = expr;
        }
        let E::MethodCall(_, dest, args, _) = action.kind else {
            return Err("projected zip update".into());
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
        let builtin = |expr| self.check.expr_adjustments(expr).iter().all(|adj|
            matches!(adj.kind, Adjust::Borrow(_) | Adjust::Deref(DerefAdjustKind::Builtin)));
        let copied = match args {
            [arg] if self.expr_local(arg) == Some(from) && builtin(arg)
                && self.check.expr_ty_adjusted(arg) == self.check.pat_ty(right) => None,
            [identity, capture] => {
                let (E::Closure(first), E::Closure(second)) = (identity.kind, capture.kind)
                    else { return Err("zip closures".into()) };
                if !self.tcx.closure_captures(first.def_id).is_empty()
                    || !matches!(self.tcx.closure_captures(second.def_id), [capture]
                        if capture.get_root_variable() == from)
                {
                    return Err("unexpected zip captures".into());
                }
                let a = self.tcx.hir_body(first.body);
                let b = self.tcx.hir_body(second.body);
                let [p] = a.params else { return Err("identity arity".into()) };
                let PatKind::Binding(hir::BindingMode::NONE, x, _, None) = p.pat.kind else { return Err("identity param".into()) };
                let E::Unary(hir::UnOp::Deref, input) = b.value.kind else { return Err("capture value".into()) };
                if self.expr_local(a.value) != Some(x) || self.expr_local(input) != Some(from)
                    || !self.check.expr_adjustments(a.value).is_empty()
                    || self.check.pat_ty(p.pat) != item
                    || !matches!(b.params, [param] if matches!(param.pat.kind, PatKind::Wild))
                    || !self.check.expr_adjustments(input).is_empty()
                    || !self.check.expr_adjustments(b.value).is_empty()
                    || self.check.type_dependent_def_id(b.value.hir_id).is_some()
                    || self.check.expr_ty(b.value) != item || self.check.expr_ty(a.value) != item
                {
                    return Err("zip capture".into());
                }
                Some((second.def_id.to_def_id(), b.value.hir_id))
            }
            _ => return Err("zip args".into()),
        };
        if self.expr_local(dest) != Some(to)
            || !self.check.expr_ty(action).is_unit()
            || !builtin(dest) || !builtin(owner)
            || !matches!(*self.check.expr_ty_adjusted(dest).kind(),
                ty::Ref(_, t, hir::Mutability::Mut) if t == target)
            || !self.tcx.type_is_copy_modulo_regions(env, item)
            || self.expr_local(owner).is_none() || !self.check.expr_ty(owner).peel_refs().is_adt()
            || !matches!(*self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, t, hir::Mutability::Mut) if t == self.check.expr_ty(owner).peel_refs())
            || !matches!(*self.check.expr_ty(source).kind(),
                ty::Ref(_, ty, hir::Mutability::Not) if matches!(*ty.kind(), ty::Slice(t) if t == item))
        {
            return Err("projected zip argument types".into());
        }
        let method = self.check.type_dependent_def_id(factory_expr.hir_id).ok_or("zip factory")?;
        let site = self.check.node_args(factory_expr.hir_id);
        let slice = self.check.expr_ty(factory_expr);
        let lender = self.program.functions[&Key::original(method)].field_slice.as_ref()
            .ok_or("zip field loan")?;
        let storage = self.program.types.vec_element(site.type_at(lender.container))
            .ok_or("zip requires Vec storage")?;
        if track_caller(self.tcx, method)
            || (self.key.args.is_none() && !matches!(target.kind(), ty::Param(_)))
            || !matches!(*slice.peel_refs().kind(), ty::Slice(t) if t == target)
        {
            return Err("projected zip factory".into());
        }
        let mut lines = Vec::new();
        let place = self.exclusive_place(owner, &mut lines)?.ok_or("zip destination place")?;
        let mut factory = MirInline::chunk_body(self, method, site, 0)?;
        let mut input = factory.value(place, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let projection = factory.chunk_source(input, &mut lines, slice)?;
        let MirShape::Tuple(parts) = projection.shape else {
            return Err("projected zip storage".into());
        };
        let [base, len] = parts.as_slice() else { return Err("projected zip bounds".into()) };
        let MirShape::MutSliceAddress { element, start, end, projection: Some(view), setup: None, .. } =
            &base.shape else { return Err("projected zip provenance".into()) };
        if *element != storage
            || factory.normalize_ty(base.ty.peel_refs()) != factory.normalize_ty(slice.peel_refs())
        {
            return Err("projected zip target".into());
        }
        let begin = self.calls.len();
        let reader = self.check.type_dependent_def_id(source.hir_id).ok_or("zip snapshot method")?;
        let values = if copied.is_some() {
            let E::MethodCall(_, receiver, [], _) = source.kind else { return Err("zip read".into()) };
            if !reader.is_local() || self.expr_local(receiver).is_none()
                || self.expr_local(receiver) == self.expr_local(owner)
                || !matches!(self.check.expr_ty(receiver).kind(), ty::Ref(_, _, hir::Mutability::Not))
                || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            {
                return Err("zip requires independent shared owner".into());
            }
            if self.key.is_original() {
                self.inline_local_value(reader, self.check.node_args(source.hir_id), &[receiver])?
            } else {
                self.expr(source)?
            }
        } else { self.expr(source)? };
        if copied.is_none() && !self.calls[begin..].iter().any(|call| call.target.id == reader
            && self.program.functions[&call.target].snapshot_borrows)
        {
            return Err("projected zip requires a snapshot".into());
        }
        let data = &base.text;
        let count = &len.text;
        let at = self.chunk_local("baZipAt");
        let held = self.chunk_local("baZipSource");
        let current = self.chunk_local("baZipValue");
        let limit = self.chunk_local("baZipLimit");
        lines.push(format!("let {held} = {values}"));
        lines.push(format!("let {limit} = if {count} < {held}.len() {{ {count} }} else {{ {held}.len() }}"));
        let (read, write) = if self.key.args.is_some() {
            let layout = crate::lower::transparent::transparent_array(self.tcx, target)
                .filter(|layout| layout.element == *element)
                .ok_or("projected zip layout")?;
            let width = layout.width;
            let column = format!("({start} + {at} * {width}u64)");
            let get = self.transparent_array_value(layout, format!("{data}[{column}..{column} + {width}u64]"))?;
            let field = ident(layout.field);
            let write = (0..width).map(|i| format!("{data}[{column} + {i}u64] = {current}.{field}[{i}]"))
                .collect::<Vec<_>>().join("\n");
            (get, write)
        } else {
            (format!("{view}.get({data}, {start}, {end}, {at})"),
             format!("{view}.put(mut {data}, {start}, {end}, {at}, move {current})"))
        };
        self.bindings.insert(to, current.clone());
        self.bindings.insert(from, format!("{held}[{at}]"));
        let mut steps = vec![format!("let {current}: {} = {read}", self.ty(target)?)];
        // Only the verified dereference is replaced. The rest of the update
        // still goes through ordinary method resolution and closure lowering.
        if let Some((closure, site)) = copied {
            let copy = self.chunk_local("baZipShared");
            steps.push(format!("let {copy}: {} = {held}[{at}]", self.ty(item)?));
            self.copied_capture = Some(closure);
            self.expr_substitutions.insert(site, copy);
        }
        let update = self.expr(action);
        if let Some((_, site)) = copied {
            self.copied_capture = None;
            self.expr_substitutions.remove(&site);
        }
        self.bindings.remove(&to);
        self.bindings.remove(&from);
        steps.push(update?);
        steps.push(write);
        lines.push(format!("for {at} in 0u64..{limit} {}", block(&steps)));
        Ok(block(&lines))
    }

    // A `for` loop has no terminal `for_each` call whose default can be
    // resolved. It is accepted only when rustc selected the standard identity
    // IntoIterator conversion and the loop body is exactly the same final
    // assignment shape as the proven callback. Break/continue/return would
    // observe the absent writeback, so they remain unsupported.
    pub(in crate::lower) fn mutable_projected_for_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self.into_iter_identity_conversion(head, source) {
            return Ok(None);
        }
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let E::MethodCall(_, factory, [], _) = left.kind
            && let E::MethodCall(_, snapshot, [], _) = right.kind
            && self.check.type_dependent_def_id(left.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
            && self.check.type_dependent_def_id(right.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
            && let Some(id) = self.check.type_dependent_def_id(factory.hir_id)
            && self.program.functions.get(&Key::original(id))
                .and_then(|f| f.field_slice.as_ref()).is_some_and(|view| view.projected())
        {
            return self.with_projection_witnesses(|lower|
                lower.projected_zip(factory, snapshot, pattern, body)).map(Some);
        }
        if !self.mutable_projection_source_applicable(source) {
            return Ok(None);
        }
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, _) = *iterator.kind() else {
            return Ok(None);
        };
        if def.non_enum_variant().fields.len() != 4 {
            return Ok(None);
        }
        self.with_projection_witnesses(|lower| lower.mutable_projected_for_loop_inner(source, pattern, body))
            .map(Some)
    }

    fn mutable_projected_for_loop_inner(
        &mut self,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<String, String> {
        struct LoopControl {
            found: bool,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for LoopControl {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if matches!(e.kind, E::Break(..) | E::Continue(..) | E::Ret(..)) {
                    self.found = true;
                }
                hir::intravisit::walk_expr(self, e);
            }
        }
        let mut control = LoopControl { found: false };
        hir::intravisit::Visitor::visit_expr(&mut control, body);
        if control.found {
            return Err("mutable projection loop control".into());
        }

        let PatKind::Tuple([x_pat, y_pat, pixel_pat], _) = pattern.kind else {
            return Err("enumerated mutable projection tuple".into());
        };
        for coordinate in [x_pat, y_pat] {
            if !matches!(coordinate.kind, PatKind::Binding(_, _, _, None))
                || !matches!(self.check.pat_ty(coordinate).kind(), ty::Int(_) | ty::Uint(_))
                || wide_int(self.check.pat_ty(coordinate))
            {
                return Err("enumerated mutable projection coordinate".into());
            }
        }
        let PatKind::Binding(_, pixel_key, _, None) = pixel_pat.kind else {
            return Err("enumerated mutable projection pixel".into());
        };
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(pixel_pat).kind() else {
            return Err("enumerated mutable projection pixel type".into());
        };
        let mut tail = body;
        while let E::DropTemps(inner) | E::Use(inner, _) = tail.kind {
            tail = inner;
        }
        let assignment = if let E::Block(hir_block, _) = tail.kind {
            if hir_block.stmts.len() == 1 && hir_block.expr.is_none() {
                let (StmtKind::Expr(e) | StmtKind::Semi(e)) = hir_block.stmts[0].kind else {
                    return Err("mutable projection loop body".into());
                };
                e
            } else if hir_block.stmts.is_empty()
                && let Some(expr) = hir_block.expr
            {
                expr
            } else {
                return Err("mutable projection loop body".into());
            }
        } else {
            tail
        };
        let rhs = self.mutable_projection_assignment_rhs(assignment, pixel_key)?;
        let projection = self.enumerated_mutable_projection(source, target)?;

        let mut keys = Vec::new();
        for part in [x_pat, y_pat, pixel_pat] {
            if let PatKind::Binding(_, key, _, None) = part.kind {
                keys.push(key);
            }
        }
        let previous: Vec<_> = keys
            .iter()
            .map(|key| (*key, self.bindings.get(key).cloned()))
            .collect();
        let x_value = projection.x_value.clone();
        let y_value = projection.y_value.clone();
        let current = projection.current.clone();
        let mut actions_result: Result<Vec<String>, String> = Ok(Vec::new());
        for (part, value) in [
            (x_pat, x_value.as_str()),
            (y_pat, y_value.as_str()),
            (pixel_pat, current.as_str()),
        ] {
            if actions_result.is_ok()
                && let Err(error) = self.bind_pattern(
                    part,
                    value,
                    actions_result.as_mut().expect("projection actions"),
                )
            {
                actions_result = Err(error);
            }
        }
        if actions_result.is_ok() {
            match self.expr(rhs) {
                Ok(text) => {
                    let actions = actions_result.as_mut().expect("projection actions");
                    actions.push(format!("{current} = {text}"));
                }
                Err(error) => actions_result = Err(error),
            }
        }
        for (key, binding) in previous {
            if let Some(binding) = binding {
                self.bindings.insert(key, binding);
            } else {
                self.bindings.remove(&key);
            }
        }
        let actions = actions_result?;
        Ok(Self::enumerated_mutable_projection_code(projection, actions))
    }


    pub(in crate::lower) fn enumerated_chunk_candidate(&self, source: &'tcx Expr<'tcx>) -> bool {
        if !matches!(source.kind, E::MethodCall(..)) {
            return false;
        }
        let ty::Adt(def, args) = self.check.expr_ty(source).kind() else {
            return false;
        };
        if !def.is_struct() || def.did().is_local() || def.non_enum_variant().fields.len() != 4 {
            return false;
        }
        let mut cursors = 0;
        let mut scalars = 0;
        for field in &def.non_enum_variant().fields {
            let field_ty = field.ty(self.tcx, args).skip_normalization();
            if matches!(field_ty.kind(), ty::Adt(cursor, _)
                if cursor.is_struct()
                    && !cursor.did().is_local()
                    && cursor.non_enum_variant().fields.len() == 1)
            {
                cursors += 1;
            } else if field_ty.is_integral() && !wide_int(field_ty) {
                scalars += 1;
            }
        }
        cursors == 1 && scalars == 3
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
            // Zip termination can be caused by either side. The phantom final
            // coordinate pull is exact for a fully consumed row-major source,
            // but a zip may stop after a partial pull caused by the other
            // side; keep that composition conservative.
            if self.enumerated_chunk_candidate(left) || self.enumerated_chunk_candidate(right) {
                return Err("enumerate chunk zip".into());
            }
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

    fn enumerated_chunk_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Err("enumerate method".into());
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("enumerate iterator".into());
        };
        if !def.is_struct()
            || def.did().is_local()
            || def.has_dtor(tcx)
            || def.non_enum_variant().fields.len() != 4
            || !matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
            || self.check.expr_ty(owner).peel_refs()
                != self.check.expr_ty_adjusted(owner).peel_refs()
            || !matches!(
                self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        {
            return Err("enumerate iterator receiver".into());
        }
        let mut cursor_field = None;
        let mut scalar_fields = Vec::new();
        let mut scalar_ty = None;
        for (index, field) in def.non_enum_variant().fields.iter_enumerated() {
            let field_ty = field.ty(tcx, args).skip_normalization();
            let chunk_cursor = matches!(field_ty.kind(), ty::Adt(cursor_def, _)
                if cursor_def.is_struct()
                    && !cursor_def.did().is_local()
                    && !cursor_def.has_dtor(tcx)
                    && cursor_def.non_enum_variant().fields.len() == 1);
            if chunk_cursor {
                if cursor_field.replace(index.as_usize()).is_some() {
                    return Err("enumerate cursor count".into());
                }
            } else if field_ty.is_integral() && !wide_int(field_ty) {
                if let Some(previous) = scalar_ty {
                    if previous != field_ty {
                        return Err("enumerate scalar types".into());
                    }
                } else {
                    scalar_ty = Some(field_ty);
                }
                scalar_fields.push(index.as_usize());
            } else {
                return Err("enumerate field".into());
            }
        }
        let Some(cursor_field) = cursor_field else {
            return Err("enumerate cursor missing".into());
        };
        let Some(coordinate_ty) = scalar_ty else {
            return Err("enumerate scalar missing".into());
        };
        if scalar_fields.len() != 3 {
            return Err("enumerate scalar count".into());
        }
        let cursor_ty = def.non_enum_variant().fields[rustc_abi::FieldIdx::from_usize(cursor_field)]
            .ty(tcx, args)
            .skip_normalization();
        let ty::Adt(cursor_def, cursor_args) = *cursor_ty.kind() else {
            return Err("enumerate cursor type".into());
        };
        let inner_cursor = cursor_def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, cursor_args)
            .skip_normalization();
        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("enumerate factory")?;
        let (target, site) = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        let mut factory = MirInline::chunk_body(self, target, site, 0)?;
        let cursor_ty = factory.normalize_ty(cursor_ty);
        let inner_cursor = factory.normalize_ty(inner_cursor);
        let outer_ty = factory.normalize_ty(iterator);
        let input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        let values = factory.enumerate_source(input, setup, cursor_ty, inner_cursor, outer_ty)?;
        let Some(cursor_value) = values.get(cursor_field) else {
            return Err("enumerate cursor value".into());
        };
        let MirShape::Tuple(parts) = &cursor_value.shape else {
            return Err("enumerate cursor storage".into());
        };
        let [base, _] = parts.as_slice() else {
            return Err("enumerate chunk arguments".into());
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (target, site) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
        let mut body = MirInline::chunk_body(self, target, site, 0)?;
        let roles = body.grid_roles(cursor_field, &scalar_fields)?;
        let (target, site) = self.resolved(next, tcx.mk_args(&[cursor_ty.into()]));
        let chunk = self.chunk_local("baChunk");
        let mut inner = MirInline::chunk_body(self, target, site, 0)?;
        let mapped = inner.chunk_item(inner_cursor, &chunk)?;
        let coordinate_type = self.ty(coordinate_ty)?;
        let x_state = self.chunk_local("baGridX");
        let y_state = self.chunk_local("baGridY");
        let width_state = self.chunk_local("baGridWidth");
        for (name, field) in [(x_state.as_str(), roles.x), (y_state.as_str(), roles.y), (width_state.as_str(), roles.width)] {
            let Some(initial) = values.get(field) else {
                return Err("enumerate initial state".into());
            };
            if initial.ty != coordinate_ty {
                return Err("enumerate initial type".into());
            }
            setup.push(format!("let {name}: {coordinate_type} = {}", initial.text));
        }
        let zero = format!("0{coordinate_type}");
        let one = format!("1{coordinate_type}");
        let x_value = self.chunk_local("baGridXValue");
        let y_value = self.chunk_local("baGridYValue");
        let base = &base.text;
        let size = &cursor_value.text;
        let len = self.chunk_local("baGridLen");
        setup.push(format!("let {len}: u64 = (({base}).len() / {size})"));
        // A consuming iterator performs the coordinate transition once more
        // on the final `next` that observes the exhausted chunk cursor. Model
        // that call as a phantom driver iteration. It runs only when the
        // consumer did not break early, and it traps on coordinate overflow
        // before the loop would otherwise end.
        steps.push(format!(
            "if {item} >= {len} {{\nif {x_state} >= {width_state} {{\n{x_state} = {zero}\n{y_state} = {y_state} + {one}\n}}\n{x_state} = {x_state} + {one}\nbreak\n}}"
        ));
        steps.push(format!(
            "if {x_state} >= {width_state} {{\n{x_state} = {zero}\n{y_state} = {y_state} + {one}\n}}"
        ));
        steps.push(format!("let {x_value}: {coordinate_type} = {x_state}"));
        steps.push(format!("let {y_value}: {coordinate_type} = {y_state}"));
        steps.push(format!("{x_state} = {x_state} + {one}"));
        let start = format!("{item} * {size}");
        steps.push(format!("let {chunk} = ({base})[{start}..{start} + {size}]"));
        let mapped_name = self.chunk_local("baEnumeratedPixel");
        steps.push(format!("let {mapped_name} = {mapped}"));
        let tuple = self.chunk_local("baEnumeratedItem");
        steps.push(format!("let {tuple} = ({x_value}, {y_value}, {mapped_name})"));
        *item = tuple;
        Ok(format!("({len} + 1)"))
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
        if def.is_struct() && !def.did().is_local() && def.non_enum_variant().fields.len() == 4 {
            return self.enumerated_chunk_loop(source, setup, steps, item);
        }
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
