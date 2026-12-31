use super::*;
use crate::program::scalar_width;
use crate::types::{trait_includes, trait_name};

// The primitive ToPrimitive implementations and NumCast::from are in
// num-traits 0.2.19 src/cast.rs. Check rustc's source fingerprint as well
// as the path: a different dependency can export the same trait name.

fn canonical_path(tcx: TyCtxt<'_>, id: DefId, expected: &[&str]) -> bool {
    let names: Vec<_> = tcx
        .def_path(id)
        .data
        .iter()
        .filter_map(|part| part.data.get_opt_name())
        .map(|name| name.as_str().to_owned())
        .collect();
    names == expected
}

fn num_cast_method(tcx: TyCtxt<'_>, method: DefId) -> bool {
    if method.is_local()
        || tcx
            .opt_item_name(method)
            .is_none_or(|name| name.as_str() != "from")
        || tcx.crate_name(method.krate).as_str() != "num_traits"
        || !canonical_path(tcx, method, &["cast", "NumCast", "from"])
    {
        return false;
    }
    verified_cast_source(tcx, method)
}

fn verified_cast_source(tcx: TyCtxt<'_>, method: DefId) -> bool {
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(method).lo());
    matches!(
        file.src_hash.to_string().as_str(),
        "md5=f1413f80ce59fae1ad21a217017e52b2"
            | "sha256=d2c9337163c3d594a701bfce21aec56571625fa0117f970f14fd82dcc4504bf6"
    )
}

fn num_cast_free(tcx: TyCtxt<'_>, function: DefId) -> bool {
    if function.is_local()
        || tcx.crate_name(function.krate).as_str() != "num_traits"
        || !canonical_path(tcx, function, &["cast", "cast"])
    {
        return false;
    }
    verified_cast_source(tcx, function)
}

// `num::cast` is a re-exported free function whose whole semantics is the
// NumCast::from call in its body. Recover that trait method from rustc MIR
// instead of assuming a particular re-export path in the caller crate.
pub(crate) fn num_cast_free_method(tcx: TyCtxt<'_>, function: DefId) -> Option<DefId> {
    if !num_cast_free(tcx, function) || !tcx.is_mir_available(function) {
        return None;
    }
    let body = tcx.optimized_mir(function);
    for data in body.basic_blocks.iter() {
        let rustc_middle::mir::TerminatorKind::Call { func, .. } = &data.terminator().kind else {
            continue;
        };
        let ty::FnDef(method, _) = *func.ty(&body.local_decls, tcx).kind() else {
            continue;
        };
        if num_cast_method(tcx, method) {
            return Some(method);
        }
    }
    None
}

fn numeric(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    ty.is_numeric()
        && scalar_width(tcx, ty).is_some()
        && (!matches!(
            ty.kind(),
            ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize)
        ) || tcx.data_layout.pointer_size().bits() == 64)
}

fn number_name(ty: Ty<'_>) -> String {
    match ty.kind() {
        ty::Int(ty::IntTy::Isize) => "i64".into(),
        ty::Uint(ty::UintTy::Usize) => "u64".into(),
        _ => ty.to_string(),
    }
}

// Only call with a bound scalar. The guards and the conversion can read it
// more than once, whereas Rust evaluates the original argument exactly once.
fn convert(tcx: TyCtxt<'_>, from: Ty<'_>, to: Ty<'_>, value: &str) -> String {
    let source = number_name(from);
    let target = number_name(to);
    let converted = if source == target {
        value.to_owned()
    } else {
        format!("{value}.to_{target}()")
    };
    let some = format!("Option<{target}>.Some({converted})");
    if to.is_floating_point() || source == target {
        return some;
    }
    let bits = scalar_width(tcx, to).unwrap();
    let upper = 1i128 << (bits - to.is_signed() as u64);
    let lower = if to.is_signed() { -upper } else { 0 };
    let width = scalar_width(tcx, from).unwrap();
    let guard = if from.is_floating_point() {
        // Values truncate toward zero. When MIN - 1 isn't representable
        // there is no representable fraction below MIN either. Both ordered
        // comparisons must succeed so NaN is never converted to an integer.
        let low = if width > bits || !to.is_signed() {
            format!("{value} > {}.0{source}", lower - 1)
        } else {
            format!("{value} >= {lower}.0{source}")
        };
        format!("{low} && {value} < {upper}.0{source}")
    } else {
        let source_upper = 1i128 << (width - from.is_signed() as u64);
        let mut tests = Vec::new();
        if from.is_signed() && -source_upper < lower {
            tests.push(format!("{value} >= {lower}{source}"));
        }
        if source_upper > upper {
            tests.push(format!("{value} < {upper}{source}"));
        }
        if tests.is_empty() {
            return some;
        }
        tests.join(" && ")
    };
    format!("if {guard} {{ {some} }} else {{ Option<{target}>.None }}")
}

