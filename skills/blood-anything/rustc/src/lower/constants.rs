use super::*;
use rustc_abi::{Endian, Size};
use rustc_apfloat::{
    Float,
    ieee::{Double, Single},
};
use rustc_middle::mir::ConstValue;
use rustc_middle::mir::interpret::{AllocId, Allocation, GlobalAlloc, alloc_range};
use rustc_middle::ty::consts::ConstExt;

// Trait discovery and lowering must agree even when a bound is used
// exclusively inside the initializer, e.g. Wrapper::<T>::LIMIT.
pub(crate) enum ConstantExpr<'tcx> {
    Literal(String, Ty<'tcx>),
    Trait {
        owner: DefId,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    },
    Binary(hir::BinOpKind, Box<Self>, Box<Self>),
}

impl<'tcx> ConstantExpr<'tcx> {
    pub(crate) fn new(
        tcx: TyCtxt<'tcx>,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Result<Self, String> {
        Self::expand(tcx, id, args, &mut 64)
    }

    // Inherent constants have no trait operation of their own. Expand a
    // bounded tree of primitive arithmetic, substituting at each reference
    // so that trait leaves use the caller's parameters, not the impl's.
    fn expand(
        tcx: TyCtxt<'tcx>,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        remaining: &mut usize,
    ) -> Result<Self, String> {
        let unsupported = || format!("generic constant {}", tcx.def_path_str(id));
        let local = id.as_local().ok_or_else(unsupported)?;
        if args.len() != 1
            || tcx.generics_of(id).count() != 1
            || !matches!(args[0].as_type().map(|ty| ty.kind()), Some(ty::Param(_)))
        {
            return Err(unsupported());
        }
        let check = Checked {
            tcx,
            raw: tcx.typeck(local),
            args: Some(args),
        };
        let expr = tcx.hir_body_owned_by(local).value;
        Self::arithmetic(&check, expr, remaining)
    }

    fn arithmetic(
        check: &Checked<'tcx>,
        expr: &'tcx Expr<'tcx>,
        remaining: &mut usize,
    ) -> Result<Self, String> {
        *remaining = remaining
            .checked_sub(1)
            .ok_or("associated constant expansion limit")?;
        let ty = check.expr_ty(expr);
        if !ty.is_integral() || wide_int(ty) || !check.expr_adjustments(expr).is_empty() {
            return Err(format!("unsupported generic constant type {ty}"));
        }
        match expr.kind {
            E::Lit(lit) if matches!(lit.node, LitKind::Int(..)) => {
                Ok(Self::Literal(literal(&lit)?, ty))
            }
            E::Binary(op, left, right)
                if matches!(op.node, hir::BinOpKind::Add | hir::BinOpKind::Sub)
                    && check.type_dependent_def_id(expr.hir_id).is_none()
                    && check.expr_ty(left) == ty
                    && check.expr_ty(right) == ty =>
            {
                let left = Self::arithmetic(check, left, remaining)?;
                let right = Self::arithmetic(check, right, remaining)?;
                Ok(Self::Binary(op.node, Box::new(left), Box::new(right)))
            }
            E::Path(ref path)
                if let Res::Def(hir::def::DefKind::AssocConst, id) =
                    check.qpath_res(path, expr.hir_id) =>
            {
                let args = check.node_args(expr.hir_id);
                if let Some(owner) = check.tcx.trait_of_assoc(id) {
                    if args.len() != 1 || !matches!(args.type_at(0).kind(), ty::Param(_)) {
                        return Err("unsupported constant dispatch".into());
                    }
                    Ok(Self::Trait { owner, id, args })
                } else {
                    Self::expand(check.tcx, id, args, remaining)
                }
            }
            _ => Err("unsupported generic constant expression".into()),
        }
    }

