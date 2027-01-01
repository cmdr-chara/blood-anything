use super::expr::words;
use super::*;
use mir::{
    Const, ConstValue,
    interpret::{GlobalAlloc, alloc_range},
};
use rustc_abi::Size;
use rustc_middle::ty::{TypeVisitableExt, consts::ConstExt};

impl<'tcx> Emitter<'_, 'tcx> {
    fn bytes(&self, bytes: &[u8], slice: bool) -> String {
        let data = bytes
            .iter()
            .map(|b| format!("{b}u8"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("baMirBytes(mut mem, [{data}], {slice})")
    }

    pub(super) fn constant(&mut self, name: String) -> String {
        let target = self.f.host("BaMirConstants", &name);
        format!("BaMirConstants.load(mut mem, cx, {target})")
    }

    pub(super) fn literal(&mut self, c: Const<'tcx>) -> Code {
        let tcx = self.tcx;
        let ty = c.ty();
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if ty.is_unit() {
            return Ok(words(0));
        }
        if ty.is_primitive()
            && let Some(bits) = c.try_eval_bits(tcx, env)
        {
            return Ok(words(bits));
        }
        if let ty::FnDef(id, args) = *ty.kind() {
            if id.is_local() && tcx.trait_of_assoc(id).is_none() && tcx.def_kind(id).is_fn_like() {
                self.local(id)?;
                return Ok(words(id.index.as_u32().into()));
            }
            let path = tcx.def_path_str_with_args(id, args.skip_binder());
            return Ok(self.constant(format!("fn {path}")));
        }
        if let ty::Closure(id, _) = *ty.kind()
            && id.is_local()
        {
            self.local(id)?;
            return Ok(words(id.index.as_u32().into()));
        }
        let Const::Val(value, _) = c else {
            // Associated constants and promoted values need the caller's
            // substitutions. Use their definition path, never an AllocId.
            return Ok(self.constant(format!("{c} as {ty}")));
        };
        if let ty::Ref(_, inner, _) = *ty.kind() {
            if let ConstValue::Slice { alloc_id, meta } = value
                && (inner.is_str() || matches!(inner.kind(), ty::Slice(t) if *t == tcx.types.u8))
                && let GlobalAlloc::Memory(data) = tcx.global_alloc(alloc_id)
            {
                let range = alloc_range(Size::ZERO, Size::from_bytes(meta));
                let bytes = data
                    .inner()
                    .get_bytes_strip_provenance(&tcx, range)
                    .map_err(|_| "invalid literal slice")?;
                return Ok(self.bytes(bytes, true));
            }
            if let ConstValue::Scalar(scalar) = value
                && let Ok(ptr) = scalar.to_pointer(&tcx).into_pointer_or_addr()
            {
                let (prov, offset) = ptr.prov_and_relative_offset();
                match tcx.global_alloc(prov.alloc_id()) {
                    GlobalAlloc::Static(id) => {
                        return Ok(self.constant(format!(
                            "static {} + {} as {ty}",
                            tcx.def_path_str(id),
                            offset.bytes()
                        )));
                    }
                    GlobalAlloc::Memory(data)
                        if let ty::Array(t, n) = *inner.kind()
                            && t == tcx.types.u8
                            && let Some(len) = n.try_to_target_usize(tcx) =>
                    {
                        let range = alloc_range(offset, Size::from_bytes(len));
                        let bytes = data
                            .inner()
                            .get_bytes_strip_provenance(&tcx, range)
                            .map_err(|_| "invalid byte array")?;
                        return Ok(self.bytes(bytes, false));
                    }
                    _ => {}
                }
            }
        }
        if let ty::Adt(def, _) = *ty.kind() {
            if !def.is_enum()
                && value == ConstValue::ZeroSized
                && def.non_enum_variant().fields.is_empty()
            {
                return Ok(words(0));
            }
            // Ask rustc to decode niche-encoded variants, e.g. None.
            if !ty.has_non_region_param()
                && !def.is_union()
                && let Some(parts) = tcx.try_destructure_mir_constant_for_user_output(value, ty)
                && let Some(variant) = parts.variant
            {
                let tag = if def.is_enum() {
                    def.discriminant_for_variant(tcx, variant).val
                } else {
                    0
                };
                if parts.fields.is_empty() {
                    return Ok(words(tag));
                }
                if tag > u64::MAX as u128 {
                    return Err("wide discriminant".into());
                }
                let mut fields = Vec::new();
                for &(v, field_ty) in parts.fields {
                    let field = self.literal(Const::Val(v, field_ty))?;
                    fields.push(self.bind(field));
                }
                if def.is_manually_drop() {
                    return fields.pop().ok_or_else(|| "empty ManuallyDrop".into());
                }
                return Ok(format!(
                    "baMirRecord(mut mem, {tag}u64, [{}])",
                    fields.join(", ")
                ));
            }
        }
        Err(format!("unresolved MIR literal of type {ty}"))
    }
}