// A nested channel already has a local trait witness for its constants.
// Add only the conversions the body actually uses to that same witness.
pub(crate) fn num_cast_impl<'tcx>(
    tcx: TyCtxt<'tcx>,
    operation: &Operation<'tcx>,
    channel: Ty<'tcx>,
) -> Option<String> {
    let (from, to) = match operation.name.as_str() {
        "baToF64" if to_f64_method(tcx, operation.method) => (channel, tcx.types.f64),
        "baNumCastSelf" => (channel, channel),
        "baNumCastToI32" => (channel, tcx.types.i32),
        "baNumCastToUsize" => (channel, tcx.types.usize),
        "baNumCastToF32" => (channel, tcx.types.f32),
        "baNumCastFromI32" => (tcx.types.i32, channel),
        "baNumCastFromUsize" => (tcx.types.usize, channel),
        "baNumCastFromF32" => (tcx.types.f32, channel),
        "baNumCastFromF64" => (tcx.types.f64, channel),
        _ => return None,
    };
    if !(num_cast_method(tcx, operation.method) || to_f64_method(tcx, operation.method))
        || !numeric(tcx, channel)
    {
        return None;
    }
    let declaration = operation.declaration.replace("Self", &number_name(channel));
    let body = convert(tcx, from, to, "arg0");
    Some(format!("{declaration} {{ {body} }}"))
}

fn to_f64_method(tcx: TyCtxt<'_>, method: DefId) -> bool {
    !method.is_local()
        && tcx.crate_name(method.krate).as_str() == "num_traits"
        && tcx.def_path_str(method) == "num_traits::ToPrimitive::to_f64"
        && verified_cast_source(tcx, method)
}

fn to_f32_method(tcx: TyCtxt<'_>, method: DefId) -> bool {
    !method.is_local()
        && tcx.crate_name(method.krate).as_str() == "num_traits"
        && tcx.def_path_str(method) == "num_traits::ToPrimitive::to_f32"
        && verified_cast_source(tcx, method)
}