    pub(crate) fn visit_bounds(&self, visit: &mut impl FnMut(Ty<'tcx>, DefId)) {
        match self {
            Self::Trait { owner, args, .. } => visit(args.type_at(0), *owner),
            Self::Binary(_, lhs, rhs) => {
                lhs.visit_bounds(visit);
                rhs.visit_bounds(visit);
            }
            Self::Literal(..) => {}
        }
    }

    fn render(self, lower: &mut Lower<'_, 'tcx>) -> Code {
        match self {
            Self::Literal(value, ty) => Ok(format!("{value}{}", lower.ty(ty)?)),
            Self::Trait { id, args, .. } => lower.constant_operation(id, args),
            Self::Binary(op, lhs, rhs) => {
                let left = lhs.render(lower)?;
                let right = rhs.render(lower)?;
                Ok(format!("({left} {} {right})", op.as_str()))
            }
        }
    }
}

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

    pub(super) fn enum_discriminant(&mut self, value: &'tcx Expr<'tcx>) -> Code {
        let source = self.check.expr_ty(value).peel_refs();
        let def = source.ty_adt_def().ok_or("enum discriminant")?;
        if !def.is_enum() || def.variants().is_empty() {
            return Err("enum discriminant".into());
        }
        let mut arms = Vec::new();
        for (index, discr) in def.discriminants(self.tcx) {
            let variant = def.variant(index);
            let name = ident(variant.name);
            let pattern = if variant.fields.is_empty() {
                format!(".{name}")
            } else {
                format!(".{name} {{ .. }}")
            };
            let (repr, signed) = discr.ty.int_size_and_signed(self.tcx);
            let bits = if signed {
                repr.sign_extend(discr.val) as u128
            } else {
                discr.val
            };
            arms.push(format!(
                "{pattern} => ({}u64, {}u64)",
                bits as u64,
                (bits >> 64) as u64
            ));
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

    // A concrete impl on a generic ADT can have a flag independent of all
    // substitutions. Only prune branches when rustc can prove its value.
    pub(super) fn associated_bool(&self, id: DefId, expr: &Expr<'tcx>) -> Option<bool> {
        let args = self.check.node_args(expr.hir_id);
        if !self.check.expr_ty(expr).is_bool()
            || !args.has_non_region_param()
            || args.has_escaping_bound_vars()
            || self.tcx.trait_of_assoc(id).is_none()
            || !args.type_at(0).is_adt()
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
        self.tcx
            .const_eval_resolve(env, constant, expr.span)
            .ok()?
            .try_to_bool()
    }

    pub(super) fn local_impl_constant(
        &self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Option<ConstValue> {
        let tr = self.tcx.trait_of_assoc(id)?;
        if !tr.is_local() {
            return None;
        }
        let (item, site) = self.coherent_impl_item(tr, id, args)?;
        if !self.tcx.defaultness(item).is_final() {
            return None;
        }
        let value = rustc_middle::mir::UnevaluatedConst::new(item, site);
        let env = ty::TypingEnv::post_analysis(self.tcx, self.inline_root);
        self.tcx.const_eval_resolve(env, value, self.tcx.def_span(item)).ok()
    }

    pub(super) fn associated_constant(&mut self, id: DefId, expr: &'tcx Expr<'tcx>) -> Code {
        let args = self.check.node_args(expr.hir_id);
        if args.has_non_region_param() || args.has_escaping_bound_vars() {
            if self.tcx.trait_of_assoc(id).is_none() {
                return ConstantExpr::new(self.tcx, id, args)?.render(self);
            }
            if self.key.scalar_fallback() && args.type_at(0).is_numeric()
                && !args.has_escaping_bound_vars() && self.check.expr_ty(expr).is_numeric()
            {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
                if let Ok(value) = self.tcx.const_eval_resolve(env, constant, expr.span) {
                    return self.render_constant(self.check.expr_ty(expr), value);
                }
            }
            if args.type_at(0).is_adt() && !args.has_escaping_bound_vars() {
                let ty = self.check.expr_ty(expr);
                if ty.is_adt() {
                    return self.record_constant(id, args, ty);
                }
                if let Some(value) = self.associated_bool(id, expr) {
                    return Ok(value.to_string());
                }
                if self.inline_depth > 0 && ty.is_integral() {
                    // Substitution puts generic arguments in the outer caller's
                    // parameter space, even through several layers of helpers.
                    let env = ty::TypingEnv::post_analysis(self.tcx, self.inline_root);
                    let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
                    if let Ok(value) = self.tcx.const_eval_resolve(env, constant, expr.span) {
                        return self.render_constant(ty, value);
                    }
                    if let Some(value) = self.local_impl_constant(id, args) {
                        return self.render_constant(ty, value);
                    }
                }
            }
            return self.constant_operation(id, args);
        }
        // Preserve the concrete type arguments of e.g. Wrapper::<u16>::TABLE.
        // Ordinary non-scalar constants use the same path as free constants.
        let ty = self.check.expr_ty(expr);
        let instantiated = (matches!(ty.kind(), ty::Adt(..) | ty::Tuple(..) | ty::Array(..))
            || crate::types::shared_str(ty)
            || self.table_element(ty).is_some())
            && args.types().next().is_some()
            && args.consts().next().is_none();
        if !ty.is_primitive() && !instantiated {
            return self.constant(self.resolve(id, expr.hir_id));
        }
        if args.len() != self.tcx.generics_of(id).count() {
            return Err(format!("generic constant {}", self.tcx.def_path_str(id)));
        }
        self.ty(ty)?;
        let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
        let value = self
            .tcx
            .const_eval_resolve(ty::TypingEnv::fully_monomorphized(), constant, expr.span)
            .map_err(|_| format!("unevaluated constant {}", self.tcx.def_path_str(id)))?;
        self.render_constant(ty, value)
    }

    // A generic aggregate has no concrete layout for CTFE. Use the initializer
    // selected by rustc only when it is an integer-literal record or a unit
    // enum variant, so no computation or dispatch depends on the caller's
    // generic arguments.
    fn record_constant(&self, id: DefId, args: ty::GenericArgsRef<'tcx>, ty: Ty<'tcx>) -> Code {
        let unsupported = || format!("generic constant {}", self.tcx.def_path_str(id));
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let def = ty.ty_adt_def().ok_or_else(unsupported)?;
        if !(def.is_struct() || def.is_enum())
            || ty.needs_drop(tcx, env)
            || !def.did().is_local()
        {
            return Err(unsupported());
        }
        let instance = ty::Instance::try_resolve(tcx, env, id, args)
            .ok()
            .flatten()
            .ok_or_else(unsupported)?;
        let local = instance.def_id().as_local().ok_or_else(unsupported)?;
        if tcx.impl_of_assoc(instance.def_id()).is_none() {
            return Err(unsupported());
        }
        let check = Checked {
            tcx,
            raw: tcx.typeck(local),
            args: Some(instance.args),
        };
        let expr = tcx.hir_body_owned_by(local).value;
        if def.is_enum() {
            let E::Path(ref path) = expr.kind else {
                return Err(unsupported());
            };
            if check.expr_ty(expr) != ty || !check.expr_adjustments(expr).is_empty() {
                return Err(unsupported());
            }
            let variant_id = match check.qpath_res(path, expr.hir_id) {
                Res::Def(hir::def::DefKind::Variant, variant_id) => variant_id,
                Res::Def(
                    hir::def::DefKind::Ctor(hir::def::CtorOf::Variant, hir::def::CtorKind::Const),
                    ctor_id,
                ) => tcx.parent(ctor_id),
                _ => return Err(unsupported()),
            };
            let Some(variant) = def
                .variants()
                .iter()
                .find(|variant| variant.def_id == variant_id)
            else {
                return Err(unsupported());
            };
            if !variant.fields.is_empty() {
                return Err(unsupported());
            }
            return self.constant_adt(ty, def, variant, Vec::new());
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = expr.kind else {
            return Err(unsupported());
        };
        if check.expr_ty(expr) != ty || fields.len() != def.non_enum_variant().fields.len() {
            return Err(unsupported());
        }
        let mut entries = Vec::new();
        for field in fields {
            let E::Lit(lit) = field.expr.kind else {
                return Err(unsupported());
            };
            let inner = check.expr_ty(field.expr);
            if !matches!(lit.node, LitKind::Int(..))
                || !inner.is_integral()
                || wide_int(inner)
                || !check.expr_adjustments(field.expr).is_empty()
            {
                return Err(unsupported());
            }
            entries.push(format!(
                "{}: {}{}",
                ident(field.ident),
                literal(&lit)?,
                self.ty(inner)?
            ));
        }
        Ok(format!(
            "{} {{ {} }}",
            self.constructor_ty(ty)?,
            entries.join(", ")
        ))
    }

    fn table_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Ref(_, inner, hir::Mutability::Not) = *ty.kind() else {
            return None;
        };
        let ty::Slice(element) = *inner.kind() else {
            return None;
        };
        let unit_enum = matches!(element.kind(), ty::Adt(def, _) if def.is_enum()
            && def.variants().iter().all(|variant| variant.fields.is_empty())
            && self.program.types.is_copy(element));
        (element.is_primitive()
            || crate::types::shared_str(element)
            || unit_enum
            || self.program.types.is_copy(element))
        .then_some(element)
    }

    // Inline tables need a common backing type for slice fields of different
    // lengths. Keep the storage alive for the whole loop, not just one row.
    pub(super) fn owned_table_type(&self, array: Ty<'tcx>) -> Result<Option<String>, String> {
        let ty::Array(row, length) = *array.kind() else {
            return Ok(None);
        };
        let ty::Tuple(fields) = row.kind() else {
            return Ok(None);
        };
        if !fields.iter().any(|field| self.table_element(field).is_some()) {
            return Ok(None);
        }
        let length = length.try_to_target_usize(self.tcx).ok_or("table length")?;
        let fields = fields.iter().map(|field| {
            if let Some(element) = self.table_element(field) {
                Ok(format!("Vec<{}>", self.ty(element)?))
            } else {
                self.ty(field)
            }
        }).collect::<Result<Vec<_>, String>>()?;
        let comma = if fields.len() == 1 { "," } else { "" };
        Ok(Some(format!("[({}{comma}); {length}]", fields.join(", "))))
    }

    // A static record of scalar fields has no shared state even when its
    // declaration lacks Copy. Keep references, unions and Drop types out
    // of this path and let rustc destructure the original padded storage.
    fn scalar_static_record(&self, ty: Ty<'tcx>, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        let plain = |member| self.scalar_width(member).is_some()
            || self.scalar_static_record(member, depth + 1);
        match *ty.kind() {
            ty::Adt(def, args) if def.did().is_local() && def.is_struct()
                && args.is_empty() && !def.has_dtor(self.tcx) => {
                def.all_fields().all(|field| plain(field.ty(self.tcx, args).skip_normalization()))
            }
            ty::Tuple(fields) if depth > 0 => fields.iter().all(plain),
            _ => false,
        }
    }

    // A unit variant value carries no owned payload even when other variants
    // of its type do. Duplicating that tag cannot run a destructor, move heap
    // ownership or observe an address in Blood's reference-erased semantics,
    // so it is a safe constant for both by-value constants and shared statics.
    fn unit_variant_constant(&self, ty: Ty<'tcx>, value: ConstValue) -> Option<String> {
        let ty::Adt(def, _) = *ty.kind() else {
            return None;
        };
        if !def.is_enum() || def.has_dtor(self.tcx) {
            return None;
        }
        let parts = self
            .tcx
            .try_destructure_mir_constant_for_user_output(value, ty)?;
        let variant = def.variant(parts.variant?);
        if !variant.fields.is_empty() {
            return None;
        }
        self.constant_adt(ty, def, variant, Vec::new()).ok()
    }

    pub(super) fn render_constant(&self, ty: Ty<'tcx>, value: ConstValue) -> Code {
        let env = ty::TypingEnv::fully_monomorphized();
        let ty = self
            .tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .map_err(|_| format!("constant type {ty}"))?;
        if ty.has_non_region_param() || ty.has_escaping_bound_vars() || ty.needs_drop(self.tcx, env)
        {
            return Err(format!("constant type {ty}"));
        }
        // Bound expansion before asking rustc to allocate a field per element.
        // Even a tiny allocation can contain billions of zero-sized values.
        let mut remaining = 100_000;
        self.constant_value(ty, value, &mut remaining)
    }

    // Ask the interpreter for fields in declaration order and only the active
    // variant. This also handles scalar ABI newtypes, niches and padded rows.
    fn constant_value(&self, ty: Ty<'tcx>, value: ConstValue, remaining: &mut usize) -> Code {
        let unsupported = || format!("constant type {ty}");
        if wide_int(ty) {
            let bits = value
                .try_to_bits(Size::from_bits(128))
                .ok_or_else(unsupported)?;
            return Ok(format!("({}u64, {}u64)", bits as u64, bits >> 64));
        }
        if let Some(width) = self.scalar_width(ty) {
            let bits = value
                .try_to_bits(Size::from_bits(width))
                .ok_or_else(unsupported)?;
            return self.render_scalar(ty, bits, width, &self.ty(ty)?);
        }
        if crate::types::shared_str(ty) {
            return self.text_literal(value);
        }
        if let Some(element) = self.table_element(ty) {
            let (alloc_id, start, count) = self.constant_slice(value)?;
            if count == 0 {
                // A view of a block-local empty array cannot escape the block.
                return Ok(format!("Vec<{}>.new()", self.ty(element)?));
            }
            if !crate::types::shared_str(element) {
                // Let rustc project elements at the slice offset. In particular
                // an enum tag need not be the ordinal of its variant.
                let array = Ty::new_array(self.tcx, element, count);
                let storage = ConstValue::Indirect { alloc_id, offset: start };
                return self.constant_value(array, storage, remaining);
            }
            let count = usize::try_from(count).map_err(|_| "constant array too large")?;
            *remaining = remaining
                .checked_sub(count)
                .ok_or("constant array too large")?;
            let stride = self.tcx.data_layout.pointer_size() * 2;
            let mut entries = Vec::with_capacity(count);
            for index in 0..count {
                let offset = start + stride * index as u64;
                entries.push(self.text_literal(ConstValue::Indirect { alloc_id, offset })?);
            }
            return Ok(format!("[{}]", entries.join(", ")));
        }
        match *ty.kind() {
            ty::Array(_, len) => {
                let count = len.try_to_target_usize(self.tcx).ok_or_else(unsupported)?;
                if count > *remaining as u64 {
                    return Err("constant array too large".into());
                }
                if count == 0 {
                    return Ok(block(&[
                        format!("let baEmpty: {} = []", self.ty(ty)?),
                        "baEmpty".into(),
                    ]));
                }
            }
            ty::Tuple(_) => (),
            ty::Adt(def, _) if def.is_phantom_data() => return Ok("()".into()),
            ty::Adt(def, _) if !def.is_union() => (),
            _ => return Err(unsupported()),
        }
        let parts = self
            .tcx
            .try_destructure_mir_constant_for_user_output(value, ty)
            .ok_or_else(unsupported)?;
        *remaining = remaining
            .checked_sub(parts.fields.len())
            .ok_or_else(unsupported)?;
        let fields = parts
            .fields
            .iter()
            .map(|&(val, field_ty)| self.constant_value(field_ty, val, remaining))
            .collect::<Result<Vec<_>, _>>()?;
        match *ty.kind() {
            ty::Array(..) => Ok(format!("[{}]", fields.join(", "))),
            ty::Tuple(_) if fields.len() == 1 => {
                Ok(format!("(BaTuple1 {{ field0: {} }})", fields[0]))
            }
            ty::Tuple(_) => Ok(format!("({})", fields.join(", "))),
            ty::Adt(..) if self.program.types.integer_range(ty) => {
                Ok(format!("({})", fields.join(", ")))
            }
            ty::Adt(def, _) => {
                let variant = def.variant(parts.variant.ok_or_else(unsupported)?);
                self.constant_adt(ty, def, variant, fields)
            }
            _ => Err(unsupported()),
        }
    }

    fn text_memory(&self, id: AllocId) -> Result<&'tcx Allocation, String> {
        match self.tcx.global_alloc(id) {
            GlobalAlloc::Memory(allocation) => Ok(allocation.inner()),
            GlobalAlloc::Static(def)
                if !self.tcx.is_foreign_item(def) && !self.tcx.is_mutable_static(def) =>
            {
                self.tcx
                    .eval_static_initializer(def)
                    .map(|allocation| allocation.inner())
                    .map_err(|_| "unevaluated text storage".into())
            }
            _ => Err("unsupported text storage".into()),
        }
    }

    // Follow exactly one wide pointer, preserving the offset of subslices.
    // The metadata counts elements (bytes for str).
    fn constant_slice(&self, value: ConstValue) -> Result<(AllocId, Size, u64), String> {
        let (alloc_id, offset) = match value {
            ConstValue::Slice { alloc_id, meta } => return Ok((alloc_id, Size::ZERO, meta)),
            ConstValue::Indirect { alloc_id, offset } => (alloc_id, offset),
            _ => return Err("invalid text constant".into()),
        };
        let allocation = self.text_memory(alloc_id)?;
        let word = self.tcx.data_layout.pointer_size();
        if offset + word * 2 > allocation.size() {
            return Err("truncated text pointer".into());
        }
        let len = allocation
            .read_scalar(&self.tcx, alloc_range(offset + word, word), false)
            .map_err(|_| "unreadable text length")?
            .to_target_usize(&self.tcx)
            .discard_err()
            .ok_or("invalid text length")?;
        // Empty slices can have a dangling pointer without provenance.
        if len == 0 {
            return Ok((alloc_id, offset, 0));
        }
        let (provenance, start) = allocation
            .read_scalar(&self.tcx, alloc_range(offset, word), true)
            .map_err(|_| "unreadable text pointer")?
            .to_pointer(&self.tcx)
            .into_pointer_or_addr()
            .map_err(|_| "missing text storage")?
            .prov_and_relative_offset();
        Ok((provenance.alloc_id(), start, len))
    }

    pub(super) fn text_literal(&self, value: ConstValue) -> Code {
        let (id, start, len) = self.constant_slice(value)?;
        if len == 0 {
            return string_literal("");
        }
        let memory = self.text_memory(id)?;
        let size = Size::from_bytes(len);
        if start + size > memory.size() {
            return Err("truncated string constant".into());
        }
        let bytes = memory
            .get_bytes_strip_provenance(&self.tcx, alloc_range(start, size))
            .map_err(|_| "unreadable string constant")?;
        string_literal(std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?)
    }

    fn constant_adt(
        &self,
        ty: Ty<'tcx>,
        def: ty::AdtDef<'tcx>,
        variant: &ty::VariantDef,
        fields: Vec<String>,
    ) -> Code {
        let mut name = self.ty(ty)?;
        if def.is_enum() {
            name.push('.');
            name.push_str(&ident(variant.name));
            if fields.is_empty() {
                return Ok(name);
            }
            if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                || result_parts(self.tcx, ty).is_some()
            {
                return Ok(format!("{name}({})", fields.join(", ")));
            }
        }
        // Only construct nominal types for which the driver emits
        // the original fields. Builtins like Cell use a different layout.
        let external = self.program.types.external_definitions.borrow();
        if !def.did().is_local() && !external.contains_key(&def.did()) {
            return Err(format!("constant type {ty}"));
        }
        let named = variant
            .fields
            .iter()
            .zip(fields)
            .map(|(field, val)| format!("{}: {val}", ident(field.name)))
            .collect::<Vec<_>>();
        Ok(format!("({name} {{ {} }})", named.join(", ")))
    }

    // An uninitialized Rust local only needs a placeholder until the first
    // assignment, which rustc guarantees precedes every read.
    pub(super) fn copy_adt_placeholder(&self, ty: Ty<'tcx>) -> Code {
        let ty::Adt(def, args) = *ty.kind() else {
            return Err("uninitialized non-scalar".into());
        };
        if !def.did().is_local() || !args.is_empty() || !self.program.types.is_copy(ty) {
            return Err("uninitialized non-scalar".into());
        }
        if def.is_enum() {
            // Use a real unit variant. Zero need not be a valid discriminant.
            let unit = def
                .variants()
                .iter()
                .find(|v| v.ctor_kind() == Some(hir::def::CtorKind::Const))
                .ok_or("uninitialized non-scalar")?;
            return self.constant_adt(ty, def, unit, Vec::new());
        }
        if !def.is_struct() || def.non_enum_variant().fields.is_empty() {
            return Err("uninitialized non-scalar".into());
        }
        let mut values = Vec::new();
        for field in &def.non_enum_variant().fields {
            let inner = field.ty(self.tcx, args).skip_normalization();
            let value = if wide_int(inner) {
                "(0u64, 0u64)".to_owned()
            } else {
                let width = self.scalar_width(inner).ok_or("uninitialized non-scalar")?;
                self.render_scalar(inner, 0, width, &self.ty(inner)?)?
            };
            values.push(format!("{}: {value}", ident(field.name)));
        }
        Ok(format!("{} {{ {} }}", self.ty(ty)?, values.join(", ")))
    }

    // Reading a Copy element of a static array field does not copy the
    // enclosing struct. Use rustc's field offset, including any padding.
    pub(super) fn static_table_field(&self, table: &'tcx Expr<'tcx>) -> Option<String> {
        let E::Field(base, _) = table.kind else {
            return None;
        };
        let E::Path(ref path) = base.kind else {
            return None;
        };
        let Res::Def(hir::def::DefKind::Static { .. }, id) =
            self.check.qpath_res(path, base.hir_id)
        else {
            return None;
        };
        let tcx = self.tcx;
        let owner = self.check.expr_ty(base);
        let ty::Adt(def, _) = owner.kind() else {
            return None;
        };
        if !def.is_struct()
            || tcx.is_foreign_item(id)
            || tcx.is_mutable_static(id)
            || owner != self.check.expr_ty_adjusted(base)
        {
            return None;
        }
        let field = self.check.expr_ty(table);
        self.array_shape(field)?;
        let env = ty::TypingEnv::fully_monomorphized();
        let layout = tcx.layout_of(env.as_query_input(owner)).ok()?;
        let index = self.check.field_index(table.hir_id);
        let offset = layout.fields.offset(index.as_usize()).bytes_usize();
        let allocation = tcx.eval_static_initializer(id).ok()?;
        self.render_allocation(field, allocation.inner(), offset)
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
            if self.scalar_width(ty).is_none() && self.array_shape(ty).is_none() {
                let value = ConstValue::Indirect {
                    alloc_id: tcx.reserve_and_set_memory_alloc(allocation),
                    offset: Size::ZERO,
                };
                if let Some(unit) = self.unit_variant_constant(ty, value) {
                    return Ok(unit);
                }
                if !self.program.types.is_copy(ty) && !self.scalar_static_record(ty, 0) {
                    return Err(format!("constant type {ty}"));
                }
                return self.render_constant(ty, value);
            }
            return self
                .render_allocation(ty, allocation.inner(), 0)
                .ok_or_else(|| format!("aggregate static {}", tcx.def_path_str(id)));
        }
        let value = tcx
            .const_eval_poly(id)
            .map_err(|_| format!("unevaluated constant {}", tcx.def_path_str(id)))?;
        // Keep the compact first-row suffixes for flat numeric tables.
        if self.array_shape(ty).is_none() {
            if let Some(unit) = self.unit_variant_constant(ty, value) {
                return Ok(unit);
            }
            return self.render_constant(ty, value);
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
            let suffix = if first {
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

impl<'tcx> Lower<'_, 'tcx> {
    // Integral-to-fieldless-enum transmute is defined only for bit patterns
    // of explicit discriminants. rustc proves equal layout for the intrinsic;
    // here we additionally require the exact repr(usize) contract and emit a
    // discriminant check. An invalid pattern is Rust UB, so the Blood trap is
    // a sound refinement rather than an invented enum value.
    pub(super) fn checked_enum_transmute(
        &mut self,
        value: &'tcx Expr<'tcx>,
        source: Ty<'tcx>,
        dest: Ty<'tcx>,
    ) -> Code {
        let def = dest.ty_adt_def().ok_or("enum transmute target")?;
        let width = self.scalar_width(source).ok_or("enum transmute width")?;
        let suffix = value.hir_id.local_id.as_u32();
        let input = self.unique_local(format!("baEnumBits{suffix}"));
        let typed = self.ty(source)?;
        let enum_ty = self.ty(dest)?;
        let mut arms = Vec::new();
        for (index, discr) in def.discriminants(self.tcx) {
            let literal = self.render_scalar(source, discr.val, width, &typed)?;
            let variant = ident(def.variant(index).name);
            arms.push(format!("{literal} => {enum_ty}.{variant}"));
        }
        arms.push("_ => { assert false }".into());
        Ok(block(&[
            format!("let {input}: {typed} = {}", self.expr(value)?),
            format!("match {input} {{ {} }}", arms.join(", ")),
        ]))
    }
}
