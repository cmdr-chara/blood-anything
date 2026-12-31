use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // Only the pinned core derive exposes the raw slice pointer, separate
    // incomplete tail, chunk width and lifetime marker in this order.
    fn mutable_chunk_debug_shape(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *ty.kind() else { return None };
        let element = args.types().next()?;
        let debug = tcx.get_diagnostic_item(sym::Debug)?;
        let fmt = tcx.associated_items(debug).in_definition_order()
            .find(|item| item.name().as_str() == "fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()]))
            .ok()??;
        if def.did().krate != debug.krate || instance.def_id().krate != debug.krate
            || !self.builtin_debug_derive(tcx.impl_of_assoc(instance.def_id())?, debug)
            || tcx.data_layout.pointer_size().bits() != 64
            || !matches!(element.kind(), ty::Param(_))
        {
            return None;
        }
        let [v, rem, size, marker] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let field = |f: &ty::FieldDef| f.ty(tcx, args).skip_normalization();
        (v.name.as_str() == "v" && rem.name.as_str() == "rem"
            && size.name.as_str() == "chunk_size" && marker.name.as_str() == "_marker"
            && matches!(*field(v).kind(), ty::RawPtr(slice, hir::Mutability::Mut)
                if matches!(*slice.kind(), ty::Slice(item) if item == element))
            && matches!(*field(rem).kind(), ty::Ref(_, slice, hir::Mutability::Mut)
                if matches!(*slice.kind(), ty::Slice(item) if item == element))
            && field(size).is_usize()
            && matches!(*field(marker).kind(), ty::Adt(phantom, args)
                if tcx.is_lang_item(phantom.did(), crate::LangItem::PhantomData)
                    && matches!(*args.type_at(0).kind(), ty::Ref(_, item, hir::Mutability::Mut)
                        if item == element)))
            .then_some(element)
    }

    pub(in crate::lower) fn fmt_debug_mutable_chunks(
        &mut self,
        buf: &str,
        arg: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let E::Field(base, _) = arg.kind else {
            return Err("expected mutable chunk field".into());
        };
        if self.expr_local(base).is_none() || self.check.expr_adjustments(base).iter().any(|a| {
            !matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin))
        }) {
            return Err("indirect mutable chunk field".into());
        }
        let element = self.mutable_chunk_debug_shape(ty).ok_or("mutable chunk Debug shape")?;
        let value = self.expr(arg)?;
        let t = self.ty(element)?;
        let args = self.tcx.mk_args(&[element.into()]);
        // The base address is the actual address of the original Rust
        // backing slice, including for an empty slice. The observer may
        // inspect its identity only, never read its elements.
        for (name, method) in [
            ("BaRustTypeName", "fn rust_type_name() -> str"),
            ("BaRustSliceAddress", "fn address(data: [Self]) -> u64"),
        ] {
            self.program.types.witness_declarations.borrow_mut().insert(
                name.into(), format!("pub trait {name} {{ {method} }}"),
            );
            self.method_witnesses.push((rustc_span::Symbol::intern(name), args));
        }
        self.method_witnesses.push((rustc_span::Symbol::intern("BaRustSize"), args));
        self.program.types.fmt_radix_used.set(true);
        let start = self.unique_local("baChunkStart".into());
        let end = self.unique_local("baChunkEnd".into());
        let tail = self.unique_local("baChunkTail".into());
        let addr = self.unique_local("baChunkAddress".into());
        lines.push("{".into());
        lines.push(format!("let {start} = {value}.front * {value}.width"));
        lines.push(format!("let {tail} = {value}.data.len() / {value}.width * {value}.width"));
        lines.push(format!("let {end} = {tail} - {value}.back * {value}.width"));
        lines.push(format!("let {addr} = BaRustSliceAddress.address<{t}>({value}.data) + {start} * BaRustSize.bytes<{t}>()"));
        lines.push(format!("{buf}.push(\"ChunksExactMut {{ v: Pointer {{ addr: 0x\")"));
        lines.push(format!("baFmtRadix(mut {buf}, {addr}, 16u64, false)"));
        lines.push(format!("{buf}.push(\", metadata: \")"));
        lines.push(format!("std.text.push_u64(mut {buf}, {end} - {start})"));
        lines.push(format!("{buf}.push(\" }}, rem: \")"));
        self.fmt_debug_push_sequence(buf, element, format!("{value}.data[{tail}..]"), lines)?;
        lines.push(format!("{buf}.push(\", chunk_size: \")"));
        lines.push(format!("std.text.push_u64(mut {buf}, {value}.width)"));
        lines.push(format!("{buf}.push(\", _marker: PhantomData<&mut \")"));
        lines.push(format!("{buf}.push(BaRustTypeName.rust_type_name<{t}>())"));
        lines.push(format!("{buf}.push(\"> }}\")"));
        lines.push("}".into());
        Ok(())
    }
}
