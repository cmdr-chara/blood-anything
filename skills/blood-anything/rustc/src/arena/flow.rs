use super::*;
use mir::{StatementKind as S, TerminatorKind as T};
use rustc_middle::ty::TypeVisitableExt;
use std::fmt::Write;

impl<'tcx> Emitter<'_, 'tcx> {
    fn store(&mut self, place: mir::Place<'tcx>, expr: String) -> Result<(), String> {
        let value = self.bind(expr);
        let at = self.place(place)?;
        if self.native
            && matches!(place.projection.as_slice(), [mir::ProjectionElem::Deref])
            && (self.tcx.def_path_str(self.id)
                == "images::flat::ViewMut::<Buffer, P>::inner_copy_from"
                || (self.codec && sampling::writes_pixel(&self.tcx.def_path_str(self.id))))
            && self.place_ty(place).to_string() == "P"
        {
            self.bind(format!("baMirWritePixel(mut mem, {at}, {value})"));
        } else {
            self.lines.push(format!("mem.slots[{at}] = {value}"));
        }
        Ok(())
    }

    fn statement(&mut self, statement: &S<'tcx>) -> Result<(), String> {
        match statement {
            S::Assign(pair) => {
                let value = self.rvalue(&pair.1)?;
                self.store(pair.0, value)?;
            }
            S::SetDiscriminant {
                place,
                variant_index,
            } => {
                let ty::Adt(adt, _) = *self.place_ty(**place).kind() else {
                    return Err("non-enum discriminant".into());
                };
                let tag = adt.discriminant_for_variant(self.tcx, *variant_index).val;
                if tag > u64::MAX as u128 {
                    return Err("wide discriminant".into());
                }
                let at = self.place(**place)?;
                self.lines.push(format!("mem.slots[{at}].lo = {tag}u64"));
            }
            S::Intrinsic(intrinsic) => match &**intrinsic {
                mir::NonDivergingIntrinsic::Assume(op) => {
                    let condition = self.operand(op)?;
                    self.lines.push(format!("assert {condition}.lo != 0"));
                }
                _ => return Err(format!("unsupported intrinsic {intrinsic:?}")),
            },
            S::StorageLive(_)
            | S::StorageDead(_)
            | S::Nop
            | S::FakeRead(_)
            | S::PlaceMention(_)
            | S::Coverage(_)
            | S::ConstEvalCounter
            | S::AscribeUserType(..)
            | S::BackwardIncompatibleDropHint { .. } => {}
        }
        Ok(())
    }

    fn call(&mut self, func: &mir::Operand<'tcx>, mut args: Vec<String>) -> Code {
        let ty = self.ty(func);
        let symbol = match *ty.kind() {
            ty::FnDef(id, bound) => {
                let mut params = bound.skip_binder();
                let mut id = id;
                // The Fn traits use the rust-call ABI (one tuple); the
                // actual closure body has one MIR argument per field.
                if let Some(tr) = self.tcx.trait_of_assoc(id)
                    && [
                        crate::LangItem::Fn,
                        crate::LangItem::FnMut,
                        crate::LangItem::FnOnce,
                    ]
                    .into_iter()
                    .any(|item| self.tcx.is_lang_item(tr, item))
                    && let ty::Closure(closure, _) = *params.type_at(0).kind()
                    && closure.is_local()
                    && let ty::Tuple(fields) = *params.type_at(1).kind()
                    && let [receiver, tuple] = &args[..]
                {
                    let name = self.local(closure)?;
                    let body = self.tcx.optimized_mir(closure);
                    if body.arg_count != fields.len() + 1 {
                        return Err("closure argument count".into());
                    }
                    let mut inputs = vec![receiver.clone()];
                    for i in 0..fields.len() {
                        inputs.push(self.bind(format!("mem.slots[baMirField({tuple}, {i}u64)]")));
                    }
                    // Calling FnOnce on a borrowed-call closure uses an
                    // adapter which owns and then lends its environment.
                    if self.tcx.is_lang_item(tr, crate::LangItem::FnOnce)
                        && body.local_decls[mir::Local::from_usize(1)].ty.is_ref()
                    {
                        let env = self.bind("baMirAlloc(mut mem, 1)".to_owned());
                        self.lines.push(format!("mem.slots[{env}] = {receiver}"));
                        inputs[0] = format!("baMirScalar({env})");
                    }
                    return Ok(format!("{name}(mut mem, cx, {})", inputs.join(", ")));
                }
                if self.tcx.trait_of_assoc(id).is_some()
                    && !params.has_non_region_param()
                    && !params.has_escaping_bound_vars()
                    && let Ok(Some(instance)) = ty::Instance::try_resolve(
                        self.tcx,
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        id,
                        params,
                    )
                    && let ty::InstanceKind::Item(target) = instance.def
                    && target.is_local()
                    && self.tcx.def_kind(target).is_fn_like()
                    && self.tcx.trait_of_assoc(target).is_none()
                    && !self.tcx.is_closure_like(target)
                {
                    id = target;
                    params = instance.args;
                }
                let path = self.tcx.def_path_str_with_args(id, params);
                if self.native
                    && let Some(expr) = self.builtin(id, params, &path, &args)?
                {
                    return Ok(expr);
                }
                if id.is_local() && self.tcx.trait_of_assoc(id).is_none() {
                    let name = self.local(id)?;
                    let cx = if !self.native
                        && (params.types().next().is_some() || params.consts().next().is_some())
                    {
                        let key = self.f.host("BaMirInstances", &path);
                        self.bind(format!("BaMirInstances.bind(cx, {key})"))
                    } else if self.codec
                        && path.starts_with("imageops::colorops::huerotate::<")
                        && self
                            .tcx
                            .def_path_str(self.id)
                            .ends_with("DynamicImage::huerotate")
                    {
                        self.f.layout.insert(sampling::U8);
                        "baMirByteChannels(mem, a1)".to_owned()
                    } else if self.codec
                        && let Some(cx) = self.tiff_context(&path)
                    {
                        cx
                    } else if self.codec
                        && let Some(cx) = self.format_context(&path)
                    {
                        cx
                    } else if self.codec
                        && let Some(cx) = self.color_context(&path)
                    {
                        cx
                    } else if self.codec
                        && path.starts_with("images::buffer::ImageBuffer::<color::")
                        && (path.ends_with("::from_raw") || path.ends_with("::new"))
                    {
                        match path
                            .split("color::")
                            .nth(1)
                            .and_then(|s| s.split_once('<'))
                            .map(|(k, _)| k)
                        {
                            Some("Luma") => "1u64",
                            Some("LumaA") => "2u64",
                            Some("Rgb") => "3u64",
                            Some("Rgba") => "4u64",
                            _ => return Err("unknown image pixel".into()),
                        }
                        .into()
                    } else if self.native
                        && self.tcx.crate_name(self.id.krate).as_str() == "image"
                        && self.tcx.def_path_str(self.id) == "images::dynimage::DynamicImage::crop"
                        && path.ends_with("::to_image")
                    {
                        // Each match arm instantiates the view with its own pixel type.
                        // Derive channels from the concrete substitution even when cx is zero.
                        let kind = path.strip_prefix("images::sub_image::SubImage::<&images::buffer::ImageBuffer<color::")
                            .and_then(|s| s.split_once('<')).ok_or("unknown crop buffer")?.0;
                        match kind {
                            "Luma" => "1u64",
                            "LumaA" => "2u64",
                            "Rgb" => "3u64",
                            "Rgba" => "4u64",
                            _ => return Err(format!("unknown pixel type {kind}")),
                        }
                        .into()
                    } else if self.native
                        && path
                            == "math::rect::Rect::test_in_bounds_of::<images::sub_image::SubImageInner<I>>"
                    {
                        // This instance reads the view dimensions, not the backing buffer.
                        "cx | 256u64".into()
                    } else {
                        "cx".to_owned()
                    };
                    args.insert(0, cx);
                    return Ok(format!("{name}(mut mem, {})", args.join(", ")));
                }
                path
            }
            ty::FnPtr(..) => {
                if self.native
                    && self.metadata_getter()
                    && let [decoder] = &args[..]
                {
                    let getter = self.operand(func)?;
                    return Ok(format!("baMirMetadataGet(mut mem, {decoder}, {getter}.lo)"));
                }
                if self.codec
                    && self.tcx.def_path_str(self.id) == formats::ROW
                    && let [to, from] = &args[..]
                {
                    let kernel = self.operand(func)?;
                    self.f.layout.insert(formats::BLEND);
                    return Ok(format!("baMirBlendRow(mut mem, {kernel}.lo, {to}, {from})"));
                }
                args.insert(0, self.operand(func)?);
                format!("indirect {ty}")
            }
            _ => return Err(format!("unsupported callee {ty}")),
        };
        let key = self.f.host("BaMirCalls", &symbol);
        Ok(format!(
            "BaMirCalls.invoke(mut mem, cx, {key}, [{}])",
            args.join(", ")
        ))
    }

    fn terminator(&mut self, term: &T<'tcx>) -> Result<(), String> {
        let jump = |bb: mir::BasicBlock| format!("pc = {}u32", bb.as_u32());
        let line = match term {
            T::Return => "return mem.slots[frame]".to_owned(),
            T::Unreachable => "assert false".to_owned(),
            T::Goto { target }
            | T::FalseEdge {
                real_target: target,
                ..
            }
            | T::FalseUnwind {
                real_target: target,
                ..
            } => jump(*target),
            T::SwitchInt { discr, targets } => {
                let value = self.operand(discr)?;
                let mut code = String::new();
                for (n, target) in targets.iter() {
                    write!(
                        code,
                        "if {value}.lo == {}u64 && {value}.hi == {}u64 {{ {} }} else ",
                        n as u64,
                        n >> 64,
                        jump(target)
                    )
                    .unwrap();
                }
                write!(code, "{{ {} }}", jump(targets.otherwise())).unwrap();
                code
            }
            T::Assert {
                cond,
                expected,
                target,
                ..
            } => {
                let value = self.operand(cond)?;
                self.lines
                    .push(format!("assert {value}.lo == {}u64", u8::from(*expected)));
                jump(*target)
            }
            T::Drop { place, target, .. } => {
                let ty = self.place_ty(*place);
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if ty.needs_drop(self.tcx, env) && !(self.native && self.arena_owned(ty)) {
                    let at = self.place(*place)?;
                    if self.native
                        && (self.shared_drop(ty, &at)
                            || self.fit_drop(ty, &at)
                            || self.pointer_drop(ty, &at)
                            || self.hook_drop(ty, &at)
                            || self.codec_drop(ty, &at)
                            || self.signal_drop(ty, &at))
                    {
                        self.lines.push(jump(*target));
                        return Ok(());
                    }
                    let key = self.f.host("BaMirDrops", &ty.to_string());
                    self.lines
                        .push(format!("BaMirDrops.destroy(mut mem, cx, {key}, {at})"));
                }
                jump(*target)
            }
            T::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let values = args
                    .iter()
                    .map(|arg| self.operand(&arg.node))
                    .collect::<Result<Vec<_>, _>>()?;
                let call = self.call(func, values)?;
                if let Some(target) = target {
                    self.store(*destination, call)?;
                    jump(*target)
                } else {
                    self.bind(call);
                    "assert false".to_owned()
                }
            }
            _ => return Err(format!("unsupported terminator {term:?}")),
        };
        self.lines.push(line);
        Ok(())
    }

    pub(super) fn emit(&mut self) -> Code {
        if self.body.spread_arg.is_some() {
            return Err("spread arguments".into());
        }
        if !self.tcx.is_closure_like(self.id) && self.tcx.fn_sig(self.id).skip_binder().c_variadic()
        {
            return Err("variadic arguments".into());
        }
        let mut code = format!(
            "    let frame = baMirAlloc(mut mem, {}u64)\n",
            self.body.local_decls.len()
        );
        for arg in self.body.args_iter() {
            let i = arg.as_u32();
            writeln!(code, "    mem.slots[frame + {i}u64] = a{i}").unwrap();
        }
        let setup = code.len();
        code.push_str("    let pc = 0u32\n    while true {\n        match pc {\n");
        let mut active = HashSet::new();
        let mut pending = vec![mir::START_BLOCK];
        while let Some(bb) = pending.pop() {
            let block = &self.body.basic_blocks[bb];
            if block.is_cleanup || !active.insert(bb) {
                continue;
            }
            if let Some((_, target)) = self.codec_switch(block) {
                pending.push(target);
            } else {
                pending.extend(block.terminator().successors());
            }
        }
        for (bb, block) in self.body.basic_blocks.iter_enumerated() {
            // As in the existing MIR backend, Blood traps on panic. Rust
            // unwinding and cleanup edges do not run on the success path.
            if !active.contains(&bb) {
                continue;
            }
            for statement in &block.statements {
                self.statement(&statement.kind)?;
            }
            if let Some((tag, target)) = self.codec_switch(block)
                && let T::SwitchInt { discr, .. } = &block.terminator().kind
            {
                self.f.layout.insert(codec::QOI);
                let value = self.operand(discr)?;
                self.lines.push(format!(
                    "if {value}.lo != {tag}u64 {{ return baMirUnsupported(mut mem, 3, {value}) }}"
                ));
                self.lines.push(format!("pc = {}u32", target.as_u32()));
            } else {
                self.terminator(&block.terminator().kind)?;
            }
            writeln!(code, "            {} => {{", bb.as_u32()).unwrap();
            for line in self.lines.drain(..) {
                writeln!(code, "                {line}").unwrap();
            }
            code.push_str("            },\n");
        }
        code.push_str("            _ => { assert false },\n        }\n    }\n    assert false");
        if self.f.layout.contains(pointers::SEED) {
            code.insert_str(setup, "    let baMirRng = baStdSeed(cx)\n");
        }
        Ok(code)
    }
}
