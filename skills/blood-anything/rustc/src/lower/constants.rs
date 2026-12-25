use super::*;
use rustc_abi::{Endian, Size};
use rustc_apfloat::{
    Float,
    ieee::{Double, Single},
};
use rustc_middle::mir::ConstValue;
use rustc_middle::mir::interpret::{GlobalAlloc, alloc_range};
use rustc_middle::ty::consts::ConstExt;

impl<'tcx> Lower<'_, 'tcx> {
    // rustc folds literal divisions before code generation. A runtime
    // division can produce a different NaN sign (notably 0.0 / 0.0 on
    // x86). Evaluate in the source precision and preserve the result bits.
    pub(super) fn literal_float_division(
        &self,
        ty: Ty<'tcx>,
        x: &Expr<'_>,
        y: &Expr<'_>,
    ) -> Option<String> {
        fn operand<F: Float>(e: &Expr<'_>) -> Option<F> {
            match e.kind {
                E::Lit(lit) if matches!(lit.node, LitKind::Float(..)) => {
                    literal(&lit).ok()?.parse().ok()
                }
                E::Unary(UnOp::Neg, inner) => Some(-operand::<F>(inner)?),
                _ => None,
            }
        }
        let bits = match ty.kind() {
            ty::Float(ty::FloatTy::F32) => (operand::<Single>(x)? / operand::<Single>(y)?)
                .value
                .to_bits(),
            ty::Float(ty::FloatTy::F64) => (operand::<Double>(x)? / operand::<Double>(y)?)
                .value
                .to_bits(),
            _ => return None,
        };
        self.render_scalar(ty, bits, self.scalar_width(ty)?, "")
            .ok()
    }

    pub(super) fn enum_cast(&mut self, value: &'tcx Expr<'tcx>, target: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(value);
        let def = source.ty_adt_def().ok_or("enum cast")?;
        if def.variants().is_empty() || def.all_fields().next().is_some() {
            return Err(format!("unsupported enum cast from {source}"));
        }
        self.ty(source)?;
        let suffix = self.ty(target)?;
        let (dest, _) = target.int_size_and_signed(self.tcx);
        let mut arms = Vec::new();
        for (index, discr) in def.discriminants(self.tcx) {
            // Widen a signed repr before truncating to the requested width.
            let (repr, signed) = discr.ty.int_size_and_signed(self.tcx);
            let bits = if signed {
                repr.sign_extend(discr.val) as u128
            } else {
                discr.val
            };
            let literal = self.render_scalar(target, dest.truncate(bits), dest.bits(), &suffix)?;
            let variant = ident(def.variant(index).name);
            arms.push(format!(".{variant} => {literal}"));
        }
        Ok(format!(
            "(match {} {{ {} }})",
            self.expr(value)?,
            arms.join(", ")
        ))
    }

    // Keep concrete substitutions literal, including fixed array lengths.
    pub(super) fn const_param(&self, id: DefId) -> Code {
        let unsupported = || format!("value {}", self.tcx.def_path_str(id));
        let index = self
            .tcx
            .generics_of(self.id)
            .param_def_id_to_index(self.tcx, id)
            .ok_or_else(unsupported)?;
        let Some(args) = self.key.args else {
            let bound = self.program.types.const_param_bound(id)?;
            let name = type_param_name(self.tcx.item_name(id), index);
            return Ok(format!("{bound}.value<{name}>()"));
        };
        let value = args
            .get(index as usize)
            .and_then(|arg| arg.as_const())
            .and_then(|c| c.try_to_value())
            .ok_or_else(unsupported)?;
        let width = self.scalar_width(value.ty).ok_or_else(unsupported)?;
        let bits = value
            .try_to_bits(self.tcx, ty::TypingEnv::fully_monomorphized())
            .ok_or_else(unsupported)?;
        self.render_scalar(value.ty, bits, width, &self.ty(value.ty)?)
    }

    // rustc evaluates numeric and boolean constants exactly. Integers inline
    // as decimal literals; floats round-trip through their bit pattern so
    // negative zero, infinities and NaN payloads survive the translation.
    pub(super) fn associated_scalar(&mut self, id: DefId, expr: &'tcx Expr<'tcx>) -> Code {
        let args = self.check.node_args(expr.hir_id);
        if args.has_non_region_param() || args.has_escaping_bound_vars() {
            return self.constant_operation(id, expr);
        }
        if args.len() != self.tcx.generics_of(id).count() {
            return Err(format!("generic constant {}", self.tcx.def_path_str(id)));
        }
        let ty = self.check.expr_ty(expr);
        let width = if wide_int(ty) {
            128
        } else {
            self.scalar_width(ty)
                .ok_or("unsupported associated scalar")?
        };
        let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
        let value = self
            .tcx
            .const_eval_resolve(ty::TypingEnv::fully_monomorphized(), constant, expr.span)
            .map_err(|_| format!("unevaluated constant {}", self.tcx.def_path_str(id)))?;
        let bits = value
            .try_to_bits(Size::from_bits(width))
            .ok_or("aggregate associated constant")?;
        if wide_int(ty) {
            return Ok(format!("({}u64, {}u64)", bits as u64, bits >> 64));
        }
        self.render_scalar(ty, bits, width, &self.ty(ty)?)
    }

    fn allocation_leaf(
        &self,
        ty: Ty<'tcx>,
        allocation: &rustc_middle::mir::interpret::Allocation,
        offset: usize,
    ) -> Option<String> {
        if wide_int(ty) {
            return self.render_wide_memory(allocation, offset);
        }
        if let Some(width) = self.scalar_width(ty) {
            let end = offset.checked_add((width / 8) as usize)?;
            if end > allocation.size().bytes_usize() {
                return None;
            }
            let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(offset..end);
            return self
                .render_scalar(ty, self.decode(bytes), width, &self.ty(ty).ok()?)
                .ok();
        }
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !def.is_enum() || !args.is_empty() || def.all_fields().next().is_some() {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let layout = self.tcx.layout_of(env.as_query_input(ty)).ok()?;
        let width = layout.size.bytes_usize();
        if width == 0 || width > 16 {
            return None;
        }
        let end = offset.checked_add(width)?;
        if end > allocation.size().bytes_usize() {
            return None;
        }
        let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(offset..end);
        let bits = self.decode(bytes) as u128;
        let mut found = None;
        for (variant, discr) in def.discriminants(self.tcx) {
            let (repr, signed) = discr.ty.int_size_and_signed(self.tcx);
            let value = if signed {
                repr.sign_extend(discr.val) as u128
            } else {
                discr.val
            };
            if Size::from_bytes(width as u64).truncate(value) == bits {
                found = Some(variant);
                break;
            }
        }
        let variant = def.variant(found?);
        Some(format!("{}.{}", self.ty(ty).ok()?, ident(variant.name)))
    }

    fn allocation_aggregate(
        &self,
        ty: Ty<'tcx>,
        allocation: &rustc_middle::mir::interpret::Allocation,
        offset: usize,
        depth: usize,
    ) -> Option<String> {
        if depth > 8 {
            return None;
        }
        if let Some(leaf) = self.allocation_leaf(ty, allocation, offset) {
            return Some(leaf);
        }
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || !args.is_empty()
            || !self.program.types.is_copy(ty)
        {
            return None;
        }
        let fields = &def.non_enum_variant().fields;
        if fields.is_empty() {
            return Some(format!("({} {{  }})", self.ty(ty).ok()?));
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let layout = self.tcx.layout_of(env.as_query_input(ty)).ok()?;
        let mut values = Vec::with_capacity(fields.len());
        for (index, field) in fields.iter().enumerate() {
            let inner = field.ty(self.tcx, args).skip_normalization();
            let at = offset + layout.fields.offset(index).bytes_usize();
            let value = self.allocation_aggregate(inner, allocation, at, depth + 1)?;
            values.push(format!("{}: {value}", ident(field.name)));
        }
        Some(format!(
            "({} {{ {} }})",
            self.ty(ty).ok()?,
            values.join(", ")
        ))
    }

    fn constant_aggregate_type(&self, ty: Ty<'tcx>, depth: usize) -> bool {
        if depth > 8 || wide_int(ty) || self.scalar_width(ty).is_some() {
            return depth <= 8;
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        if !args.is_empty() {
            return false;
        }
        if def.is_enum() {
            return def.all_fields().next().is_none();
        }
        def.is_struct()
            && def.did().is_local()
            && self.program.types.is_copy(ty)
            && def.non_enum_variant().fields.iter().all(|field| {
                self.constant_aggregate_type(
                    field.ty(self.tcx, args).skip_normalization(),
                    depth + 1,
                )
            })
    }

    // A Copy struct made only of scalar or two-word integer fields can be
    // built without running user code. An uninitialized Rust local only needs
    // a placeholder until the first assignment, which rustc guarantees
    // precedes every read.
    pub(super) fn scalar_struct(&self, ty: Ty<'tcx>, constant: Option<DefId>) -> Code {
        let unsupported = || match constant {
            Some(_) => format!("constant type {ty}"),
            None => "uninitialized non-scalar".into(),
        };
        let ty::Adt(def, args) = *ty.kind() else {
            return Err(unsupported());
        };
        if !def.is_struct()
            || !def.did().is_local()
            || !args.is_empty()
            || !self.program.types.is_copy(ty)
        {
            return Err(unsupported());
        }
        let fields = &def.non_enum_variant().fields;
        let scalar_shape = fields.iter().all(|field| {
            let inner = field.ty(self.tcx, args).skip_normalization();
            self.scalar_width(inner).is_some() || wide_int(inner)
        });
        let constant_shape = constant.is_some() && self.constant_aggregate_type(ty, 0);
        if fields.is_empty() || !(scalar_shape || constant_shape) {
            return Err(unsupported());
        }
        let mut values = Vec::with_capacity(fields.len());
        if let Some(id) = constant {
            let value = self.tcx.const_eval_poly(id).map_err(|_| unsupported())?;
            if fields.len() == 1 {
                let field = &fields[rustc_abi::FieldIdx::ZERO];
                let inner = field.ty(self.tcx, args).skip_normalization();
                if !wide_int(inner) && self.scalar_width(inner).is_some() {
                    let width = self.scalar_width(inner).ok_or_else(unsupported)?;
                    let bits = value
                        .try_to_bits(Size::from_bits(width))
                        .ok_or_else(unsupported)?;
                    let value = self.render_scalar(inner, bits, width, &self.ty(inner)?)?;
                    return Ok(format!(
                        "{} {{ {}: {value} }}",
                        self.ty(ty)?,
                        ident(field.name)
                    ));
                }
            }
            let ConstValue::Indirect { alloc_id, offset } = value else {
                return Err(unsupported());
            };
            let GlobalAlloc::Memory(allocation) = self.tcx.global_alloc(alloc_id) else {
                return Err(unsupported());
            };
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let layout = self
                .tcx
                .layout_of(env.as_query_input(ty))
                .map_err(|_| unsupported())?;
            let allocation = allocation.inner();
            if constant_shape
                && let Some(rendered) =
                    self.allocation_aggregate(ty, allocation, offset.bytes_usize(), 0)
            {
                return Ok(rendered);
            }
            let base = offset.bytes_usize();
            for (index, field) in fields.iter().enumerate() {
                let inner = field.ty(self.tcx, args).skip_normalization();
                let start = base + layout.fields.offset(index).bytes_usize();
                let value = if wide_int(inner) {
                    self.render_wide_memory(allocation, start)
                        .ok_or_else(unsupported)?
                } else {
                    let width = self.scalar_width(inner).ok_or_else(unsupported)?;
                    let end = start + (width / 8) as usize;
                    let bytes =
                        allocation.inspect_with_uninit_and_ptr_outside_interpreter(start..end);
                    self.render_scalar(inner, self.decode(bytes), width, &self.ty(inner)?)?
                };
                values.push(format!("{}: {value}", ident(field.name)));
            }
        } else {
            for field in fields.iter() {
                let inner = field.ty(self.tcx, args).skip_normalization();
                let value = if wide_int(inner) {
                    "(0u64, 0u64)".to_owned()
                } else {
                    let width = self.scalar_width(inner).ok_or_else(unsupported)?;
                    self.render_scalar(inner, 0, width, &self.ty(inner)?)?
                };
                values.push(format!("{}: {value}", ident(field.name)));
            }
        }
        Ok(format!("{} {{ {} }}", self.ty(ty)?, values.join(", ")))
    }

    fn render_wide_memory(
        &self,
        allocation: &rustc_middle::mir::interpret::Allocation,
        start: usize,
    ) -> Option<String> {
        let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(start..start + 16);
        let bits = self.decode(bytes);
        Some(format!("({}u64, {}u64)", bits as u64, bits >> 64))
    }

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
        if let Some(local) = id.as_local()
            && tcx.def_kind(id) == hir::def::DefKind::Const
            && let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && inner.is_array()
            && let E::Lit(lit) = tcx.hir_body_owned_by(local).value.kind
            && let LitKind::ByteStr(bytes, _) = &lit.node
            && let bytes = bytes.as_byte_str()
            && !bytes.is_empty()
        {
            let values = bytes
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Ok(block(&[
                format!("let baBytes: {} = [{values}]", self.ty(*inner)?),
                "baBytes".into(),
            ]));
        }
        // Read literal string tables from expanded HIR. Each entry is a
        // reference, so decoding the array as raw scalar bytes would lose
        // the allocation backing each string.
        if let Some(local) = id.as_local()
            && matches!(
                tcx.def_kind(id),
                hir::def::DefKind::Const | hir::def::DefKind::Static { .. }
            )
            && !tcx.is_foreign_item(id)
            && !tcx.is_mutable_static(id)
            && let ty::Array(element, _) = ty.kind()
            && matches!(element.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str())
            && let E::Array(entries) = tcx.hir_body_owned_by(local).value.kind
            && !entries.is_empty()
        {
            let mut values = Vec::with_capacity(entries.len());
            for entry in entries {
                let E::Lit(lit) = entry.kind else {
                    return Err("nonliteral string table".into());
                };
                values.push(literal(&lit)?);
            }
            return Ok(format!("[{}]", values.join(", ")));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && inner.is_str()
            && !matches!(tcx.def_kind(id), hir::def::DefKind::Static { .. })
        {
            let Ok(ConstValue::Slice { alloc_id, meta }) = tcx.const_eval_poly(id) else {
                return Err("indirect string constant".into());
            };
            let GlobalAlloc::Memory(memory) = tcx.global_alloc(alloc_id) else {
                return Err("non-memory string constant".into());
            };
            let bytes = memory
                .inner()
                .get_bytes_strip_provenance(&tcx, alloc_range(Size::ZERO, Size::from_bytes(meta)))
                .map_err(|_| "unreadable string constant")?;
            return string_literal(std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?);
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && let ty::Slice(element) = inner.kind()
            && let Some(width) = self.scalar_width(*element)
            && !matches!(tcx.def_kind(id), hir::def::DefKind::Static { .. })
        {
            // The constant is a fat pointer in memory: an address whose bytes
            // hold the offset into the target allocation, then the length.
            let Ok(ConstValue::Indirect { alloc_id, offset }) = tcx.const_eval_poly(id) else {
                return Err("indirect slice constant".into());
            };
            let word = tcx.data_layout.pointer_size();
            let read = |alloc, start, size| match tcx.global_alloc(alloc) {
                GlobalAlloc::Memory(memory) => memory
                    .inner()
                    .get_bytes_strip_provenance(&tcx, alloc_range(start, size))
                    .map_err(|_| "unreadable slice constant"),
                _ => Err("non-memory slice constant"),
            };
            let meta = self.decode(read(alloc_id, offset + word, word)?) as u64;
            let (mut target, mut start) = (alloc_id, offset);
            for _ in 0..4 {
                let GlobalAlloc::Memory(memory) = tcx.global_alloc(target) else {
                    break;
                };
                let Some(&next) = memory.inner().provenance().ptrs().get(&start) else {
                    break;
                };
                // The provenance entry proves these bytes are an initialized
                // address; the interpreter refuses to read them as integers.
                let at = start.bytes_usize();
                let raw = memory
                    .inner()
                    .inspect_with_uninit_and_ptr_outside_interpreter(at..at + word.bytes_usize());
                let at = self.decode(raw) as u64;
                (target, start) = (next.alloc_id(), Size::from_bytes(at));
            }
            let per = (width / 8) as usize;
            let bytes = read(target, start, Size::from_bytes(meta * per as u64))?;
            let mut elements = Vec::with_capacity(meta as usize);
            for index in 0..meta as usize {
                let chunk = &bytes[index * per..(index + 1) * per];
                let suffix = if index == 0 && (element.is_integral() || element.is_char()) {
                    self.ty(*element)?
                } else {
                    String::new()
                };
                elements.push(self.render_scalar(*element, self.decode(chunk), width, &suffix)?);
            }
            return Ok(format!("[{}]", elements.join(", ")));
        }
        if self.scalar_width(ty).is_none() && self.array_shape(ty).is_none() {
            if !matches!(tcx.def_kind(id), hir::def::DefKind::Static { .. }) {
                return self.scalar_struct(ty, Some(id));
            }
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
        let GlobalAlloc::Memory(allocation) = tcx.global_alloc(alloc_id) else {
            return Err(format!("unshared constant {}", tcx.def_path_str(id)));
        };
        self.render_allocation(ty, allocation.inner(), offset.bytes_usize())
            .ok_or_else(|| format!("aggregate constant {}", tcx.def_path_str(id)))
    }

    pub(super) fn scalar_width(&self, ty: Ty<'tcx>) -> Option<u64> {
        if let Some(inner) = crate::types::nonzero_primitive(self.tcx, ty) {
            return self.scalar_width(inner);
        }
        match ty.kind() {
            ty::Bool | ty::Int(ty::IntTy::I8) | ty::Uint(ty::UintTy::U8) => Some(8),
            ty::Int(ty::IntTy::I16) | ty::Uint(ty::UintTy::U16) => Some(16),
            ty::Char
            | ty::Int(ty::IntTy::I32)
            | ty::Uint(ty::UintTy::U32)
            | ty::Float(ty::FloatTy::F32) => Some(32),
            ty::Int(ty::IntTy::I64) | ty::Uint(ty::UintTy::U64) | ty::Float(ty::FloatTy::F64) => {
                Some(64)
            }
            ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize) => {
                Some(self.tcx.data_layout.pointer_size().bits())
            }
            _ => None,
        }
    }

    fn array_shape(&self, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, usize)> {
        let ty::Array(inner, size) = ty.kind() else {
            return None;
        };
        let count = crate::types::array_len(self.tcx, *size)?;
        if count == 0 {
            return None;
        }
        match inner.kind() {
            ty::Tuple(fields)
                if fields.len() > 1
                    && fields
                        .iter()
                        .all(|field| self.scalar_width(field).is_some()) => {}
            _ => {
                self.scalar_width(*inner)?;
            }
        }
        Some((*inner, count.try_into().ok()?))
    }

    fn table_index(&self, expr: &Expr<'tcx>) -> bool {
        if !self.check.expr_ty(expr).is_integral() {
            return false;
        }
        match expr.kind {
            E::Path(_) | E::Lit(_) => true,
            E::Cast(value, _) => self.table_index(value),
            E::Binary(_, lhs, rhs) => self.table_index(lhs) && self.table_index(rhs),
            _ => false,
        }
    }

    // Only admit a table read as the unsafe operation. The table decoder
    // separately rejects mutable statics and non-scalar elements.
    pub(super) fn table_read(&self, expr: &Expr<'tcx>) -> bool {
        let E::MethodCall(_, table, [index], _) = expr.kind else {
            return false;
        };
        let E::Path(ref path) = table.kind else {
            return false;
        };
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return false;
        };
        let Some(imp) = self.tcx.impl_of_assoc(id) else {
            return false;
        };
        matches!(
            self.check.qpath_res(path, table.hir_id),
            Res::Def(
                hir::def::DefKind::Const | hir::def::DefKind::Static { .. },
                _
            )
        ) && self.check.expr_ty(table).is_array()
            && self.check.expr_ty(index).is_usize()
            && self.table_index(index)
            && self.tcx.item_name(id).as_str() == "get_unchecked"
            && matches!(
                self.tcx.def_kind(imp),
                hir::def::DefKind::Impl { of_trait: false }
            )
            && self
                .tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization()
                .is_slice()
    }

    pub(super) fn decode(&self, raw: &[u8]) -> u128 {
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

    pub(super) fn render_scalar(&self, ty: Ty<'tcx>, bits: u128, width: u64, suffix: &str) -> Code {
        if let Some(inner) = crate::types::nonzero_primitive(self.tcx, ty) {
            return self.render_scalar(inner, bits, width, suffix);
        }
        let signed = ((bits << (128 - width)) as i128) >> (128 - width);
        match ty.kind() {
            ty::Bool => Ok(if bits == 0 { "false" } else { "true" }.into()),
            ty::Int(_) => Ok(format!("({signed}{suffix})")),
            ty::Uint(_) | ty::Char => Ok(format!("{bits}{suffix}")),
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
        // The first row fixes the type of every integer column in Blood.
        let scalar = |field: Ty<'tcx>, offset: usize, first: bool| {
            let width = self.scalar_width(field)?;
            let end = offset + (width / 8) as usize;
            let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(offset..end);
            let suffix = if first && (field.is_integral() || field.is_char()) {
                self.ty(field).ok()?
            } else {
                String::new()
            };
            self.render_scalar(field, self.decode(bytes), width, &suffix)
                .ok()
        };
        if self.scalar_width(ty).is_some() {
            return scalar(ty, start, true);
        }
        let (inner, count) = self.array_shape(ty)?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let layout = self.tcx.layout_of(env.as_query_input(inner)).ok()?;
        let mut elements = Vec::with_capacity(count);
        for index in 0..count {
            let base = start + index * layout.size.bytes_usize();
            if let ty::Tuple(fields) = inner.kind() {
                // rustc may reorder fields. Read only the actual scalar bytes,
                // skipping padding and emitting fields in source order.
                let mut row = Vec::with_capacity(fields.len());
                for (column, field) in fields.iter().enumerate() {
                    let offset = base + layout.fields.offset(column).bytes_usize();
                    row.push(scalar(field, offset, index == 0)?);
                }
                elements.push(format!("({})", row.join(", ")));
            } else {
                elements.push(scalar(inner, base, index == 0)?);
            }
        }
        Some(format!("[{}]", elements.join(", ")))
    }
}
