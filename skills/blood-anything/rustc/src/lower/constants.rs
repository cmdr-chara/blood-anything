use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // rustc evaluates numeric and boolean constants exactly. Integers inline
    // as decimal literals; floats round-trip through their bit pattern so
    // negative zero, infinities and NaN payloads survive the translation.
    pub(super) fn constant(&self, id: DefId) -> Code {
        let tcx = self.tcx;
        let mut owner = Some(id);
        while let Some(def) = owner {
            let generics = tcx.generics_of(def);
            if generics
                .own_params
                .iter()
                .any(|p| !matches!(p.kind, ty::GenericParamDefKind::Lifetime))
            {
                return Err(format!("generic constant {}", tcx.def_path_str(id)));
            }
            owner = generics.parent;
        }
        let ty = tcx.type_of(id).instantiate_identity().skip_normalization();
        // Reject types Blood cannot represent before evaluating anything.
        let target = self.ty(ty)?;
        let width = match ty.kind() {
            ty::Bool | ty::Int(ty::IntTy::I8) | ty::Uint(ty::UintTy::U8) => 8u64,
            ty::Int(ty::IntTy::I16) | ty::Uint(ty::UintTy::U16) => 16,
            ty::Int(ty::IntTy::I32) | ty::Uint(ty::UintTy::U32) | ty::Float(ty::FloatTy::F32) => 32,
            ty::Int(ty::IntTy::I64) | ty::Uint(ty::UintTy::U64) | ty::Float(ty::FloatTy::F64) => 64,
            ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize) => {
                tcx.data_layout.pointer_size().bits()
            }
            _ => return Err(format!("constant type {ty}")),
        };
        let value = tcx
            .const_eval_poly(id)
            .map_err(|_| format!("unevaluated constant {}", tcx.def_path_str(id)))?;
        let bits = value
            .try_to_bits(rustc_abi::Size::from_bits(width))
            .ok_or_else(|| format!("aggregate constant {}", tcx.def_path_str(id)))?;
        let signed = ((bits << (128 - width)) as i128) >> (128 - width);
        match ty.kind() {
            ty::Bool => Ok(if bits == 0 { "false" } else { "true" }.into()),
            ty::Int(_) => Ok(format!("({signed}{target})")),
            ty::Uint(_) => Ok(format!("{bits}{target}")),
            ty::Float(ty::FloatTy::F32) => Ok(format!("f32.from_bits({bits})")),
            ty::Float(ty::FloatTy::F64) => Ok(format!("f64.from_bits({bits})")),
            _ => Err(format!("constant type {ty}")),
        }
    }
}