impl<'tcx> Lower<'_, 'tcx> {
    // to_f32 and to_f64 on a concrete number are a plain widening or rounding
    // cast that always succeeds.
    pub(super) fn concrete_to_float(&mut self, method: DefId, value: &'tcx Expr<'tcx>) -> Option<Code> {
        let tcx = self.tcx;
        let to = if to_f64_method(tcx, method) {
            tcx.types.f64
        } else if to_f32_method(tcx, method) {
            tcx.types.f32
        } else {
            return None;
        };
        let from = self.check.expr_ty(value).peel_refs();
        if !from.is_floating_point() || !numeric(tcx, from) {
            return None;
        }
        let local = self.unique_local(format!("baToFloat{}", value.hir_id.local_id.as_u32()));
        Some(self.expr(value).map(|arg| {
            block(&[
                format!("let {local}: {} = {arg}", number_name(from)),
                convert(tcx, from, to, &local),
            ])
        }))
    }

    pub(super) fn nested_to_f64(&mut self, method: DefId, value: &'tcx Expr<'tcx>) -> Option<Code> {
        let channel = self.check.expr_ty(value);
        if !self.program.functions[&self.key]
            .nested_projections
            .contains_key(&channel)
            || !to_f64_method(self.tcx, method)
            || !matches!(self.check.expr_ty_adjusted(value).kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == channel)
        {
            return None;
        }
        self.channel_conversion(method, value, channel, "baToF64", "Self", "f64")
    }

    pub(super) fn num_cast(
        &mut self,
        e: &'tcx Expr<'tcx>,
        method: DefId,
        args: ty::GenericArgsRef<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        if args.len() != 2 {
            return None;
        }
        let (method, to, from) = if num_cast_method(tcx, method) {
            (method, args[0].as_type()?, args[1].as_type()?)
        } else {
            (num_cast_free_method(tcx, method)?, args[1].as_type()?, args[0].as_type()?)
        };
        if self.check.expr_ty(value) != from || !self.check.expr_adjustments(value).is_empty() {
            return None;
        }
        if numeric(tcx, from) && numeric(tcx, to) {
            let local = self.unique_local(format!("baNumCast{}", e.hir_id.local_id.as_u32()));
            return Some(self.expr(value).map(|arg| {
                block(&[
                    format!("let {local}: {} = {arg}", number_name(from)),
                    convert(tcx, from, to, &local),
                ])
            }));
        }

        // NumCast::from::<T> for T is reflexive only for the primitive
        // implementations. Preserve the operation for a caller's witness.
        let (channel, name, input, output) = if from == to
            && (matches!(from.kind(), ty::Param(_)) || self.named_projection(from))
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), from)
        {
            (from, "baNumCastSelf", "Self", "Self")
        } else if to == tcx.types.i32 {
            (from, "baNumCastToI32", "Self", "i32")
        } else if to == tcx.types.f32 {
            (from, "baNumCastToF32", "Self", "f32")
        } else if to == tcx.types.usize && numeric(tcx, to) {
            (from, "baNumCastToUsize", "Self", "u64")
        } else if from == tcx.types.i32 {
            (to, "baNumCastFromI32", "i32", "Self")
        } else if from == tcx.types.usize && numeric(tcx, from) {
            (to, "baNumCastFromUsize", "u64", "Self")
        } else if from == tcx.types.f32 {
            (to, "baNumCastFromF32", "f32", "Self")
        } else if from == tcx.types.f64 {
            (to, "baNumCastFromF64", "f64", "Self")
        } else {
            return None;
        };
        self.channel_conversion(method, value, channel, name, input, output)
    }

    fn channel_conversion(
        &mut self,
        method: DefId,
        value: &'tcx Expr<'tcx>,
        channel: Ty<'tcx>,
        name: &str,
        input: &str,
        output: &str,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let f = &self.program.functions[&self.key];
        let conversion_trait = tcx.trait_of_assoc(method)?;
        let (owner, parameter) =
            if let Some(&(Some(owner), ref parameter)) = f.nested_projections.get(&channel) {
                (owner, parameter.clone())
            } else if matches!(channel.kind(), ty::Param(_)) || name == "baNumCastSelf" {
                if !self.trait_bound_proven(conversion_trait, channel) {
                    return None;
                }
                if matches!(channel.kind(), ty::Alias(..)) {
                    // Dispatch on the projection. The outer owner's
                    // conversion from Self has a different input.
                    self.propagated_refs
                        .borrow_mut()
                        .push(ty::TraitRef::new(tcx, conversion_trait, [channel]));
                }
                (conversion_trait, self.ty(channel).ok()?)
            } else {
                return None;
            };
        // Never substitute a numeric cast for a user-defined conversion.
        let implementations = self.program.types.all_trait_impls.get(&owner);
        if !trait_includes(tcx, owner, conversion_trait)
            || tcx
                .associated_items(owner)
                .in_definition_order()
                .any(|item| item.name().as_str() == name)
        {
            return Some(Err("unsupported channel conversion".into()));
        }
        if let Some(implementations) = implementations {
            if implementations.is_empty()
                || implementations.iter().any(|&imp| {
                    !numeric(
                        tcx,
                        tcx.type_of(imp).instantiate_identity().skip_normalization(),
                    )
                })
            {
                return Some(Err("unsupported channel conversion".into()));
            }
        } else if owner.is_local() {
            return None;
        }
        // A supertrait can prove NumCast without an explicit bound on
        // the channel parameter. The Blood operation still needs its row.
        if let ty::Param(param) = channel.kind()
            && !f.traits.contains(&(owner, param.index))
        {
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(tcx, owner, [channel]));
        }
        let result = format!("Option<{output}>");
        self.operations.push(Operation {
            owner,
            method,
            name: name.into(),
            declaration: format!("fn {name}(arg0: {input}) -> {result}"),
            result,
            arg_count: 1,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        let owner = trait_name(tcx, owner);
        Some(
            self.expr(value)
                .map(|arg| format!("{owner}.{name}<{parameter}>({arg})")),
        )
    }
}
