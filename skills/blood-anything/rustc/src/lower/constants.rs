use super::*;
use rustc_abi::Endian;
use rustc_middle::mir::ConstValue;
use rustc_middle::ty::consts::ConstExt;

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
        self.ty(ty)?;
        if self.scalar_width(ty).is_none() && self.array_shape(ty).is_none() {
            return Err(format!("constant type {ty}"));
        }
        if matches!(tcx.def_kind(id), hir::def::DefKind::Static { .. }) {
            if tcx.is_foreign_item(id) || tcx.is_mutable_static(id) {
                return Err(format!(
                    "foreign or mutable static {}",
                    tcx.def_path_str(id)
                ));
            }
            let allocation = tcx
                .eval_static_initializer(id)
                .map_err(|_| format!("unevaluated static {}", tcx.def_path_str(id)))?;
            return self
                .render_allocation(ty, allocation.inner(), 0)
                .ok_or_else(|| format!("aggregate static {}", tcx.def_path_str(id)));
        }
        let value = tcx
            .const_eval_poly(id)
            .map_err(|_| format!("unevaluated constant {}", tcx.def_path_str(id)))?;
        if let Some(width) = self.scalar_width(ty) {
            let bits = value
                .try_to_bits(rustc_abi::Size::from_bits(width))
                .ok_or_else(|| format!("aggregate constant {}", tcx.def_path_str(id)))?;
            return self.render_scalar(ty, bits, width, &self.ty(ty)?);
        }
        let ConstValue::Indirect { alloc_id, offset } = value else {
            return Err(format!("aggregate constant {}", tcx.def_path_str(id)));
        };
        let rustc_middle::mir::interpret::GlobalAlloc::Memory(allocation) =
            tcx.global_alloc(alloc_id)
        else {
            return Err(format!("unshared constant {}", tcx.def_path_str(id)));
        };
        self.render_allocation(ty, allocation.inner(), offset.bytes_usize())
            .ok_or_else(|| format!("aggregate constant {}", tcx.def_path_str(id)))
    }

    fn scalar_width(&self, ty: Ty<'tcx>) -> Option<u64> {
        match ty.kind() {
            ty::Bool | ty::Int(ty::IntTy::I8) | ty::Uint(ty::UintTy::U8) => Some(8),
            ty::Int(ty::IntTy::I16) | ty::Uint(ty::UintTy::U16) => Some(16),
            ty::Int(ty::IntTy::I32) | ty::Uint(ty::UintTy::U32) | ty::Float(ty::FloatTy::F32) => {
                Some(32)
            }
            ty::Int(ty::IntTy::I64) | ty::Uint(ty::UintTy::U64) | ty::Float(ty::FloatTy::F64) => {
                Some(64)
            }
            ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize) => {
                Some(self.tcx.data_layout.pointer_size().bits())
            }
            _ => None,
        }
    }

    // Element type, primitive width and element count for flat arrays of
    // scalars, e.g. [u32; 3]. Nested arrays stay unsupported.
    fn array_shape(&self, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, u64, u64)> {
        let ty::Array(inner, size) = ty.kind() else {
            return None;
        };
        let count = size.try_to_target_usize(self.tcx)?;
        if count == 0 {
            return None;
        }
        let width = self.scalar_width(*inner)?;
        Some((*inner, width, count))
    }

    fn decode(&self, raw: &[u8]) -> u128 {
        let stride = raw.len();
        let mut wide = [0u8; 16];
        if self.tcx.data_layout.endian == Endian::Little {
            wide[..stride].copy_from_slice(raw);
            u128::from_le_bytes(wide)
        } else {
            wide[16 - stride..].copy_from_slice(raw);
            u128::from_be_bytes(wide)
        }
    }

    fn render_scalar(&self, ty: Ty<'tcx>, bits: u128, width: u64, suffix: &str) -> Code {
        let signed = ((bits << (128 - width)) as i128) >> (128 - width);
        match ty.kind() {
            ty::Bool => Ok(if bits == 0 { "false" } else { "true" }.into()),
            ty::Int(_) => Ok(format!("({signed}{suffix})")),
            ty::Uint(_) => Ok(format!("{bits}{suffix}")),
            ty::Float(ty::FloatTy::F32) => Ok(format!("f32.from_bits({bits})")),
            ty::Float(ty::FloatTy::F64) => Ok(format!("f64.from_bits({bits})")),
            _ => Err(format!("constant type {ty}")),
        }
    }

    fn render_allocation(
        &self,
        ty: Ty<'tcx>,
        allocation: &rustc_middle::mir::interpret::Allocation,
        start: usize,
    ) -> Option<String> {
        if let Some(width) = self.scalar_width(ty) {
            let stride = (width / 8) as usize;
            let bytes =
                allocation.inspect_with_uninit_and_ptr_outside_interpreter(start..start + stride);
            if bytes.len() != stride {
                return None;
            }
            let bits = self.decode(bytes);
            return self.render_scalar(ty, bits, width, &self.ty(ty).ok()?).ok();
        }
        let (inner, width, count) = self.array_shape(ty)?;
        let stride = (width / 8) as usize;
        let total = stride * count as usize;
        let bytes =
            allocation.inspect_with_uninit_and_ptr_outside_interpreter(start..start + total);
        if bytes.len() != total {
            return None;
        }
        let mut elements = Vec::new();
        for index in 0..count as usize {
            let raw = &bytes[index * stride..(index + 1) * stride];
            let bits = self.decode(raw);
            // Inline integer literals cannot infer their type. Suffix the
            // first element so the whole list typechecks in any slot.
            let suffix = if index == 0 && matches!(inner.kind(), ty::Int(_) | ty::Uint(_)) {
                self.ty(inner).ok()?
            } else {
                String::new()
            };
            elements.push(self.render_scalar(inner, bits, width, &suffix).ok()?);
        }
        Some(format!("[{}]", elements.join(", ")))
    }
}
