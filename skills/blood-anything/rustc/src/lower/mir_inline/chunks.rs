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

#[derive(Clone, Copy, PartialEq)]
enum GridRole {
    Grid,
    GridRef,
    Cursor,
    CursorRef,
    Item,
    Tag,
    Part(usize),
    Callback,
    Pair,
    Value,
}

struct GridFill<'tcx> {
    allocate: (DefId, ty::GenericArgsRef<'tcx>),
    enumerate: (DefId, ty::GenericArgsRef<'tcx>),
    iterator: Ty<'tcx>,
    target: Ty<'tcx>,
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
            fmt_piecewise: false,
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
        concrete: bool,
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
        self.chunk_source_with_layout(input, setup, cursor, self.lower.key.args.is_some())
    }

    fn chunk_source_with_layout(
        &mut self,
        input: MirValue<'tcx>,
        setup: &mut Vec<String>,
        cursor: Ty<'tcx>,
        concrete: bool,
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
                    let value = if dest == cursor && {
                        let parallel_chunks = self.lower.rayon_trait_method(id, "ParallelSlice", "par_chunks_exact");
                        self.lower.inherent_slice_method(id, &["chunks_exact"]) || parallel_chunks
                    }
                        && let [base, width] = inputs.as_slice()
                        && matches!(base.ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                        && width.ty == tcx.types.usize
                    {
                        cursors.insert(local);
                        let size = self.lower.chunk_local("baChunkWidth");
                        setup.push(format!("let {size}: u64 = {}", width.text));
                        setup.push(format!("assert {size} > 0"));
                        MirValue { text: size, ty: dest, shape: MirShape::Tuple(inputs) }
                    } else if dest == cursor && {
                        // rayon's parallel chunking of a mutable slice yields the
                        // same disjoint chunks in the same order as the
                        // sequential chunks_exact_mut; only the execution
                        // schedule differs, which the purity gate covers.
                        let parallel_chunks = self.lower.rayon_trait_method(id, "ParallelSliceMut", "par_chunks_exact_mut");
                        self.lower.inherent_slice_method(id, &["chunks_exact_mut"]) || parallel_chunks
                    }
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
                    } else if let Some(projected) = self.projected_mut_slice(id, site, &inputs, dest, setup, concrete)? {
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
                        nested.chunk_source_with_layout(base.clone(), setup, cursor, concrete)?
                    } else if let [base] = inputs.as_slice()
                        && matches!(dest.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                        && matches!(base.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                    {
                        let (method, types) = self.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(self.lower, method, types, self.depth + 1)?;
                        nested.chunk_source_with_layout(base.clone(), setup, cursor, concrete)?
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

    // A concrete transparent wrapper needs no witness: its conversion only
    // reinterprets one chunk, so reads and writes address the elements.
    fn transparent_chunk_item(&mut self, cursor: Ty<'tcx>, target: Ty<'tcx>) -> Result<Option<(String, u64)>, String> {
        let tcx = self.tcx();
        if target.has_non_region_param() {
            return Ok(None);
        }
        let Conversion { method, site, element, target: converted, output } = self.chunk_mapping(cursor)?;
        let Some(layout) = super::super::transparent::transparent_array(tcx, target)
            .filter(|layout| converted == target && layout.element == element)
            .filter(|layout| self.lower.program.types.is_copy(layout.wrapper))
        else {
            return Ok(None);
        };
        let align = self.mutable_element_alignment(element)?;
        let slice = Ty::new_mut_ref(tcx, tcx.lifetimes.re_erased, Ty::new_slice(tcx, element));
        let input = MirValue {
            text: "baChunkData".into(),
            ty: slice,
            shape: MirShape::MutSliceAddress {
                element,
                projection: None,
                align,
                start: "0u64".into(),
                end: format!("{}u64", layout.width),
                setup: None,
            },
        };
        let view = self.machine_call(method, site, vec![input], output)?;
        let whole = format!("((0u64), ((0u64 + {}u64)))\n}}", layout.width);
        if view.text != "baChunkData"
            || !matches!(&view.shape, MirShape::MutSliceAddress { element: item, projection: None, start, setup, .. }
                if *item == element && match setup {
                    Some(setup) => setup.ends_with(&whole),
                    None => start == "0u64",
                })
        {
            return Err("concrete chunk conversion".into());
        }
        Ok(Some((ident(layout.field), layout.width)))
    }

    fn mutable_chunk_item(&mut self, cursor: Ty<'tcx>) -> Result<(String, Ty<'tcx>), String> {
        let conversion = self.chunk_mapping(cursor)?;
        self.mutable_chunk_witness(conversion)
    }

    fn mutable_chunk_witness(&mut self, conversion: Conversion<'tcx>) -> Result<(String, Ty<'tcx>), String> {
        let Conversion { method, site, element, target, .. } = conversion;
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
    layout: Option<(String, u64)>,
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
    // Follow the only normal path: allocate, borrow, enumerate, then for each
    // item call the callback once on its coordinates and store the result.
    fn grid_fill(&mut self) -> Option<GridFill<'tcx>> {
        let tcx = self.tcx();
        let argument = mir::Local::from_usize;
        if self.body.arg_count != 3 {
            return None;
        }
        let mut roles = HashMap::<mir::Local, GridRole>::new();
        let mut allocate = None;
        let mut enumerate = None;
        let mut iterator = None;
        let mut target = None;
        let mut head = None;
        let mut stored = false;
        let mut finish = None;
        let mut bb = mir::START_BLOCK;
        for _ in 0..self.body.basic_blocks.len() * 2 {
            let role = |operand: &Operand<'tcx>, roles: &HashMap<mir::Local, GridRole>| {
                direct_local(operand).and_then(|local| roles.get(&local).copied())
            };
            let block = &self.body.basic_blocks[bb];
            for statement in &block.statements {
                let (place, value) = match &statement.kind {
                    StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => continue,
                    StatementKind::Assign(pair) => (pair.0, &pair.1),
                    _ => return None,
                };
                let Some(local) = place.as_local() else {
                    let Rvalue::Use(value, _) = value else {
                        return None;
                    };
                    if stored
                        || !matches!(place.projection.as_slice(), [PlaceElem::Deref])
                        || roles.get(&place.local) != Some(&GridRole::Part(2))
                        || role(value, &roles) != Some(GridRole::Value)
                    {
                        return None;
                    }
                    stored = true;
                    continue;
                };
                let next = match value {
                    Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, source) => {
                        let source = source.as_local()?;
                        if source == argument(3) {
                            GridRole::Callback
                        } else {
                            match roles.get(&source)? {
                                GridRole::Grid if enumerate.is_none() => GridRole::GridRef,
                                GridRole::Cursor => GridRole::CursorRef,
                                _ => return None,
                            }
                        }
                    }
                    Rvalue::Discriminant(source)
                        if roles.get(&source.as_local()?) == Some(&GridRole::Item) =>
                    {
                        GridRole::Tag
                    }
                    Rvalue::Aggregate(kind, operands) if matches!(**kind, mir::AggregateKind::Tuple) => {
                        let parts: Vec<_> = operands.iter().map(|operand| role(operand, &roles)).collect();
                        if parts != [Some(GridRole::Part(0)), Some(GridRole::Part(1))] {
                            return None;
                        }
                        GridRole::Pair
                    }
                    Rvalue::Use(Operand::Copy(source) | Operand::Move(source), _) => {
                        if let Some(source) = source.as_local() {
                            match roles.get(&source)? {
                                GridRole::Grid if local == mir::RETURN_PLACE && finish.is_some() => GridRole::Grid,
                                role @ (GridRole::Cursor | GridRole::Part(_) | GridRole::Value) => *role,
                                _ => return None,
                            }
                        } else {
                            let [PlaceElem::Downcast(_, variant), PlaceElem::Field(payload, _), PlaceElem::Field(part, _)] =
                                source.projection.as_slice()
                            else {
                                return None;
                            };
                            if roles.get(&source.local) != Some(&GridRole::Item)
                                || variant.as_usize() != 1
                                || payload.as_usize() != 0
                            {
                                return None;
                            }
                            GridRole::Part(part.as_usize())
                        }
                    }
                    _ => return None,
                };
                if self.assignments(local) != 1 {
                    return None;
                }
                if next == GridRole::Part(2) {
                    let ty::Ref(_, item, hir::Mutability::Mut) = *self.local_ty(local).kind() else {
                        return None;
                    };
                    target = Some(item);
                }
                roles.insert(local, next);
            }
            bb = match &block.terminator().kind {
                TerminatorKind::Goto { target } => *target,
                TerminatorKind::Drop { place, target, .. }
                    if place.as_local() == Some(argument(3)) && finish.is_some() =>
                {
                    *target
                }
                TerminatorKind::Return => {
                    if !stored || roles.get(&mir::RETURN_PLACE) != Some(&GridRole::Grid) {
                        return None;
                    }
                    return Some(GridFill {
                        allocate: allocate?,
                        enumerate: enumerate?,
                        iterator: iterator?,
                        target: target?,
                    });
                }
                TerminatorKind::SwitchInt { discr, targets } => {
                    if role(discr, &roles) != Some(GridRole::Tag) || finish.is_some() {
                        return None;
                    }
                    finish = Some(targets.target_for_value(0));
                    targets.target_for_value(1)
                }
                TerminatorKind::Call { func, args, destination, target: Some(next), .. } => {
                    let ty::FnDef(id, site) = *self.place_ty_of(func).kind() else {
                        return None;
                    };
                    let site = site.skip_binder();
                    let local = destination.as_local()?;
                    if self.assignments(local) != 1 {
                        return None;
                    }
                    let inputs: Vec<_> = args.iter().map(|arg| role(&arg.node, &roles)).collect();
                    let owner = tcx.trait_of_assoc(id);
                    let role = if allocate.is_none() {
                        if !matches!(args.as_ref(), [a, b]
                            if direct_local(&a.node) == Some(argument(1)) && direct_local(&b.node) == Some(argument(2)))
                            || self.assignments(argument(1)) + self.assignments(argument(2)) != 2
                            || self.local_ty(local) != self.local_ty(mir::RETURN_PLACE)
                        {
                            return None;
                        }
                        allocate = Some((id, site));
                        GridRole::Grid
                    } else if inputs == [Some(GridRole::GridRef)] && enumerate.is_none() && owner.is_none() {
                        enumerate = Some((id, site));
                        iterator = Some(self.local_ty(local));
                        GridRole::Cursor
                    } else if inputs == [Some(GridRole::Cursor)]
                        && owner.is_some_and(|owner| tcx.is_diagnostic_item(sym::IntoIterator, owner))
                        && !self.lower.resolved(id, site).0.is_local()
                        && tcx.crate_name(self.lower.resolved(id, site).0.krate).as_str() == "core"
                        && Some(self.local_ty(local)) == iterator
                    {
                        GridRole::Cursor
                    } else if inputs == [Some(GridRole::CursorRef)]
                        && tcx.is_lang_item(id, LangItem::IteratorNext)
                        && head.is_none()
                    {
                        head = Some(bb);
                        GridRole::Item
                    } else if inputs == [Some(GridRole::Callback), Some(GridRole::Pair)]
                        && owner.is_some_and(|owner| tcx.is_lang_item(owner, LangItem::FnMut))
                        && !roles.values().any(|role| *role == GridRole::Value)
                    {
                        GridRole::Value
                    } else {
                        return None;
                    };
                    roles.insert(local, role);
                    *next
                }
                _ => return None,
            };
            if Some(bb) == head {
                if !stored {
                    return None;
                }
                bb = finish?;
            }
        }
        None
    }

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


// Shape disjunction shared by the projection applicability check: exactly
// the requested field count with the cursor/scalar split the proof expects.
fn mutable_projection_shape<'b, 'tcx>(
    lower: &Lower<'b, 'tcx>,
    source: &'tcx Expr<'tcx>,
    expected: usize,
) -> bool {
    if expected != 2 {
        return false;
    }
    let E::MethodCall(_, owner, [], _) = source.kind else {
        return false;
    };
    let iterator = lower.check.expr_ty(source);
    let ty::Adt(def, args) = *iterator.kind() else {
        return false;
    };
    if !def.is_struct() || def.has_dtor(lower.tcx) {
        return false;
    }
    let fields = &def.non_enum_variant().fields;
    if fields.len() != expected {
        return false;
    }
    let mut cursors = 0;
    let mut scalars = 0;
    for field in fields {
        let field_ty = field.ty(lower.tcx, args).skip_normalization();
        if matches!(field_ty.kind(), ty::Adt(cursor_def, _) if cursor_def.is_struct() && !cursor_def.has_dtor(lower.tcx)) {
            cursors += 1;
        } else if matches!(field_ty.kind(), ty::Int(_) | ty::Uint(_)) && !wide_int(field_ty) {
            scalars += 1;
        }
    }
    cursors == 1 && scalars == 1
        && matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
        && lower.check.expr_ty(owner).peel_refs() == lower.check.expr_ty_adjusted(owner).peel_refs()
        && matches!(lower.check.expr_ty_adjusted(owner).kind(), ty::Ref(_, _, hir::Mutability::Mut))
}

fn direct_local(arg: &Operand<'_>) -> Option<mir::Local> {
    match arg {
        Operand::Move(place) | Operand::Copy(place) => place.as_local(),
        _ => None,
    }
}

impl<'b, 'tcx> Lower<'b, 'tcx> {
    // A concrete snapshot is the whole transparent array only if the
    // selected impl borrows its sole field and unsizes that same borrow.
    // Even a shorter slice has the same Rust signature, so inspect the MIR.
    pub(in crate::lower) fn component_array_snapshot(
        &mut self,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
    ) -> Code {
        let actual = site.type_at(0);
        let layout = super::super::transparent::transparent_array(self.tcx, actual)
            .ok_or("component layout")?;
        let (id, args) = self.resolved(method, site);
        if id == method || id.is_local() || track_caller(self.tcx, id) {
            return Err("unsupported component snapshot".into());
        }
        let machine = MirInline::chunk_body(self, id, args, 0)?;
        let steps = machine.steps()?;
        let [Step::Assign(array, Rvalue::Ref(_, mir::BorrowKind::Shared, place)),
            Step::Assign(result, Rvalue::Cast(
                mir::CastKind::PointerCoercion(ty::adjustment::PointerCoercion::Unsize, _),
                operand, _,
            ))] = steps.as_slice()
        else {
            return Err("nontrivial component snapshot".into());
        };
        if machine.body.arg_count != 1
            || place.local != mir::Local::from_usize(1)
            || !matches!(place.projection.as_slice(),
                [PlaceElem::Deref, PlaceElem::Field(index, _)] if index.as_usize() == 0)
            || direct_local(operand) != Some(*array)
            || *result != mir::RETURN_PLACE
            || !matches!(machine.local_ty(*result).kind(), ty::Ref(_, t, hir::Mutability::Not)
                if matches!(t.kind(), ty::Slice(e) if *e == layout.element))
        {
            return Err("unproven component array borrow".into());
        }
        let field = ident(layout.field);
        let items = (0..layout.width)
            .map(|i| format!("baValue.{field}[{i}]"))
            .collect::<Vec<_>>().join(", ");
        let wrapper = self.ty(actual)?;
        let element = self.ty(layout.element)?;
        Ok(format!("{{ (baValue: {wrapper}) -> Vec<{element}> => [{items}] }}"))
    }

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
                            data: baChunks.data.data, len: baChunks.data.len, tag: .None }}, \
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
            let data = if let Some(rest) = base.text.strip_prefix(&format!("({}).", function.params[0].0)) {
                format!("{}.{rest}", function.params[0].0)
            } else {
                base.text.clone()
            };
            lines.push(format!("BaSliceProjection<{}, {}> {{ data: {data}[{start}..{end}], len: {}, tag: .None }}",
                lower.ty(*element)?, lower.ty(target)?, len.text));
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
        self.with_projection_witnesses(|lower| lower.mutable_projected_for_each_inner(source, callback, None))
    }

    // Parallel pixel iteration yields the same items in the same indexed
    // order as the sequential projection; the purity gate runs before this
    // entry point. The conversion witness cannot come from a `next` method
    // because parallel iterators pull through drive/consumer instead, so the
    // for_each method identity is threaded down to analyze the drive bodies.
    pub(in crate::lower) fn mutable_projected_for_each_parallel(
        &mut self,
        source: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        method: DefId,
    ) -> Result<Option<String>, String> {
        // Parallel enumerated pixel iterators carry two fields (the pixel
        // cursor plus the row width) instead of one or four; every other
        // shape rule is shared with the sequential projection.
        let two_field_parallel = mutable_projection_shape(self, source, 2)
            && !self.mutable_projection_source_applicable(source);
        if !self.mutable_projection_source_applicable(source) && !two_field_parallel {
            return Ok(None);
        }
        self.with_projection_witnesses(|lower| {
            lower.mutable_projected_for_each_inner(source, callback, Some(method))
        })
    }

    // Find the chunk-to-pixel conversion inside the parallel iterator's own
    // drive methods: rayon iterators reborrow their chunks through a closure
    // like `|v| Pixel::from_slice_mut(v)`, and that closure body has exactly
    // the shape chunk_conversion proves for the sequential next.
    fn parallel_chunk_witness(
        &mut self,
        iterator: Ty<'tcx>,
        for_each_method: DefId,
    ) -> Result<(String, Ty<'tcx>), String> {
        let tcx = self.tcx;
        let Some(trait_id) = tcx.trait_of_assoc(for_each_method) else {
            return Err("parallel chunk conversion owner".into());
        };
        let mut last_error = "parallel chunk conversion".to_owned();
        let ty::Adt(iterator_def, _) = *iterator.kind() else {
            return Err("parallel chunk conversion iterator".into());
        };
        // The drive methods are generic over their consumer, so trait
        // resolution cannot instantiate them. Match the impl structurally
        // instead: the parallel iterator is a plain struct with exactly one
        // positive final impl of the pull trait in the crate graph.
        let mut methods = Vec::new();
        for imp in tcx.all_impls(trait_id) {
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                || !tcx.defaultness(imp).is_final()
            {
                continue;
            }
            let self_ty = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().self_ty();
            let matches_impl = matches!(self_ty.kind(), ty::Adt(def, _) if *def == iterator_def);
            if !matches_impl {
                continue;
            }
            for item in tcx.associated_items(imp).in_definition_order() {
                if matches!(item.name().as_str(), "drive" | "drive_unindexed")
                    && matches!(item.kind, ty::AssocKind::Fn { .. })
                {
                    methods.push((item.def_id, imp));
                }
            }
        }
        methods.sort_by_key(|(id, _)| id.index);
        methods.dedup();
        if methods.is_empty() {
            return Err("parallel chunk conversion impl".into());
        }
        for (target_method, imp) in methods {
            // Instantiate the impl parameters with the outer types by
            // positional unification against the impl self type, so the
            // conversion analysis observes the same pixel type as the
            // caller. Impl parameter indices are the prefix of the method's
            // flattened index space. Method-own generics (the consumer)
            // never reach the conversion closure; any well-formed type
            // serves there.
            let impl_self = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().self_ty();
            let mut subst: HashMap<u32, ty::GenericArg<'tcx>> = HashMap::new();
            fn unify<'tcx>(
                pattern: Ty<'tcx>,
                actual: Ty<'tcx>,
                out: &mut HashMap<u32, ty::GenericArg<'tcx>>,
            ) {
                match (pattern.kind(), actual.kind()) {
                    (ty::Param(param), _) => {
                        out.entry(param.index).or_insert_with(|| actual.into());
                    }
                    (ty::Adt(_, pa), ty::Adt(_, aa)) if pa.len() == aa.len() => {
                        for (p, a) in pa.iter().zip(aa.iter()) {
                            if let (Some(pt), Some(at)) = (p.as_type(), a.as_type()) {
                                unify(pt, at, out);
                            }
                        }
                    }
                    _ => {}
                }
            }
            unify(impl_self, iterator, &mut subst);
            // Impl parameter indices are the flattened prefix of the
            // method's index space, in the same order.
            let method_generics = tcx.generics_of(target_method);
            let impl_generics = tcx.generics_of(imp);
            let total = method_generics.parent_count + method_generics.own_params.len();
            let mut args: Vec<ty::GenericArg<'tcx>> = vec![iterator.into(); total];
            for (position, param) in impl_generics.own_params.iter().enumerate() {
                let value = match param.kind {
                    ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
                    ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. } => {
                        subst.get(&(param.index)).copied().unwrap_or_else(|| iterator.into())
                    }
                };
                args[position] = value;
            }
            for param in &method_generics.own_params {
                let value = match param.kind {
                    ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
                    _ => args[param.index as usize],
                };
                args[param.index as usize] = value;
            }
            let site = tcx.mk_args(&args);
            let Ok(body) = MirInline::chunk_body(self, target_method, site, 0) else {
                continue;
            };
            let mut closures = Vec::new();
            for block in body.body.basic_blocks.iter() {
                for statement in &block.statements {
                    if let StatementKind::Assign(pair) = &statement.kind {
                        match &pair.1 {
                            Rvalue::Aggregate(kind, _)
                                if let mir::AggregateKind::Closure(closure_def, closure_args) = **kind =>
                            {
                                closures.push((closure_def, closure_args));
                            }
                            Rvalue::Use(operand, _) => {
                                let ty = operand.ty(body.body, tcx);
                                if let ty::Closure(closure_def, closure_args) = *ty.kind() {
                                    closures.push((closure_def, closure_args));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if let mir::TerminatorKind::Call { args, .. } = &block.terminator().kind {
                    for arg in args {
                        let ty = arg.node.ty(body.body, tcx);
                        if let ty::Closure(closure_def, closure_args) = *ty.kind() {
                            closures.push((closure_def, closure_args));
                        }
                    }
                }
            }
            for (closure_def, closure_args) in closures {
                if !closure_args.as_closure().upvar_tys().is_empty() {
                    continue;
                }
                // Capture-free closure bodies refer to the parent method's
                // generic parameters in the parent's flattened index space,
                // so they instantiate with the method arguments, not the
                // closure's own upvar arguments.
                let Ok(mut closure_body) = MirInline::chunk_body(self, closure_def, site, 1) else {
                    continue;
                };
                let outcome = closure_body
                    .chunk_conversion()
                    .and_then(|conv| closure_body.mutable_chunk_witness(conv));
                match outcome {
                    Ok(pair) => return Ok(pair),
                    Err(error) => last_error = error,
                }
            }
        }
        Err(last_error)
    }

    // Read-side counterpart of parallel_chunk_witness: the conversion
    // closure inside the parallel drive is validated with the shared
    // convert_chunk proof (exactly one read conversion, no captures, no
    // effects) and rendered against the emitted chunk local.
    fn parallel_chunk_read_conversion(
        &mut self,
        iterator: Ty<'tcx>,
        adapt_method: DefId,
        chunk: &str,
    ) -> Result<String, String> {
        let tcx = self.tcx;
        let Some(trait_id) = tcx.trait_of_assoc(adapt_method) else {
            return Err("parallel read conversion owner".into());
        };
        let mut last_error = "parallel read conversion".to_owned();
        let ty::Adt(iterator_def, _) = *iterator.kind() else {
            return Err("parallel read conversion iterator".into());
        };
        let mut methods = Vec::new();
        for imp in tcx.all_impls(trait_id) {
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                || !tcx.defaultness(imp).is_final()
            {
                continue;
            }
            let self_ty = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().self_ty();
            if !matches!(self_ty.kind(), ty::Adt(def, _) if *def == iterator_def) {
                continue;
            }
            for item in tcx.associated_items(imp).in_definition_order() {
                if matches!(item.name().as_str(), "drive" | "drive_unindexed")
                    && matches!(item.kind, ty::AssocKind::Fn { .. })
                {
                    methods.push((item.def_id, imp));
                }
            }
        }
        methods.sort_by_key(|(id, _)| id.index);
        methods.dedup();
        if methods.is_empty() {
            return Err("parallel read conversion impl".into());
        }
        for (target_method, imp) in methods {
            let impl_self = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().self_ty();
            let mut subst: HashMap<u32, ty::GenericArg<'tcx>> = HashMap::new();
            fn unify<'tcx>(
                pattern: Ty<'tcx>,
                actual: Ty<'tcx>,
                out: &mut HashMap<u32, ty::GenericArg<'tcx>>,
            ) {
                match (pattern.kind(), actual.kind()) {
                    (ty::Param(param), _) => {
                        out.entry(param.index).or_insert_with(|| actual.into());
                    }
                    (ty::Adt(_, pa), ty::Adt(_, aa)) if pa.len() == aa.len() => {
                        for (p, a) in pa.iter().zip(aa.iter()) {
                            if let (Some(pt), Some(at)) = (p.as_type(), a.as_type()) {
                                unify(pt, at, out);
                            }
                        }
                    }
                    _ => {}
                }
            }
            unify(impl_self, iterator, &mut subst);
            let method_generics = tcx.generics_of(target_method);
            let impl_generics = tcx.generics_of(imp);
            let total = method_generics.parent_count + method_generics.own_params.len();
            let mut args: Vec<ty::GenericArg<'tcx>> = vec![iterator.into(); total];
            for (position, param) in impl_generics.own_params.iter().enumerate() {
                let value = match param.kind {
                    ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
                    ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. } => {
                        subst.get(&(param.index)).copied().unwrap_or_else(|| iterator.into())
                    }
                };
                args[position] = value;
            }
            for param in &method_generics.own_params {
                let value = match param.kind {
                    ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
                    _ => args[param.index as usize],
                };
                args[param.index as usize] = value;
            }
            let site = tcx.mk_args(&args);
            let Ok(body) = MirInline::chunk_body(self, target_method, site, 0) else {
                continue;
            };
            let mut closures = Vec::new();
            for block in body.body.basic_blocks.iter() {
                for statement in &block.statements {
                    if let StatementKind::Assign(pair) = &statement.kind {
                        match &pair.1 {
                            Rvalue::Aggregate(kind, _)
                                if let mir::AggregateKind::Closure(closure_def, closure_args) = **kind =>
                            {
                                closures.push((closure_def, closure_args));
                            }
                            Rvalue::Use(operand, _) => {
                                let ty = operand.ty(body.body, tcx);
                                if let ty::Closure(closure_def, closure_args) = *ty.kind() {
                                    closures.push((closure_def, closure_args));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if let mir::TerminatorKind::Call { args, .. } = &block.terminator().kind {
                    for arg in args {
                        let ty = arg.node.ty(body.body, tcx);
                        if let ty::Closure(closure_def, closure_args) = *ty.kind() {
                            closures.push((closure_def, closure_args));
                        }
                    }
                }
            }
            for (closure_def, closure_args) in closures {
                if !closure_args.as_closure().upvar_tys().is_empty() {
                    continue;
                }
                let Ok(mut closure_body) = MirInline::chunk_body(self, closure_def, site, 1) else {
                    continue;
                };
                match closure_body.convert_chunk(chunk) {
                    Ok(mapped) => return Ok(mapped),
                    Err(error) => last_error = error,
                }
            }
        }
        Err(last_error)
    }

    fn mutable_projection_assignment_rhs(
        &self,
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
        parallel_method: Option<DefId>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, _) = *iterator.kind() else {
            return Ok(None);
        };
        if !def.is_struct()
            || def.has_dtor(tcx)
            || !matches!(def.non_enum_variant().fields.len(), 1 | 2 | 4)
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
        if def.non_enum_variant().fields.len() == 2
            && let Some(method) = parallel_method
        {
            if !tuple_callback {
                return Err("parallel enumerated mutable projection callback".into());
            }
            return self
                .mutable_parallel_enumerated_for_each(source, closure, param.pat, target, method)
                .map(Some);
        }
        if tuple_callback {
            return Err("mutable projection callback tuple".into());
        }
        self.mutable_chunk_scan(source, target, param.pat, Some(closure), parallel_method, None)
    }

    fn mutable_chunk_scan(
        &mut self,
        source: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        callback: Option<&'tcx hir::Closure<'tcx>>,
        parallel_method: Option<DefId>,
        scan: Option<(hir::HirId, &'tcx Expr<'tcx>)>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, owner, [], _) = source.kind else { return Ok(None) };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else { return Ok(None) };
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
        let sequential = MirInline::chunk_body(self, next_impl, next_site, 0)
            .and_then(|mut next_body| next_body.mutable_chunk_item(cursor));
        let (witness, witness_target) = match sequential {
            Ok(pair) => pair,
            Err(error) => {
                let Some(method) = parallel_method else {
                    return Err(error);
                };
                self.parallel_chunk_witness(iterator, method)?
            }
        };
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
        let mut actions = Vec::new();
        let mut writeback = true;
        if let Some(closure) = callback {
            let code = self.inline_iterator_closure(closure, [(pattern, current.as_str())], &mut setup)?;
            actions.push(code);
        } else if let Some((head, body)) = scan {
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pattern.kind else {
                return Err("mutable chunk pattern".into());
            };
            let E::Block(b, None) = body.kind else { return Err("mutable chunk block".into()) };
            if !self.single_local_use(b, key) {
                return Err("mutable chunk escape".into());
            }
            // An early continue skips the only write. Evaluate all preceding
            // statements in the loop, including any stateful draws.
            if let Some(last) = b.stmts.last()
                && b.expr.is_none()
                && let StmtKind::Semi(assignment) = last.kind
                && matches!(assignment.kind, E::Assign(..))
            {
                self.mutable_projection_assignment_rhs(assignment, key)?;
                self.bind_pattern(pattern, &current, &mut actions)?;
                actions.push(self.loop_body(head, false, body)?);
            } else {
                // A nested mutable slice is a reborrow of the backing
                // store. Commit each channel before evaluating the next.
                writeback = false;
                let nested = match (b.stmts, b.expr) {
                    ([stmt], None) => match stmt.kind {
                        StmtKind::Expr(e) | StmtKind::Semi(e) => e,
                        _ => return Err("mutable chunk statement".into()),
                    },
                    ([], Some(e)) => e,
                    _ => return Err("mutable chunk operations".into()),
                };
                let nested = if let E::DropTemps(e) = nested.kind { e } else { nested };
                let E::Match(inner, [arm], MatchSource::ForLoopDesugar) = nested.kind else {
                    return Err("mutable chunk nested loop".into());
                };
                let E::Call(_, [slice]) = inner.kind else { return Err("mutable chunk slice".into()) };
                let E::MethodCall(_, pixel, [], _) = slice.kind else { return Err("mutable chunk projection".into()) };
                let E::Loop(loop_block, None, LoopSource::ForLoop, _) = arm.body.kind else { return Err("mutable chunk inner loop".into()) };
                let (_, some) = Self::for_loop_step(loop_block)?;
                let PatKind::Struct(_, [field], _) = some.pat.kind else { return Err("mutable chunk binding".into()) };
                let ty::Ref(_, sliced, hir::Mutability::Mut) = *self.check.expr_ty(slice).kind() else { return Err("mutable chunk slice type".into()) };
                let ty::Slice(element) = *sliced.kind() else { return Err("mutable chunk element".into()) };
                let project = self.check.type_dependent_def_id(slice.hir_id).ok_or("mutable chunk accessor")?;
                let owner = tcx.trait_of_assoc(project).ok_or("mutable chunk trait")?;
                let sig = tcx.fn_sig(project).instantiate_identity().skip_normalization().skip_binder();
                let Some((_, conversion)) = self.method_witnesses.iter().rev().find(|(name, _)| name.as_str() == witness) else {
                    return Err("mutable chunk witness".into());
                };
                if self.expr_local(pixel) != Some(key)
                    || self.check.expr_ty_adjusted(pixel).peel_refs() != target
                    || conversion.type_at(1) != element
                    || self.check.node_args(slice.hir_id).types().collect::<Vec<_>>() != [target]
                    || !self.trait_bound_proven(owner, target)
                    || !matches!(field.pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
                    || sig.safety().is_unsafe()
                    || !matches!((sig.inputs(), sig.output().kind()),
                        ([input], ty::Ref(out, t, hir::Mutability::Mut))
                        if t.is_slice() && !out.is_static() && matches!(input.kind(),
                            ty::Ref(region, t, hir::Mutability::Mut) if region == out && t.is_param(0)))
                {
                    return Err("unproven mutable chunk reborrow".into());
                }
                let view = format!("{witness}_{}_{}", trait_name(tcx, owner), ident(tcx.item_name(project)));
                self.method_witnesses.push((rustc_span::Symbol::intern(&view), *conversion));
                self.program.types.witness_declarations.borrow_mut().insert(view.clone(),
                    format!("pub trait {view}<T> {{
    fn reborrow(mut data: [T], range: (u64, u64), tag: Option<Self>) -> (u64, u64)
}}"));
                let bounds = self.chunk_local("baChunkRange");
                let item = self.chunk_local("baChannel");
                self.bind_pattern(field.pat, &item, &mut actions)?;
                let update = self.labeled(head, false, |this| this.loop_body(inner.hir_id, false, some.body))?;
                actions.push(format!("let {bounds}: (u64, u64) = {view}.reborrow(mut {backing}, ({start}, {end}), Option<{target_ty}>.None)"));
                let view = self.chunk_local("baChunkView");
                self.helper("baChunkMut");
                actions.push(format!("let {view} = baChunkMut(mut {backing}[{bounds}.0..{bounds}.1])"));
                actions.push(format!("for {item} in mut {view} {update}"));
            }
        }
        let add_base = if start_base == "0u64" {
            format!("{ordinal} * {width}")
        } else {
            format!("({start_base}) + {ordinal} * {width}")
        };
        let mut steps = vec![
            format!("let {start}: u64 = {add_base}"),
            format!("let {end}: u64 = {start} + {width}"),
            format!("{witness}.prepare(mut {backing}, {start}, {end}, Option<{target_ty}>.None)"),
        ];
        if writeback {
            steps.push(format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end})"));
            steps.extend(actions);
            steps.push(format!("{witness}.put(mut {backing}, {start}, {end}, move {current})"));
        } else {
            steps.extend(actions);
        }
        let body = block(&steps);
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
        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("enumerated mutable projection factory")?;
        let factory = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        self.mutable_grid_projection(self.check.expr_ty(source), factory, receiver, target)
    }

    fn mutable_grid_projection(
        &mut self,
        iterator: Ty<'tcx>,
        (factory_method, site): (DefId, ty::GenericArgsRef<'tcx>),
        receiver: String,
        target: Ty<'tcx>,
    ) -> Result<EnumeratedMutableProjection, String> {
        let tcx = self.tcx;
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
        let mut layout = None;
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
            let MirShape::MutSliceAddress { element, start, end, projection: Some(witness), setup: view_setup, .. } =
                &base.shape else {
                return Err("enumerated mutable projection provenance".into());
            };
            if let Some(view_setup) = view_setup {
                setup.push(view_setup.clone());
            }
            // chunk_source has already proved mutable_pack_width for a
            // specialized slice. Its items are transparent arrays, so use
            // the same per-lane writeback as a concrete chunk cursor.
            let width = if factory.lower.key.args.is_some() {
                let array = crate::lower::transparent::transparent_array(tcx, target)
                    .filter(|array| array.element == *element)
                    .ok_or("enumerated mutable slice layout")?;
                layout = Some((ident(array.field), array.width));
                format!("{}u64", array.width)
            } else {
                direct_slice = true;
                String::new()
            };
            (
                base.text.clone(),
                start.clone(),
                end.clone(),
                width,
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
        } else if let Some(found) = {
            let (inner_impl, inner_site) = self.resolved(next, tcx.mk_args(&[cursor_ty.into()]));
            MirInline::chunk_body(self, inner_impl, inner_site, 0)?.transparent_chunk_item(inner_cursor, target)?
        } {
            layout = Some(found);
            String::new()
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
        if let Some(len) = slice_len {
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
            layout,
        })
    }

    // An external constructor that allocates a grid from two dimensions and
    // fills every element from a callback on its coordinates. The callee MIR
    // proves the order of the allocation, the callback, and the writes.
    pub(in crate::lower) fn grid_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [width, height, callback] = args else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let side = self.check.expr_ty(width);
        if id.is_local()
            || !side.is_integral()
            || side != self.check.expr_ty(height)
            || !self.check.expr_ty(e).is_adt()
            || !tcx.is_mir_available(id)
        {
            return Ok(None);
        }
        let mut body = MirInline::chunk_body(self, id, site, 0)?;
        let Some(proof) = body.grid_fill() else {
            return Ok(None);
        };
        if self.check.expr_ty(callback).needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, self.id)) {
            return Err("grid constructor callback drop".into());
        }
        self.with_projection_witnesses(|lower| {
            let side_ty = lower.ty(side)?;
            let output = lower.check.expr_ty(e);
            let grid = lower.chunk_local("baGrid");
            let mut setup = Vec::new();
            let mut dimensions = Vec::new();
            for (name, arg) in [("baGridWidth", width), ("baGridHeight", height)] {
                let name = lower.chunk_local(name);
                setup.push(format!("let {name}: {side_ty} = {}", lower.expr(arg)?));
                dimensions.push(name);
            }
            let mut body = MirInline::chunk_body(lower, id, site, 0)?;
            let inputs = dimensions.iter().map(|name| body.value(name.clone(), side)).collect();
            let made = body.machine_call(proof.allocate.0, proof.allocate.1, inputs, output)?;
            if !matches!(made.shape, MirShape::Plain) {
                return Err("grid constructor allocation".into());
            }
            let made = made.text;
            let grid_ty = lower.ty(output)?;
            let mut projection = lower.mutable_grid_projection(
                proof.iterator,
                lower.resolved(proof.enumerate.0, proof.enumerate.1),
                grid.clone(),
                proof.target,
            )?;
            let (x, y) = (projection.x_value.clone(), projection.y_value.clone());
            let current = projection.current.clone();
            let value = lower.iterator_callback(callback, &[x.as_str(), y.as_str()], &mut setup)?;
            // The callback may name an element of a captured slice. Writing it
            // back keeps the value, so the Rust copy has to be stated.
            let copy = match proof.target.kind() {
                ty::Param(_) => ".clone()",
                _ => "",
            };
            setup.push(format!("let {grid}: {grid_ty} = {made}"));
            setup.append(&mut projection.setup);
            let fill = Self::enumerated_mutable_projection_code(projection, vec![format!("{current} = {value}{copy}")]);
            Ok(Some(block(&[setup.join("\n"), fill, grid])))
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
            layout,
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
        } else if let Some((field, count)) = &layout {
            lines.push(format!("assert {width} == {count}u64"));
            let items: Vec<_> = (0..*count).map(|at| format!("({backing})[{start} + {at}u64]")).collect();
            lines.push(format!("let {current}: {target_ty} = {target_ty} {{ {field}: [{}] }}", items.join(", ")));
        } else {
            lines.push(format!("{witness}.prepare(mut {backing}, {start}, {end}, Option<{target_ty}>.None)"));
            lines.push(format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end})"));
        }
        lines.extend(actions);
        if direct_slice {
            lines.push(format!("{witness}.put(mut {backing}, {start}, {end}, {ordinal}, move {current})"));
        } else if let Some((field, count)) = &layout {
            for at in 0..*count {
                lines.push(format!("{backing}[{start} + {at}u64] = {current}.{field}[{at}]"));
            }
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

    // Parallel vec extension through flat_map_iter. For an indexed parallel
    // pixel source par_extend preserves the iteration order, and a capture
    // disciplined closure makes the per-item work order invisible, so the
    // sequential emission is one valid schedule. The pixel read proof is the
    // same disjoint chunk projection as the sequential pixel loop.
    pub(in crate::lower) fn parallel_flat_extend(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::MethodCall(_, inner, [mapper], _) = source.kind else {
            return Err("parallel flat extend chain".into());
        };
        if !self.rayon_method(source, "flat_map_iter", "ParallelIterator") {
            return Err("parallel flat extend chain".into());
        }
        let E::MethodCall(_, owner, [], _) = inner.kind else {
            return Err("parallel flat extend source".into());
        };
        if !matches!(owner.kind, E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_))) {
            return Err("parallel flat extend owner".into());
        }
        let vec_ty = self.check.expr_ty_adjusted(receiver).peel_refs();
        let Some(element) = self.program.types.vec_element(vec_ty) else {
            return Err("parallel flat extend receiver".into());
        };
        let E::Path(ref vec_path) = receiver.kind else {
            return Err("parallel flat extend receiver".into());
        };
        if !matches!(self.check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
            return Err("parallel flat extend receiver".into());
        }
        let vec_place = self.path(receiver, vec_path)?;
        let blood_element = self.ty(element)?;

        let tcx = self.tcx;
        let iterator = self.check.expr_ty(inner);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("parallel flat extend iterator".into());
        };
        let field_count = def.non_enum_variant().fields.len();
        if !def.is_struct()
            || def.did().is_local()
            || def.has_dtor(tcx)
            || !matches!(field_count, 1 | 2)
        {
            return Err("parallel flat extend shape".into());
        }
        if field_count == 2 {
            return self.parallel_enumerated_flat_extend(inner, source, mapper, &vec_place, element, &blood_element);
        }
        let cursor = def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, args)
            .skip_normalization();
        let method = self
            .check
            .type_dependent_def_id(inner.hir_id)
            .ok_or("parallel flat extend factory")?;
        let (factory_method, site) = self.resolved(method, self.check.node_args(inner.hir_id));
        let image = self.expr(owner)?;
        let mut setup = Vec::new();
        let value = {
            let mut factory = MirInline::chunk_body(self, factory_method, site, 0)?;
            let cursor = factory.normalize_ty(cursor);
            let input = factory.value(image, factory.local_ty(mir::Local::from_usize(1)));
            factory.chunk_source(input, &mut setup, cursor)?
        };
        let MirShape::Tuple(values) = value.shape else {
            return Err("parallel flat extend storage".into());
        };
        let [base, _] = values.as_slice() else {
            return Err("parallel flat extend pair".into());
        };
        let backing = base.text.clone();
        let width = value.text.clone();

        let adapt_method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("parallel flat extend adapt")?;
        let chunk = self.chunk_local("baChunk");
        let pixel = self.chunk_local("baMappedPixel");
        let mapped = self.parallel_chunk_read_conversion(iterator, adapt_method, &chunk)?;

        let at = self.chunk_local("baFlatAt");
        let start = format!("{at} * {width}");
        let mut closure_setup = Vec::new();
        let body = self.iterator_callback(mapper, &[&pixel], &mut closure_setup)?;
        let flat = self.chunk_local("baFlatVec");
        let index = self.chunk_local("baFlatIndex");
        let mut loop_lines = vec![
            format!("let {chunk} = ({backing})[{start}..{start} + {width}]"),
            format!("let {pixel} = {mapped}"),
        ];
        loop_lines.extend(closure_setup);
        loop_lines.push(format!("let {flat}: Vec<{blood_element}> = {body}"));
        loop_lines.push(format!(
            "for {index} in 0..{flat}.len() {{ {vec_place}.push(move {flat}[{index}].clone()) }}"
        ));
        let loop_body = block(&loop_lines);
        setup.push(format!("for {at} in 0u64..(({backing}).len() / {width}) {loop_body}"));
        setup.push("()".to_owned());
        Ok(block(&setup))
    }

    // Enumerated read-side flat extension: the two-field parallel source
    // carries the row width instead of coordinate state; x/y derive from the
    // ordinal exactly as the sequential cursor transition in row-major order.
    fn parallel_enumerated_flat_extend(
        &mut self,
        inner: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        mapper: &'tcx Expr<'tcx>,
        vec_place: &str,
        element: Ty<'tcx>,
        blood_element: &str,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = inner.kind else {
            return Err("parallel enumerated flat source".into());
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(inner);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("parallel enumerated flat iterator".into());
        };
        let fields = &def.non_enum_variant().fields;
        let mut cursor_field = None;
        let mut scalar_field = None;
        for (index, field) in fields.iter_enumerated() {
            let field_ty = field.ty(tcx, args).skip_normalization();
            if matches!(field_ty.kind(), ty::Adt(cursor_def, _)
                if cursor_def.is_struct() && !cursor_def.has_dtor(tcx))
            {
                if cursor_field.replace(index.as_usize()).is_some() {
                    return Err("parallel enumerated flat cursor count".into());
                }
            } else if field_ty.is_integral() && !wide_int(field_ty) {
                if scalar_field.replace(index.as_usize()).is_some() {
                    return Err("parallel enumerated flat scalar count".into());
                }
            } else {
                return Err("parallel enumerated flat field".into());
            }
        }
        let Some(cursor_field) = cursor_field else {
            return Err("parallel enumerated flat cursor missing".into());
        };
        let Some(scalar_field) = scalar_field else {
            return Err("parallel enumerated flat scalar missing".into());
        };
        let coordinate_ty_pre = fields[rustc_abi::FieldIdx::from_usize(scalar_field)]
            .ty(tcx, args)
            .skip_normalization();
        let pixel_iterator = fields[rustc_abi::FieldIdx::from_usize(cursor_field)]
            .ty(tcx, args)
            .skip_normalization();
        let ty::Adt(pixel_def, pixel_args) = *pixel_iterator.kind() else {
            return Err("parallel enumerated flat pixel iterator".into());
        };
        if pixel_def.non_enum_variant().fields.len() != 1 {
            return Err("parallel enumerated flat pixel fields".into());
        }
        let chunk_cursor = pixel_def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, pixel_args)
            .skip_normalization();

        let method = self
            .check
            .type_dependent_def_id(inner.hir_id)
            .ok_or("parallel enumerated flat factory")?;
        let (factory_method, site) = self.resolved(method, self.check.node_args(inner.hir_id));
        let receiver_image = self.expr(owner)?;
        let erase = |value: Ty<'tcx>| tcx.erase_and_anonymize_regions(value);
        let outer_ty = iterator;
        let mut setup = Vec::new();
        let mut pixel_value = None;
        let mut width_value = None;
        let result;
        let coordinate_ty;
        {
            let mut factory = MirInline::chunk_body(self, factory_method, site, 0)?;
            let pixel_iterator_n = factory.normalize_ty(pixel_iterator);
            let chunk_cursor_n = factory.normalize_ty(chunk_cursor);
            let coordinate_n = factory.normalize_ty(coordinate_ty_pre);
            let outer_n = factory.normalize_ty(outer_ty);
            let input = factory.value(receiver_image, factory.local_ty(mir::Local::from_usize(1)));
            let mut env = HashMap::from([(mir::Local::from_usize(1), input)]);
            for step in factory.steps()? {
                let (local, value) = match step {
                    Step::Assign(local, rv) => {
                        let dest = factory.local_ty(local);
                        let value = match rv {
                            Rvalue::Use(..)
                            | Rvalue::CopyForDeref(..)
                            | Rvalue::Ref(_, mir::BorrowKind::Shared, _)
                            | Rvalue::Cast(mir::CastKind::IntToInt, ..) => {
                                factory.eval_rvalue(rv, dest, &env)?
                            }
                            Rvalue::Aggregate(kind, operands)
                                if erase(dest) == erase(outer_n) && operands.len() == 2 =>
                            {
                                let mir::AggregateKind::Adt(..) = **kind else {
                                    return Err("parallel enumerated flat aggregate".into());
                                };
                                let mut values = Vec::new();
                                for operand in operands {
                                    values.push(factory.eval_operand(operand, &env)?);
                                }
                                MirValue { text: String::new(), ty: dest, shape: MirShape::Tuple(values) }
                            }
                            _ => return Err("parallel enumerated flat assignment".into()),
                        };
                        (local, value)
                    }
                    Step::Call(local, id, site, args) => {
                        let dest = factory.local_ty(local);
                        let mut inputs = Vec::new();
                        for arg in args {
                            inputs.push(factory.eval_operand(arg, &env)?);
                        }
                        let value = if erase(dest) == erase(pixel_iterator_n) {
                            if pixel_value.is_some() {
                                return Err("parallel enumerated flat cursor repeat".into());
                            }
                            let [base] = inputs.as_slice() else {
                                return Err("parallel enumerated flat cursor input".into());
                            };
                            let (method, types) = factory.lower.resolved(id, site);
                            let mut nested = MirInline::chunk_body(factory.lower, method, types, 1)?;
                            let value = nested.chunk_source(base.clone(), &mut setup, chunk_cursor_n)?;
                            pixel_value = Some(local);
                            value
                        } else if dest.is_integral() {
                            if width_value.is_some() {
                                return Err("parallel enumerated flat width repeat".into());
                            }
                            let value = factory.machine_call(id, site, inputs, dest)?;
                            let name = factory.lower.chunk_local("baEnumerateWidth");
                            setup.push(format!("let {name}: {} = {}", factory.lower.ty(dest)?, value.text));
                            width_value = Some(local);
                            factory.value(name, dest)
                        } else {
                            return Err("parallel enumerated flat dependency".into());
                        };
                        (local, value)
                    }
                };
                env.insert(local, value);
            }
            result = env.remove(&mir::RETURN_PLACE).ok_or("parallel enumerated flat result")?;
            coordinate_ty = coordinate_n;
        }
        let MirShape::Tuple(values) = result.shape else {
            return Err("parallel enumerated flat storage".into());
        };
        if values.len() != 2 {
            return Err("parallel enumerated flat storage fields".into());
        }
        if pixel_value.is_none() || width_value.is_none() {
            return Err("parallel enumerated flat missing".into());
        }
        let cursor_value = &values[cursor_field];
        let width_final = &values[scalar_field];
        let MirShape::Tuple(chunk_values) = cursor_value.shape.clone() else {
            return Err("parallel enumerated flat chunks".into());
        };
        let [base, _] = chunk_values.as_slice() else {
            return Err("parallel enumerated flat chunk pair".into());
        };
        let backing = base.text.clone();
        let width = cursor_value.text.clone();
        let width_pixels = width_final.text.clone();

        let adapt_method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("parallel enumerated flat adapt")?;
        let chunk = self.chunk_local("baChunk");
        let pixel = self.chunk_local("baMappedPixel");
        let mapped = self.parallel_chunk_read_conversion(pixel_iterator, adapt_method, &chunk)?;

        let coordinate_blood = self.ty(coordinate_ty)?;
        let at = self.chunk_local("baFlatAt");
        let x_value = self.chunk_local("baFlatX");
        let y_value = self.chunk_local("baFlatY");
        let width64 = self.chunk_local("baFlatWidth");
        let flat = self.chunk_local("baFlatVec");
        let index = self.chunk_local("baFlatIndex");
        let mut closure_setup = Vec::new();
        let hir::Node::Expr(closure_expr) = tcx.hir_node(mapper.hir_id) else {
            return Err("parallel enumerated flat closure".into());
        };
        let E::Closure(closure) = closure_expr.kind else {
            return Err("parallel enumerated flat closure".into());
        };
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else {
            return Err("parallel enumerated flat params".into());
        };
        let PatKind::Tuple([x_pat, y_pat, pixel_pat], _) = param.pat.kind else {
            return Err("parallel enumerated flat tuple".into());
        };
        let callback_code = self.inline_iterator_closure(
            closure,
            [
                (x_pat, x_value.as_str()),
                (y_pat, y_value.as_str()),
                (pixel_pat, pixel.as_str()),
            ],
            &mut closure_setup,
        )?;
        let width_cast = if coordinate_ty == tcx.types.u64 {
            width_pixels.clone()
        } else {
            format!("({width_pixels}).to_u64()")
        };
        let x_text = if coordinate_ty == tcx.types.u64 {
            format!("{at} % {width64}")
        } else {
            format!("({at} % {width64}).to_{coordinate_blood}()")
        };
        let y_text = if coordinate_ty == tcx.types.u64 {
            format!("{at} / {width64}")
        } else {
            format!("({at} / {width64}).to_{coordinate_blood}()")
        };
        let start = format!("{at} * {width}");
        let mut loop_lines = vec![
            format!("let {chunk} = ({backing})[{start}..{start} + {width}]"),
            format!("let {pixel} = {mapped}"),
            format!("let {x_value}: {coordinate_blood} = {x_text}"),
            format!("let {y_value}: {coordinate_blood} = {y_text}"),
        ];
        loop_lines.extend(closure_setup);
        loop_lines.push(format!("let {flat}: Vec<{blood_element}> = {callback_code}"));
        loop_lines.push(format!(
            "for {index} in 0..{flat}.len() {{ {vec_place}.push(move {flat}[{index}].clone()) }}"
        ));
        let loop_body = block(&loop_lines);
        setup.push(format!("let {width64}: u64 = {width_cast}"));
        setup.push(format!("for {at} in 0u64..(({backing}).len() / {width}) {loop_body}"));
        setup.push("()".to_owned());
        let _ = element;
        Ok(block(&setup))
    }

    // Parallel enumerated pixel iteration. The parallel struct carries no
    // coordinate state: each item computes x = ordinal % width and
    // y = ordinal / width from its own index. Row-major order makes that
    // arithmetic exactly the incremental coordinate transition of the
    // sequential cursor, and the pixel storage proof is the same disjoint
    // chunk projection as the non-enumerated parallel path.
    fn mutable_parallel_enumerated_for_each(
        &mut self,
        source: &'tcx Expr<'tcx>,
        closure: &'tcx hir::Closure<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        target: Ty<'tcx>,
        parallel_method: DefId,
    ) -> Result<String, String> {
        let E::MethodCall(_, owner, [], _) = source.kind else {
            return Err("parallel enumerated projection method".into());
        };
        let tcx = self.tcx;
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, args) = *iterator.kind() else {
            return Err("parallel enumerated projection iterator".into());
        };
        let fields = &def.non_enum_variant().fields;
        let mut cursor_field = None;
        let mut scalar_field = None;
        for (index, field) in fields.iter_enumerated() {
            let field_ty = field.ty(tcx, args).skip_normalization();
            if matches!(field_ty.kind(), ty::Adt(cursor_def, _)
                if cursor_def.is_struct() && !cursor_def.has_dtor(tcx))
            {
                if cursor_field.replace(index.as_usize()).is_some() {
                    return Err("parallel enumerated cursor count".into());
                }
            } else if field_ty.is_integral() && !wide_int(field_ty) {
                if scalar_field.replace(index.as_usize()).is_some() {
                    return Err("parallel enumerated scalar count".into());
                }
            } else {
                return Err("parallel enumerated field".into());
            }
        }
        let Some(cursor_field) = cursor_field else {
            return Err("parallel enumerated cursor missing".into());
        };
        let Some(scalar_field) = scalar_field else {
            return Err("parallel enumerated scalar missing".into());
        };
        let coordinate_ty = fields[rustc_abi::FieldIdx::from_usize(scalar_field)]
            .ty(tcx, args)
            .skip_normalization();
        let pixel_iterator = fields[rustc_abi::FieldIdx::from_usize(cursor_field)]
            .ty(tcx, args)
            .skip_normalization();
        let ty::Adt(pixel_def, pixel_args) = *pixel_iterator.kind() else {
            return Err("parallel enumerated pixel iterator".into());
        };
        if pixel_def.non_enum_variant().fields.len() != 1 {
            return Err("parallel enumerated pixel fields".into());
        }
        let chunk_cursor = pixel_def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
            .ty(tcx, pixel_args)
            .skip_normalization();

        let method = self
            .check
            .type_dependent_def_id(source.hir_id)
            .ok_or("parallel enumerated factory")?;
        let (factory_method, site) = self.resolved(method, self.check.node_args(source.hir_id));
        let receiver = self.expr(owner)?;
        let mut factory = MirInline::chunk_body(self, factory_method, site, 0)?;
        let pixel_iterator = factory.normalize_ty(pixel_iterator);
        let chunk_cursor = factory.normalize_ty(chunk_cursor);
        let coordinate_ty = factory.normalize_ty(coordinate_ty);
        let outer_ty = factory.normalize_ty(iterator);
        let mut input = factory.value(receiver, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let mut setup = Vec::new();

        // Walk the factory: exactly one nested pixel-iterator construction
        // and one integral width computation, fused in a two-field aggregate.
        let mut env = HashMap::from([(mir::Local::from_usize(1), input)]);
        let mut pixel_value = None;
        let mut width_value = None;
        let erase = |value: Ty<'tcx>| {
            tcx.erase_and_anonymize_regions(value)
        };
        for step in factory.steps()? {
            let (local, value) = match step {
                Step::Assign(local, rv) => {
                    let dest = factory.local_ty(local);
                    let value = match rv {
                        Rvalue::Use(..)
                        | Rvalue::CopyForDeref(..)
                        | Rvalue::Ref(_, mir::BorrowKind::Shared, _)
                        | Rvalue::Cast(mir::CastKind::IntToInt, ..) => {
                            factory.eval_rvalue(rv, dest, &env)?
                        }
                        Rvalue::Aggregate(kind, operands)
                            if erase(dest) == erase(outer_ty) && operands.len() == 2 =>
                        {
                            let mir::AggregateKind::Adt(..) = **kind else {
                                return Err("parallel enumerated aggregate".into());
                            };
                            let mut values = Vec::new();
                            for operand in operands {
                                values.push(factory.eval_operand(operand, &env)?);
                            }
                            MirValue { text: String::new(), ty: dest, shape: MirShape::Tuple(values) }
                        }
                        _ => return Err("parallel enumerated assignment".into()),
                    };
                    (local, value)
                }
                Step::Call(local, id, site, args) => {
                    let dest = factory.local_ty(local);
                    let mut inputs = Vec::new();
                    for arg in args {
                        inputs.push(factory.eval_operand(arg, &env)?);
                    }
                    let value = if erase(dest) == erase(pixel_iterator) {
                        if pixel_value.is_some() {
                            return Err("parallel enumerated cursor repeat".into());
                        }
                        let [base] = inputs.as_slice() else {
                            return Err("parallel enumerated cursor input".into());
                        };
                        let (method, types) = factory.lower.resolved(id, site);
                        let mut nested = MirInline::chunk_body(factory.lower, method, types, 1)?;
                        let value = nested.chunk_source(base.clone(), &mut setup, chunk_cursor)?;
                        pixel_value = Some(local);
                        value
                    } else if dest.is_integral() {
                        if width_value.is_some() {
                            return Err("parallel enumerated width repeat".into());
                        }
                        let value = factory.machine_call(id, site, inputs, dest)?;
                        let name = factory.lower.chunk_local("baEnumerateWidth");
                        setup.push(format!("let {name}: {} = {}", factory.lower.ty(dest)?, value.text));
                        width_value = Some(local);
                        factory.value(name, dest)
                    } else {
                        return Err("parallel enumerated dependency".into());
                    };
                    (local, value)
                }
            };
            env.insert(local, value);
        }
        let result = env.remove(&mir::RETURN_PLACE).ok_or("parallel enumerated result")?;
        let MirShape::Tuple(values) = result.shape else {
            return Err("parallel enumerated storage".into());
        };
        if values.len() != 2 {
            return Err("parallel enumerated storage fields".into());
        }
        let Some(pixel_local) = pixel_value else {
            return Err("parallel enumerated cursor missing".into());
        };
        let Some(width_local) = width_value else {
            return Err("parallel enumerated width missing".into());
        };
        let cursor_value = &values[cursor_field];
        let width_final = &values[scalar_field];
        let _ = (pixel_local, width_local);

        let MirShape::Tuple(chunk_values) = cursor_value.shape.clone() else {
            return Err("parallel enumerated chunks".into());
        };
        let [base, _] = chunk_values.as_slice() else {
            return Err("parallel enumerated chunk pair".into());
        };
        let width = cursor_value.text.clone();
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
            _ => return Err("parallel enumerated provenance".into()),
        };
        let width_pixels = width_final.text.clone();
        let (witness, witness_target) = self.parallel_chunk_witness(pixel_iterator, parallel_method)?;
        if witness_target != target {
            return Err("parallel enumerated target mismatch".into());
        }

        let target_ty = self.ty(target)?;
        let coordinate_blood = self.ty(coordinate_ty)?;
        let total = self.chunk_local("baMutProjectionLen");
        let ordinal = self.chunk_local("baMutProjectionAt");
        let start = self.chunk_local("baMutProjectionStart");
        let end = self.chunk_local("baMutProjectionEnd");
        let current = self.chunk_local("baMutProjectionCurrent");
        let x_value = self.chunk_local("baMutProjectionX");
        let y_value = self.chunk_local("baMutProjectionY");
        let width64 = self.chunk_local("baMutProjectionWidth");
        setup.push(format!("let {total}: u64 = (({end_base}) - ({start_base})) / {width}"));
        let mut callback_setup = Vec::new();
        let PatKind::Tuple([x_pat, y_pat, pixel_pat], _) = pattern.kind else {
            return Err("parallel enumerated tuple".into());
        };
        let callback_code = self.inline_iterator_closure(
            closure,
            [
                (x_pat, x_value.as_str()),
                (y_pat, y_value.as_str()),
                (pixel_pat, current.as_str()),
            ],
            &mut callback_setup,
        )?;
        setup.extend(callback_setup);
        let add_base = if start_base == "0u64" {
            format!("{ordinal} * {width}")
        } else {
            format!("({start_base}) + {ordinal} * {width}")
        };
        let width_cast = if coordinate_ty == tcx.types.u64 {
            width_pixels.clone()
        } else {
            format!("({width_pixels}).to_u64()")
        };
        let x_text = if coordinate_ty == tcx.types.u64 {
            format!("{ordinal} % {width64}")
        } else {
            format!("({ordinal} % {width64}).to_{coordinate_blood}()")
        };
        let y_text = if coordinate_ty == tcx.types.u64 {
            format!("{ordinal} / {width64}")
        } else {
            format!("({ordinal} / {width64}).to_{coordinate_blood}()")
        };
        let body = block(&[
            format!("let {start}: u64 = {add_base}"),
            format!("let {end}: u64 = {start} + {width}"),
            format!("{witness}.prepare(mut {backing}, {start}, {end}, Option<{target_ty}>.None)"),
            format!("let {current}: {target_ty} = {witness}.get({backing}, {start}, {end})"),
            format!("let {x_value}: {coordinate_blood} = {x_text}"),
            format!("let {y_value}: {coordinate_blood} = {y_text}"),
            callback_code,
            format!("{witness}.put(mut {backing}, {start}, {end}, move {current})"),
        ]);
        setup.push(format!("let {width64}: u64 = {width_cast}"));
        setup.push(format!("for {ordinal} in 0u64..{total} {body}"));
        Ok(block(&setup))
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
        self.with_projection_witnesses(|lower| lower.projected_zip(factory, source, field.pat, arm.body, false)).map(Some)
    }

    // Evaluate the lender once and keep its proven bounds, layout and
    // writeback together for both kinds of zip input.
    fn projected_zip_destination(
        &mut self,
        factory_expr: &'tcx Expr<'tcx>,
        owner: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        at: &str,
        current: &str,
        lines: &mut Vec<String>,
    ) -> Result<(String, String, String), String> {
        let method = self.check.type_dependent_def_id(factory_expr.hir_id).ok_or("zip factory")?;
        let site = self.check.node_args(factory_expr.hir_id);
        let slice = self.check.expr_ty(factory_expr);
        let lender = self.program.functions[&Key::original(method)].field_slice.as_ref()
            .ok_or("zip field loan")?;
        let storage = self.program.types.vec_element(site.type_at(lender.container))
            .ok_or("zip requires Vec storage")?;
        // The destination may be concrete even in a generic caller. Prove
        // its slice layout before writing the transparent fields directly.
        let concrete = self.key.args.is_some() || !target.has_non_region_param();
        if track_caller(self.tcx, method)
            || (!concrete && !matches!(target.kind(), ty::Param(_))
                && !self.projected_receiver(target))
            || !matches!(*slice.peel_refs().kind(), ty::Slice(t) if t == target)
        {
            return Err("projected zip factory".into());
        }
        let place = self.exclusive_place(owner, lines)?.ok_or("zip destination place")?;
        let mut factory = MirInline::chunk_body(self, method, site, 0)?;
        let mut input = factory.value(place, factory.local_ty(mir::Local::from_usize(1)));
        input.shape = MirShape::MutablePlace;
        let projection = factory.chunk_source_with_layout(input, lines, slice, concrete)?;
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
        let data = &base.text;
        let (read, write) = if concrete {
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
        Ok((len.text.clone(), read, write))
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
        source_first: bool,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = factory_expr.kind else {
            return Err("projected zip owner".into());
        };
        let PatKind::Tuple([left, right], _) = pattern.kind else {
            return Err("projected zip pair".into());
        };
        let (left, right) = if source_first { (right, left) } else { (left, right) };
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
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
        let builtin = |expr| self.check.expr_adjustments(expr).iter().all(|adj|
            matches!(adj.kind, Adjust::Borrow(_) | Adjust::Deref(DerefAdjustKind::Builtin)));
        let (assignment, copied) = if source_first {
            // Only a scalar method result may cross the borrow boundary.
            // Reconstructing it with casts and constructors cannot retain
            // either loop binding. Lower the entire RHS normally below.
            let rhs = self.mutable_projection_assignment_rhs(action, to)?;
            let mut cursor = rhs;
            loop {
                match cursor.kind {
                    E::Call(ctor, [arg])
                        if matches!(ctor.kind, E::Path(ref path)
                            if matches!(self.check.qpath_res(path, ctor.hir_id),
                                Res::Def(hir::def::DefKind::Ctor(..), _))) => cursor = arg,
                    E::Array([arg]) | E::Cast(arg, _) => cursor = arg,
                    E::MethodCall(_, receiver, [arg], _)
                        if self.expr_local(receiver).is_some() && builtin(receiver)
                            && self.expr_local(arg) == Some(from) && builtin(arg)
                            && self.check.expr_ty_adjusted(arg) == self.check.pat_ty(right)
                            && self.check.expr_ty(cursor).is_integral() => break,
                    _ => return Err("unsupported projected zip mapping".into()),
                }
            }
            (Some(rhs), None)
        } else {
            let E::MethodCall(_, dest, args, _) = action.kind else {
                return Err("projected zip update".into());
            };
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
                || !builtin(dest)
                || !matches!(*self.check.expr_ty_adjusted(dest).kind(),
                    ty::Ref(_, t, hir::Mutability::Mut) if t == target)
            {
                return Err("projected zip receiver".into());
            }
            (None, copied)
        };
        if !builtin(owner)
            || !self.tcx.type_is_copy_modulo_regions(env, item)
            || self.expr_local(owner).is_none() || !self.check.expr_ty(owner).peel_refs().is_adt()
            || !matches!(*self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, t, hir::Mutability::Mut) if t == self.check.expr_ty(owner).peel_refs())
            || !matches!(*self.check.expr_ty(source).kind(),
                ty::Ref(_, ty, hir::Mutability::Not) if matches!(*ty.kind(), ty::Slice(t) if t == item))
        {
            return Err("projected zip argument types".into());
        }
        let at = self.chunk_local("baZipAt");
        let current = self.chunk_local("baZipValue");
        let mut lines = Vec::new();
        let (count, read, write) = self.projected_zip_destination(
            factory_expr, owner, target, &at, &current, &mut lines,
        )?;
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
        let held = self.chunk_local("baZipSource");
        let limit = self.chunk_local("baZipLimit");
        let snapshot = format!("let {held} = {values}");
        if source_first {
            lines.insert(0, snapshot);
        } else {
            lines.push(snapshot);
        }
        lines.push(format!("let {limit} = if {count} < {held}.len() {{ {count} }} else {{ {held}.len() }}"));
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
        let update = if let Some(rhs) = assignment {
            self.expr(rhs).map(|value| format!("{current} = {value}"))
        } else {
            self.expr(action)
        };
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

    // A mapped Copy array is read by value. Only accept that single use
    // of the chunk and a single final assignment to the projected element.
    fn projected_chunk_zip(
        &mut self,
        factory: &'tcx Expr<'tcx>,
        chunks: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::MethodCall(_, owner, [], _) = factory.kind else {
            return Err("projected chunk zip owner".into());
        };
        let PatKind::Tuple([left, right], dots) = pattern.kind else {
            return Err("projected chunk zip pair".into());
        };
        let (PatKind::Binding(hir::BindingMode::NONE, to, _, None),
             PatKind::Binding(hir::BindingMode::NONE, from, _, None)) = (left.kind, right.kind)
        else { return Err("projected chunk zip bindings".into()) };
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(left).kind()
            else { return Err("projected chunk zip element".into()) };
        let E::Block(b, None) = body.kind else { return Err("projected chunk zip block".into()) };
        let [first, last] = b.stmts else { return Err("projected chunk zip statements".into()) };
        let (StmtKind::Let(local), StmtKind::Semi(assignment)) = (first.kind, last.kind)
            else { return Err("projected chunk zip assignment".into()) };
        let PatKind::Binding(hir::BindingMode::NONE, result, _, None) = local.pat.kind
            else { return Err("projected chunk map binding".into()) };
        let Some(map) = local.init else { return Err("projected chunk map".into()) };
        let E::MethodCall(_, src, [_], _) = map.kind else { return Err("projected chunk map".into()) };
        let (base, width, fixed, element) =
            if let Some((base, width, element)) = self.direct_mutable_array_chunks_parts(chunks) {
                (base, format!("{width}u64"), Some(width), element)
            } else if let E::MethodCall(_, receiver, [], _) = chunks.kind
                && self.check.type_dependent_def_id(chunks.hir_id)
                    .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
                && let Some((base, width)) = self.symbolic_array_chunks(receiver, "as_chunks_mut")
                && let ty::Array(element, _) = *self.check.pat_ty(right).peel_refs().kind()
            {
                (base, self.const_param(width)?, None, element)
            } else {
                return Err("projected chunk zip source".into());
            };
        if dots.as_opt_usize().is_some() || b.expr.is_some() || local.els.is_some()
            || self.expr_local(owner).is_none() || self.expr_local(base).is_none()
            || self.expr_local(owner) == self.expr_local(base)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
            || !matches!(*self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, t, hir::Mutability::Mut) if t == self.check.expr_ty(owner).peel_refs())
            || !self.single_local_use(b, to) || !self.single_local_use(b, from)
            || self.expr_local(src) != Some(from) || !self.plain_copy_data(element)
            || !matches!(*self.check.expr_ty_adjusted(src).kind(), ty::Array(t, _) if t == element)
            || !self.check.type_dependent_def_id(map.hir_id).is_some_and(|id|
                self.tcx.lookup_stability(id).is_some_and(|stable| stable.feature.as_str() == "array_map"))
        {
            return Err("projected chunk zip requires a copied map input".into());
        }
        let rhs = self.mutable_projection_assignment_rhs(assignment, to)?;
        let mut lines = Vec::new();
        let at = self.chunk_local("baZipAt");
        let current = self.chunk_local("baZipValue");
        let limit = self.chunk_local("baZipLimit");
        let (count, _, write) = self.projected_zip_destination(
            factory, owner, target, &at, &current, &mut lines,
        )?;
        let (source, len, offset) = self.mutable_array_chunk_owner(base)?
            .ok_or("projected chunk zip place")?;
        let copied = if let Some(width) = fixed {
            let view = crate::lower::MutableArrayChunk { source, width, at: at.clone(), offset };
            self.mutable_array_chunk_value(&view)
        } else {
            let begin = offset.as_deref().unwrap_or("0u64");
            let pos = format!("({begin} + {at} * {width})");
            format!("{source}[{pos}..{pos} + {width}]")
        };
        lines.push(format!("let {limit} = if {count} < {len} / {width} {{ {count} }} else {{ {len} / {width} }}"));
        let mapped = self.chunk_local("baZipMapped");
        self.bindings.insert(from, copied);
        let value = self.expr(map);
        self.bindings.remove(&from);
        self.bindings.insert(result, mapped.clone());
        let update = self.expr(rhs);
        self.bindings.remove(&result);
        let steps = [
            format!("let {mapped}: {} = {}", self.ty(self.check.expr_ty(map))?, value?),
            format!("let {current}: {} = {}", self.ty(target)?, update?),
            write,
        ];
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
        if let Some(code) = self.projected_array_zip(source, pattern, body)? {
            return Ok(Some(code));
        }
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let E::MethodCall(_, factory, [], _) = left.kind
            && self.check.type_dependent_def_id(left.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
            && let Some(id) = self.check.type_dependent_def_id(factory.hir_id)
            && self.program.functions.get(&Key::original(id))
                .and_then(|f| f.field_slice.as_ref()).is_some_and(|view| view.projected())
            && let Some(key) = self.expr_local(right)
            && let Some(&chunks) = self.lazy_iterators.get(&key)
            && (self.direct_mutable_array_chunks_parts(chunks).is_some()
                || matches!(chunks.kind, E::MethodCall(_, receiver, [], _)
                    if self.symbolic_array_chunks(receiver, "as_chunks_mut").is_some()))
        {
            self.lazy_iterators.remove(&key);
            return self.with_projection_witnesses(|lower|
                lower.projected_chunk_zip(factory, chunks, pattern, body)).map(Some);
        }
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let Some(lhs) = self.check.type_dependent_def_id(left.hir_id)
            && let Some(rhs) = self.check.type_dependent_def_id(right.hir_id)
        {
            let source_first = self.inherent_slice_method(lhs, &["iter"])
                && self.inherent_slice_method(rhs, &["iter_mut"]);
            let (dest, input) = if source_first { (right, left) } else { (left, right) };
            if (source_first || (self.inherent_slice_method(lhs, &["iter_mut"])
                && self.inherent_slice_method(rhs, &["iter"])))
                && let E::MethodCall(_, factory, [], _) = dest.kind
                && let E::MethodCall(_, snapshot, [], _) = input.kind
                && let Some(id) = self.check.type_dependent_def_id(factory.hir_id)
                && self.program.functions.get(&Key::original(id))
                    .and_then(|f| f.field_slice.as_ref()).is_some_and(|view| view.projected())
            {
                return self.with_projection_witnesses(|lower|
                    lower.projected_zip(factory, snapshot, pattern, body, source_first)).map(Some);
            }
        }
        if !self.mutable_projection_source_applicable(source) {
            return Ok(None);
        }
        let iterator = self.check.expr_ty(source);
        let ty::Adt(def, _) = *iterator.kind() else {
            return Ok(None);
        };
        if def.non_enum_variant().fields.len() == 1
            && let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.pat_ty(pattern).kind()
            && matches!(target.kind(), ty::Param(_))
            && self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), target)
        {
            return self.with_projection_witnesses(|lower|
                lower.mutable_chunk_scan(source, target, pattern, None, None, Some((head.hir_id, body))));
        }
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
        let (assignment, has_prefix) = if let E::Block(hir_block, _) = tail.kind {
            let (assignment, prefix) = match (hir_block.expr, hir_block.stmts) {
                (Some(expr), prefix) => (expr, prefix),
                (None, [prefix @ .., last]) => {
                    let (StmtKind::Expr(e) | StmtKind::Semi(e)) = last.kind else {
                        return Err("mutable projection loop body".into());
                    };
                    (e, prefix)
                }
                _ => return Err("mutable projection loop body".into()),
            };
            // The projected value is written back only after the block.
            // Earlier uses (including captures) could expose a partial write
            // on panic, and a destructor could run before that writeback.
            if !prefix.is_empty() {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if !self.single_local_use(hir_block, pixel_key)
                    || prefix.iter().any(|stmt| match stmt.kind {
                        StmtKind::Let(local) => local.els.is_some()
                            || self.check.pat_ty(local.pat).needs_drop(self.tcx, env),
                        StmtKind::Semi(expr) => !matches!(expr.kind, E::Assign(..) | E::AssignOp(..)),
                        _ => true,
                    })
                {
                    return Err("mutable projection loop prefix".into());
                }
            }
            (assignment, !prefix.is_empty())
        } else {
            (tail, false)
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
            let action = if has_prefix {
                self.expr(tail)
            } else {
                self.expr(rhs).map(|text| format!("{current} = {text}"))
            };
            match action {
                Ok(text) => actions_result.as_mut().expect("projection actions").push(text),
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
