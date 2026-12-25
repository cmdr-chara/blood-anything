use super::*;
use crate::LangItem;
use crate::types::{projection_name, trait_name};
use rustc_abi::{Size, TagEncoding};
use rustc_middle::mir;
use rustc_middle::mir::interpret::{GlobalAlloc, alloc_range};
use rustc_middle::ty::TypeFoldable;

#[derive(Clone)]
struct MirValue<'tcx> {
    text: String,
    ty: Ty<'tcx>,
    shape: MirShape<'tcx>,
}

#[derive(Clone)]
enum MirShape<'tcx> {
    Plain,
    Tuple(Vec<MirValue<'tcx>>),
    Adt {
        variant: rustc_abi::VariantIdx,
        fields: Vec<MirValue<'tcx>>,
    },
}

struct MirInline<'a, 'b, 'tcx> {
    lower: &'a mut Lower<'b, 'tcx>,
    body: &'tcx mir::Body<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
    depth: usize,
}

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.lower.tcx
    }

    fn normalize_ty(&self, ty: Ty<'tcx>) -> Ty<'tcx> {
        if !ty.has_aliases() {
            return ty;
        }
        let env = if ty.has_non_region_param() {
            ty::TypingEnv::post_analysis(self.tcx(), self.lower.id)
        } else {
            ty::TypingEnv::fully_monomorphized()
        };
        if !ty.has_non_region_param() {
            let normal = self
                .tcx()
                .normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty));
            return normal;
        }
        self.tcx()
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .unwrap_or(ty)
    }

    fn instantiate_ty(&self, value: Ty<'tcx>) -> Ty<'tcx> {
        let ty = ty::EarlyBinder::bind(self.tcx(), value)
            .instantiate(self.tcx(), self.args)
            .skip_normalization();
        self.normalize_ty(ty)
    }

    fn instantiate<T: TypeFoldable<TyCtxt<'tcx>> + Copy>(&self, value: T) -> T {
        ty::EarlyBinder::bind(self.tcx(), value)
            .instantiate(self.tcx(), self.args)
            .skip_normalization()
    }

    fn local_ty(&self, local: mir::Local) -> Ty<'tcx> {
        self.instantiate_ty(self.body.local_decls[local].ty)
    }

    fn place_ty(&self, place: mir::Place<'tcx>) -> Ty<'tcx> {
        self.instantiate_ty(place.ty(&self.body.local_decls, self.tcx()).ty)
    }

    fn value(&mut self, text: String, ty: Ty<'tcx>) -> MirValue<'tcx> {
        MirValue {
            text,
            ty,
            shape: MirShape::Plain,
        }
    }

    fn diverging(&mut self, ty: Ty<'tcx>) -> MirValue<'tcx> {
        self.value("assert false".into(), ty)
    }

    fn eval_operand(
        &mut self,
        operand: &mir::Operand<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        match operand {
            mir::Operand::Copy(place) | mir::Operand::Move(place) => self.eval_place(*place, env),
            mir::Operand::Constant(constant) => self.eval_constant(constant),
            mir::Operand::RuntimeChecks(_) => Err("mir runtime checks".into()),
        }
    }

    fn eval_constant(
        &mut self,
        constant: &mir::ConstOperand<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        let tcx = self.tcx();
        let konst: mir::Const<'tcx> = self.instantiate(constant.const_);
        let ty = self.normalize_ty(konst.ty());
        let env = ty::TypingEnv::post_analysis(tcx, self.lower.id);
        if let mir::Const::Unevaluated(unevaluated, _) = konst {
            if let Ok(value) = tcx.const_eval_resolve(env, unevaluated, constant.span) {
                return self.const_value(value, ty);
            }
            return self.constant_operation(unevaluated.def, unevaluated.args, ty);
        }
        let value = konst
            .eval(tcx, env, constant.span)
            .map_err(|_| format!("unevaluated mir constant {ty}"))?;
        self.const_value(value, ty)
    }

    fn const_value(
        &mut self,
        value: mir::ConstValue,
        ty: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        if ty.is_unit() || self.lower.ty(ty).ok().as_deref() == Some("()") {
            return Ok(self.value("()".into(), ty));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && inner.is_str()
        {
            let mir::ConstValue::Slice { alloc_id, meta } = value else {
                return Err(format!("mir indirect string {ty}"));
            };
            let GlobalAlloc::Memory(memory) = self.tcx().global_alloc(alloc_id) else {
                return Err(format!("mir shared string {ty}"));
            };
            let bytes = memory
                .inner()
                .get_bytes_strip_provenance(
                    &self.tcx(),
                    alloc_range(Size::ZERO, Size::from_bytes(meta)),
                )
                .map_err(|_| format!("mir unreadable string {ty}"))?;
            let text = std::str::from_utf8(bytes).map_err(|_| "mir invalid UTF-8")?;
            return Ok(self.value(super::string_literal(text)?, ty));
        }
        if let Some(width) = self.lower.scalar_width(ty) {
            let bits = value
                .try_to_bits(Size::from_bits(width))
                .ok_or_else(|| format!("mir scalar constant {ty}"))?;
            let suffix = self.lower.ty(ty)?;
            let text = self.lower.render_scalar(ty, bits, width, &suffix)?;
            return Ok(self.value(text, ty));
        }
        if let ty::Adt(def, _) = ty.kind()
            && def.is_enum()
        {
            self.lower.ty(ty)?;
            let bits = if def.variants().len() == 1 {
                0
            } else {
                let layout = self
                    .tcx()
                    .layout_of(
                        ty::TypingEnv::post_analysis(self.tcx(), self.lower.id).as_query_input(ty),
                    )
                    .map_err(|_| format!("mir enum constant {ty}: {value:?}"))?;
                if layout.size.bits() == 0 {
                    0
                } else if let Some(bits) = value.try_to_bits(layout.size) {
                    bits
                } else {
                    let mir::ConstValue::Indirect { alloc_id, offset } = value else {
                        return Err(format!("mir enum constant {ty}: {value:?}"));
                    };
                    let rustc_abi::Variants::Multiple {
                        tag,
                        tag_encoding: TagEncoding::Direct,
                        tag_field,
                        ..
                    } = layout.variants
                    else {
                        return Err(format!("mir enum niche constant {ty}"));
                    };
                    let GlobalAlloc::Memory(allocation) = self.tcx().global_alloc(alloc_id) else {
                        return Err(format!("mir enum allocation {ty}"));
                    };
                    let start = offset.bytes_usize()
                        + layout.fields.offset(tag_field.as_usize()).bytes_usize();
                    let width = tag.size(&self.tcx()).bytes_usize();
                    let bytes = allocation
                        .inner()
                        .inspect_with_uninit_and_ptr_outside_interpreter(start..start + width);
                    self.lower.decode(bytes)
                }
            };
            let Some((variant, _)) = def
                .discriminants(self.tcx())
                .find(|(_, discr)| discr.val == bits)
            else {
                return Err(format!("mir enum discriminant {ty}"));
            };
            let variant_def = def.variant(variant);
            if !variant_def.fields.is_empty() {
                return Err(format!("mir enum payload constant {ty}"));
            }
            let text = format!("{}.{}", self.lower.ty(ty)?, ident(variant_def.name));
            return Ok(MirValue {
                text,
                ty,
                shape: MirShape::Adt {
                    variant,
                    fields: Vec::new(),
                },
            });
        }
        if let ty::Adt(def, _) = ty.kind()
            && def.is_struct()
        {
            if def.non_enum_variant().fields.is_empty() {
                let name = self.lower.ty(ty)?;
                return Ok(MirValue {
                    text: format!("{name} {{  }}"),
                    ty,
                    shape: MirShape::Adt {
                        variant: rustc_abi::VariantIdx::ZERO,
                        fields: Vec::new(),
                    },
                });
            }
            let mir::ConstValue::Indirect { alloc_id, offset } = value else {
                return Err(format!("mir struct constant {ty}"));
            };
            let GlobalAlloc::Memory(allocation) = self.tcx().global_alloc(alloc_id) else {
                return Err(format!("mir struct allocation {ty}"));
            };
            return self.allocation_value(ty, allocation.inner(), offset.bytes_usize());
        }
        Err(format!("mir constant type {ty}"))
    }

    fn allocation_value(
        &mut self,
        ty: Ty<'tcx>,
        allocation: &rustc_middle::mir::interpret::Allocation,
        start: usize,
    ) -> Result<MirValue<'tcx>, String> {
        if ty.is_unit() {
            return Ok(self.value("()".into(), ty));
        }
        if let Some(width) = self.lower.scalar_width(ty) {
            let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(
                start..start + (width / 8) as usize,
            );
            let suffix = self.lower.ty(ty)?;
            let text = self
                .lower
                .render_scalar(ty, self.lower.decode(bytes), width, &suffix)?;
            return Ok(self.value(text, ty));
        }
        let ty::Adt(def, args) = ty.kind() else {
            return Err(format!("mir allocation type {ty}"));
        };
        self.lower.ty(ty)?;
        let env = if ty.has_non_region_param() {
            ty::TypingEnv::post_analysis(self.tcx(), self.lower.id)
        } else {
            ty::TypingEnv::fully_monomorphized()
        };
        let layout = self
            .tcx()
            .layout_of(env.as_query_input(ty))
            .map_err(|_| format!("mir allocation layout {ty}"))?;
        let variant = match layout.variants {
            rustc_abi::Variants::Single { index } => index,
            rustc_abi::Variants::Multiple {
                tag,
                tag_encoding: TagEncoding::Direct,
                tag_field,
                ..
            } => {
                let offset = start + layout.fields.offset(tag_field.as_usize()).bytes_usize();
                let width = tag.size(&self.tcx()).bytes_usize();
                let bytes = allocation
                    .inspect_with_uninit_and_ptr_outside_interpreter(offset..offset + width);
                let bits = self.lower.decode(bytes);
                let Some((variant, _)) = def
                    .discriminants(self.tcx())
                    .find(|(_, discr)| discr.val == bits)
                else {
                    return Err(format!("mir allocation discriminant {ty}"));
                };
                variant
            }
            _ => return Err(format!("mir allocation variants {ty}")),
        };
        let variant_def = def.variant(variant);
        let type_name = self.lower.ty(ty)?;
        if variant_def.fields.is_empty() {
            let text = if def.is_struct() {
                format!("{type_name} {{  }}")
            } else {
                format!("{type_name}.{}", ident(variant_def.name))
            };
            return Ok(MirValue {
                text,
                ty,
                shape: MirShape::Adt {
                    variant,
                    fields: Vec::new(),
                },
            });
        }
        if def.is_enum() {
            return Err(format!("mir allocation enum payload {ty}"));
        }
        let mut values = Vec::new();
        let mut rendered = Vec::new();
        for (index, field) in variant_def.fields.iter_enumerated() {
            let field_ty = self.instantiate_ty(field.ty(self.tcx(), args).skip_norm_wip());
            let offset = start + layout.fields.offset(index.as_usize()).bytes_usize();
            let value = self.allocation_value(field_ty, allocation, offset)?;
            rendered.push(format!("{}: {}", ident(field.name), value.text));
            values.push(value);
        }
        let variant_name = ident(variant_def.name);
        let text = if def.is_struct() {
            format!("{type_name} {{ {} }}", rendered.join(", "))
        } else {
            format!("{type_name}.{variant_name} {{ {} }}", rendered.join(", "))
        };
        Ok(MirValue {
            text,
            ty,
            shape: MirShape::Adt {
                variant,
                fields: values,
            },
        })
    }

    // The MIR form of an associated const through a type parameter. Blood has
    // no associated consts, so use the same zero-argument trait operation as
    // the HIR constant lowering.
    fn constant_operation(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        ty: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        let tcx = self.tcx();
        let const_trait = tcx
            .trait_of_assoc(id)
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let self_ty = args
            .iter()
            .find_map(|arg| arg.as_type())
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let function = &self.lower.program.functions[&self.lower.key];
        let type_param = |param: ty::ParamTy| {
            if param.name == rustc_span::kw::SelfUpper {
                "BaSelf".into()
            } else {
                ident(param.name)
            }
        };
        let (owner, implementor) = match self_ty.kind() {
            ty::Param(param) => {
                if !function.traits.contains(&(const_trait, param.index)) {
                    return Err(format!("generic constant {}", tcx.def_path_str(id)));
                }
                (const_trait, type_param(*param))
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                let owner = tcx.parent(assoc);
                if tcx.def_kind(owner) != hir::def::DefKind::Trait
                    || !function.traits.contains(&(owner, param.index))
                {
                    return Err(format!("generic constant {}", tcx.def_path_str(id)));
                }
                (owner, type_param(*param))
            }
            _ => return Err(format!("generic constant {}", tcx.def_path_str(id))),
        };
        let output = self
            .lower
            .program
            .types
            .in_trait(owner, |types| types.signature_type(ty))?;
        let constant = tcx.item_name(id).to_string();
        self.lower.operations.push(Operation {
            owner,
            method: id,
            name: constant.clone(),
            declaration: format!("fn {constant}() -> {output}"),
            result: output,
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: true,
            projection: None,
            concrete_witness: false,
        });
        let owner_name = trait_name(tcx, owner);
        Ok(self.value(format!("{owner_name}.{constant}<{implementor}>()"), ty))
    }

    fn eval_place(
        &mut self,
        place: mir::Place<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        let mut value = env
            .get(&place.local)
            .cloned()
            .ok_or_else(|| format!("uninitialized mir local _{}", place.local.as_usize()))?;
        for elem in place.projection {
            value = self.project(value, elem)?;
        }
        Ok(value)
    }

    fn project(
        &mut self,
        mut value: MirValue<'tcx>,
        elem: mir::PlaceElem<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        match elem {
            mir::PlaceElem::Deref => {
                if let ty::Ref(_, inner, _) = value.ty.kind() {
                    value.ty = *inner;
                    Ok(value)
                } else {
                    Err("mir non-reference dereference".into())
                }
            }
            mir::PlaceElem::Field(field, field_ty) => {
                let field_ty = self.instantiate(field_ty);
                match value.shape.clone() {
                    MirShape::Tuple(fields) => fields
                        .get(field.as_usize())
                        .cloned()
                        .ok_or_else(|| "mir tuple projection".into()),
                    MirShape::Adt { fields, .. } => fields
                        .get(field.as_usize())
                        .cloned()
                        .ok_or_else(|| "mir adt projection".into()),
                    MirShape::Plain => {
                        let access = match value.ty.kind() {
                            ty::Tuple(_) => format!("({}).{}", value.text, field.as_usize()),
                            ty::Adt(def, _) => {
                                let variant = def.non_enum_variant();
                                let Some(field_def) = variant.fields.get(field) else {
                                    return Err("mir field projection".into());
                                };
                                format!("({}).{}", value.text, ident(field_def.name))
                            }
                            _ => {
                                return Err(format!(
                                    "mir field base {:?} kind {:?}",
                                    value.text,
                                    value.ty.kind()
                                ));
                            }
                        };
                        Ok(self.value(access, field_ty))
                    }
                }
            }
            mir::PlaceElem::Downcast(_, variant) => match value.shape.clone() {
                MirShape::Adt { variant: have, .. } if have == variant => Ok(value),
                _ => Err(format!("mir enum downcast {} {}", value.text, value.ty)),
            },
            _ => Err("mir place projection".into()),
        }
    }

    fn eval_rvalue(
        &mut self,
        value: &mir::Rvalue<'tcx>,
        dest_ty: Ty<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        match value {
            mir::Rvalue::Use(operand, _) => self.eval_operand(operand, env),
            mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place) => {
                // Blood erases shared references. The referent expression is
                // exact for reads in the restricted MIR accepted here.
                self.eval_place(*place, env)
            }
            mir::Rvalue::Discriminant(place) => {
                let base = self.eval_place(*place, env)?;
                let ty::Adt(def, _) = base.ty.kind() else {
                    return Err("mir discriminant base".into());
                };
                let ty = base.ty.discriminant_ty(self.tcx());
                let width = self.lower.scalar_width(ty).ok_or("mir discriminant type")?;
                let suffix = self.lower.ty(ty)?;
                let mut arms = Vec::new();
                for (index, discr) in def.discriminants(self.tcx()) {
                    let variant = def.variant(index);
                    let pattern = if variant.fields.is_empty() {
                        format!(".{}", ident(variant.name))
                    } else if self.tcx().is_lang_item(def.did(), LangItem::Option)
                        || crate::types::result_parts(self.tcx(), base.ty).is_some()
                    {
                        format!(".{}(_)", ident(variant.name))
                    } else {
                        format!(".{} {{ .. }}", ident(variant.name))
                    };
                    let value = self.lower.render_scalar(ty, discr.val, width, &suffix)?;
                    arms.push(format!("{pattern} => {value}"));
                }
                Ok(self.value(
                    format!("(match {} {{ {} }})", base.text, arms.join(", ")),
                    ty,
                ))
            }
            mir::Rvalue::BinaryOp(op, operands) => {
                let (left, right) = &**operands;
                let left = self.eval_operand(left, env)?;
                let right = self.eval_operand(right, env)?;
                if matches!(
                    op,
                    mir::BinOp::AddWithOverflow
                        | mir::BinOp::SubWithOverflow
                        | mir::BinOp::MulWithOverflow
                ) {
                    if !matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_)) {
                        return Err("mir checked arithmetic type".into());
                    }
                    let method = match op {
                        mir::BinOp::AddWithOverflow => "add",
                        mir::BinOp::SubWithOverflow => "sub",
                        _ => "mul",
                    };
                    let wrapped = format!("{}.wrapping_{method}({})", left.text, right.text);
                    let overflow = format!(
                        "(try {}.checked_{method}({})).is_err()",
                        left.text, right.text
                    );
                    let first_ty = match left.ty.kind() {
                        ty::Uint(_) | ty::Int(_) => left.ty,
                        _ => return Err("mir checked arithmetic type".into()),
                    };
                    let first = self.value(wrapped.clone(), first_ty);
                    let second = self.value(overflow.clone(), self.tcx().types.bool);
                    return Ok(MirValue {
                        text: format!("({wrapped}, {overflow})"),
                        ty: dest_ty,
                        shape: MirShape::Tuple(vec![first, second]),
                    });
                }
                if wide_int(left.ty) || wide_int(right.ty) {
                    return Err("mir 128-bit operator".into());
                }
                // Operands are pure values, so short-circuiting is exact.
                let logical = left.ty.is_bool();
                let operator = match op {
                    mir::BinOp::BitAnd if logical => "&&",
                    mir::BinOp::BitOr if logical => "||",
                    mir::BinOp::BitXor if logical => "!=",
                    mir::BinOp::Add => "+",
                    mir::BinOp::Sub => "-",
                    mir::BinOp::Mul => "*",
                    mir::BinOp::Div => "/",
                    mir::BinOp::Rem => "%",
                    mir::BinOp::BitAnd => "&",
                    mir::BinOp::BitOr => "|",
                    mir::BinOp::BitXor => "^",
                    mir::BinOp::Shl => "<<",
                    mir::BinOp::Shr => ">>",
                    mir::BinOp::Eq => "==",
                    mir::BinOp::Ne => "!=",
                    mir::BinOp::Lt => "<",
                    mir::BinOp::Le => "<=",
                    mir::BinOp::Gt => ">",
                    mir::BinOp::Ge => ">=",
                    _ => return Err("mir binary operator".into()),
                };
                if matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_))
                    && matches!(op, mir::BinOp::Add | mir::BinOp::Sub | mir::BinOp::Mul)
                {
                    let method = match op {
                        mir::BinOp::Add => "add",
                        mir::BinOp::Sub => "sub",
                        _ => "mul",
                    };
                    return Ok(self.value(
                        format!("{}.wrapping_{method}({})", left.text, right.text),
                        dest_ty,
                    ));
                }
                if matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_))
                    && matches!(
                        op,
                        mir::BinOp::Shl | mir::BinOp::Shr | mir::BinOp::Div | mir::BinOp::Rem
                    )
                {
                    return Err("mir effectful integer operator".into());
                }
                Ok(self.value(
                    format!("({} {operator} {})", left.text, right.text),
                    dest_ty,
                ))
            }
            mir::Rvalue::UnaryOp(op, operand) => {
                let operand = self.eval_operand(operand, env)?;
                if wide_int(operand.ty) {
                    return Err("mir 128-bit operator".into());
                }
                let operator = match op {
                    mir::UnOp::Not => "!",
                    mir::UnOp::Neg => "-",
                    _ => return Err("mir unary operator".into()),
                };
                if matches!(op, mir::UnOp::Neg)
                    && matches!(operand.ty.kind(), ty::Uint(_) | ty::Int(_))
                {
                    return Err("mir integer negation".into());
                }
                Ok(self.value(format!("({operator}{})", operand.text), dest_ty))
            }
            mir::Rvalue::Cast(kind, operand, target) => {
                let operand = self.eval_operand(operand, env)?;
                let target = self.instantiate(*target);
                match kind {
                    mir::CastKind::IntToInt => {
                        if operand.ty == target {
                            return Ok(self.value(operand.text, target));
                        }
                        if wide_int(operand.ty) || wide_int(target) {
                            return Err("mir 128-bit cast".into());
                        }
                        let suffix = self.lower.ty(target)?;
                        if operand.ty.is_bool() {
                            return Ok(self.value(
                                format!(
                                    "(if {} {{ 1{suffix} }} else {{ 0{suffix} }})",
                                    operand.text
                                ),
                                target,
                            ));
                        }
                        if self.lower.ty(operand.ty).ok().as_deref() == Some(suffix.as_str()) {
                            return Ok(self.value(operand.text, target));
                        }
                        Ok(self.value(format!("({}).to_{suffix}()", operand.text), target))
                    }
                    mir::CastKind::PtrToPtr | mir::CastKind::Transmute => {
                        Err("mir pointer cast".into())
                    }
                    _ => Err("mir cast".into()),
                }
            }
            mir::Rvalue::Aggregate(kind, operands) => {
                let mut values = Vec::new();
                for operand in operands.iter() {
                    values.push(self.eval_operand(operand, env)?);
                }
                match &**kind {
                    mir::AggregateKind::Tuple => {
                        let text = format!(
                            "({})",
                            values
                                .iter()
                                .map(|v| v.text.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Tuple(values),
                        })
                    }
                    mir::AggregateKind::Array(..) => {
                        let text = format!(
                            "[{}]",
                            values
                                .iter()
                                .map(|v| v.text.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Tuple(values),
                        })
                    }
                    mir::AggregateKind::Adt(_, variant, adt_args, _, _) => {
                        let ty::Adt(def, _) = dest_ty.kind() else {
                            return Err("mir adt aggregate type".into());
                        };
                        self.lower.ty(dest_ty)?;
                        let variant_def = def.variant(*variant);
                        let type_name = self.lower.ty(dest_ty)?;
                        let text = if self.tcx().is_lang_item(def.did(), LangItem::Option) {
                            if variant_def.name.as_str() == "None" {
                                format!("{type_name}.None")
                            } else {
                                format!("{type_name}.Some({})", values[0].text)
                            }
                        } else if crate::types::result_parts(self.tcx(), dest_ty).is_some() {
                            let variant_name = ident(variant_def.name);
                            if values.len() != 1 {
                                return Err("mir Result aggregate".into());
                            }
                            format!("{type_name}.{variant_name}({})", values[0].text)
                        } else if def.is_struct() {
                            let fields = variant_def
                                .fields
                                .iter()
                                .zip(&values)
                                .map(|(field, value)| {
                                    format!("{}: {}", ident(field.name), value.text)
                                })
                                .collect::<Vec<_>>();
                            format!("{type_name} {{ {} }}", fields.join(", "))
                        } else {
                            let variant_name = ident(variant_def.name);
                            if values.is_empty() {
                                format!("{type_name}.{variant_name}")
                            } else {
                                let fields = variant_def
                                    .fields
                                    .iter()
                                    .zip(&values)
                                    .map(|(field, value)| {
                                        format!("{}: {}", ident(field.name), value.text)
                                    })
                                    .collect::<Vec<_>>();
                                format!("{type_name}.{variant_name} {{ {} }}", fields.join(", "))
                            }
                        };
                        let _ = self.instantiate(*adt_args);
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Adt {
                                variant: *variant,
                                fields: values,
                            },
                        })
                    }
                    mir::AggregateKind::Closure(..) => Err("mir closure aggregate".into()),
                    _ => Err(format!("mir aggregate {kind:?}")),
                }
            }
            _ => Err("mir rvalue".into()),
        }
    }

    fn nullary_trait_operation(
        &mut self,
        method: DefId,
        method_args: ty::GenericArgsRef<'tcx>,
        output_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let Some(method_trait) = self.tcx().trait_of_assoc(method) else {
            return Ok(None);
        };
        if self
            .tcx()
            .opt_associated_item(method)
            .is_some_and(|item| item.is_method())
        {
            return Ok(None);
        }
        let implementor_ty = method_args.type_at(0);
        if method_args
            .iter()
            .skip(1)
            .any(|arg| arg.as_type().is_some())
        {
            return Ok(None);
        }
        let raw_sig = self.tcx().fn_sig(method).instantiate_identity();
        let sig = self
            .tcx()
            .instantiate_bound_regions_with_erased(raw_sig.skip_normalization());
        let returns_self = matches!(sig.output().kind(), ty::Param(param) if param.index == 0);
        if sig.inputs().len() != 0 || !returns_self {
            return Ok(None);
        }
        let function = &self.lower.program.functions[&self.lower.key];
        let type_param = |param: ty::ParamTy| {
            if param.name == rustc_span::kw::SelfUpper {
                "BaSelf".into()
            } else {
                ident(param.name)
            }
        };
        let (owner, projection, implementor, output) = match implementor_ty.kind() {
            ty::Param(param) => {
                if !function.traits.contains(&(method_trait, param.index)) {
                    return Ok(None);
                }
                (method_trait, None, type_param(*param), "Self".into())
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                let outer = self.tcx().parent(assoc);
                let projection = projection_name(self.tcx(), param.name, assoc);
                if self.tcx().def_kind(outer) != hir::def::DefKind::Trait
                    || !function.traits.contains(&(outer, param.index))
                    || !function.projections.contains(&projection)
                {
                    return Ok(None);
                }
                (
                    outer,
                    Some(assoc),
                    type_param(*param),
                    projection_name(self.tcx(), "Self", assoc),
                )
            }
            _ => return Ok(None),
        };
        let method_name = self.tcx().item_name(method).as_str().to_owned();
        let name = if let Some(assoc) = projection {
            format!(
                "{}_{}",
                super::traits::snake_case(self.tcx().item_name(assoc).as_str()),
                method_name
            )
        } else {
            method_name
        };
        self.lower.operations.push(Operation {
            owner,
            method,
            name: name.clone(),
            declaration: format!("fn {name}() -> {output}"),
            result: output,
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: false,
            projection,
            concrete_witness: false,
        });
        let owner_name = trait_name(self.tcx(), owner);
        Ok(Some(self.value(
            format!("{owner_name}.{name}<{implementor}>()"),
            output_ty,
        )))
    }

    fn switch_expression(
        &mut self,
        discr: &mir::Operand<'tcx>,
        targets: &mir::SwitchTargets,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
        gas: &mut usize,
        path: &mut HashSet<mir::BasicBlock>,
    ) -> Result<MirValue<'tcx>, String> {
        let discr = self.eval_operand(discr, env)?;
        let mut targets_iter = targets.iter();
        let mut cases = Vec::new();
        for (value, target) in &mut targets_iter {
            cases.push((value, target));
        }
        let otherwise = targets.otherwise();
        let width = self.lower.scalar_width(discr.ty).ok_or("mir switch type")?;
        let suffix = self.lower.ty(discr.ty)?;
        let literals = cases
            .iter()
            .map(|(value, _)| self.lower.render_scalar(discr.ty, *value, width, &suffix))
            .collect::<Result<Vec<_>, _>>()?;
        if cases.len() == 1 {
            let target = cases[0].1;
            let then_env = env.clone();
            let else_env = env.clone();
            let then = self.eval_block(target, then_env, gas, path)?;
            let otherwise = self.eval_block(otherwise, else_env, gas, path)?;
            return Ok(self.value(
                format!(
                    "(if {} == {} {{ {} }} else {{ {} }})",
                    discr.text, literals[0], then.text, otherwise.text
                ),
                then.ty,
            ));
        }
        let mut expr = self.eval_block(otherwise, env.clone(), gas, path)?;
        for ((_, target), literal) in cases.iter().zip(&literals).rev() {
            let arm_env = env.clone();
            let arm = self.eval_block(*target, arm_env, gas, path)?;
            expr = self.value(
                format!(
                    "(if {} == {literal} {{ {} }} else {{ {} }})",
                    discr.text, arm.text, expr.text
                ),
                arm.ty,
            );
        }
        return Ok(expr);
    }

    fn eval_block(
        &mut self,
        start: mir::BasicBlock,
        mut env: HashMap<mir::Local, MirValue<'tcx>>,
        gas: &mut usize,
        path: &mut HashSet<mir::BasicBlock>,
    ) -> Result<MirValue<'tcx>, String> {
        if *gas == 0 {
            return Err("mir expansion limit".into());
        }
        *gas -= 1;
        if !path.insert(start) {
            return Err("mir loop".into());
        }
        let data = &self.body.basic_blocks[start];
        for statement in &data.statements {
            match &statement.kind {
                mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => (),
                mir::StatementKind::Assign(assign) => {
                    let (dest, rvalue) = &**assign;
                    if !dest.projection.is_empty() {
                        return Err("mir place write".into());
                    }
                    let ty = self.local_ty(dest.local);
                    let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                    if ty.needs_drop(self.tcx(), typing_env) {
                        return Err("mir drop-bearing assignment".into());
                    }
                    let value = self.eval_rvalue(rvalue, ty, &env)?;
                    env.insert(dest.local, value);
                }
                mir::StatementKind::Nop | mir::StatementKind::FakeRead(_) => (),
                _ => return Err("mir statement".into()),
            }
        }
        match &data.terminator().kind {
            mir::TerminatorKind::Goto { target } => {
                let out = self.eval_block(*target, env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Return => {
                path.remove(&start);
                env.get(&mir::RETURN_PLACE)
                    .cloned()
                    .ok_or_else(|| "mir return value".into())
            }
            mir::TerminatorKind::Unreachable => {
                path.remove(&start);
                Ok(self.diverging(self.instantiate(self.body.return_ty())))
            }
            mir::TerminatorKind::SwitchInt { discr, targets } => {
                let out = self.switch_expression(discr, targets, &env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Drop { place, target, .. } => {
                let ty = self.place_ty(*place);
                let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                if ty.needs_drop(self.tcx(), typing_env) {
                    path.remove(&start);
                    return Err("mir observable drop".into());
                }
                let out = self.eval_block(*target, env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
                let ty::FnDef(id, nested_args) = *func_ty.kind() else {
                    return Err("mir indirect call".into());
                };
                let nested_args = nested_args.skip_binder();
                let mut inputs = Vec::new();
                for operand in args.iter() {
                    inputs.push(self.eval_operand(&operand.node, &env)?);
                }
                let result = if target.is_none() {
                    return Err("mir diverging dependency call".into());
                } else if self.tcx().intrinsic(id).is_some() {
                    if self
                        .tcx()
                        .intrinsic(id)
                        .is_some_and(|intrinsic| intrinsic.name.as_str() == "cold_path")
                    {
                        self.value("()".into(), self.tcx().types.unit)
                    } else {
                        return Err("mir intrinsic".into());
                    }
                } else if inputs.is_empty()
                    && let Some(operation) = self.nullary_trait_operation(
                        id,
                        nested_args,
                        self.local_ty(destination.local),
                    )?
                {
                    operation
                } else {
                    let (resolved, resolved_args) = self.lower.resolved(id, nested_args);
                    if resolved.is_local()
                        || !self.tcx().is_mir_available(resolved)
                        || self.tcx().intrinsic(resolved).is_some()
                        || self
                            .tcx()
                            .fn_sig(resolved)
                            .skip_binder()
                            .safety()
                            .is_unsafe()
                        || self.depth >= 4
                    {
                        return Err(format!("mir call {}", self.tcx().def_path_str(resolved)));
                    }
                    let body = self.tcx().optimized_mir(resolved);
                    let mut nested = MirInline {
                        lower: self.lower,
                        body,
                        args: resolved_args,
                        depth: self.depth + 1,
                    };
                    let mut nested_env = HashMap::new();
                    for (index, input) in inputs.into_iter().enumerate() {
                        nested_env.insert(mir::Local::from_usize(index + 1), input);
                    }
                    let mut nested_gas = 160;
                    let mut nested_path = HashSet::new();
                    nested.eval_block(
                        mir::BasicBlock::ZERO,
                        nested_env,
                        &mut nested_gas,
                        &mut nested_path,
                    )?
                };
                if !destination.projection.is_empty() {
                    return Err("mir call destination".into());
                }
                env.insert(destination.local, result);
                let Some(next) = target else {
                    path.remove(&start);
                    return env
                        .get(&destination.local)
                        .cloned()
                        .ok_or_else(|| "mir diverging call".into());
                };
                let out = self.eval_block(*next, env, gas, path);
                path.remove(&start);
                out
            }
            _ => {
                path.remove(&start);
                Err("mir terminator".into())
            }
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Inline a small acyclic dependency body from MIR. This is deliberately a
    // value-level compiler for pure control flow: effects are only accepted
    // through explicitly understood standard operations. Anything else stays
    // a normal cross-crate call TODO.
    pub(super) fn external_mir_call(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        e: &'tcx Expr<'tcx>,
        hir_args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if id.is_local()
            || !self.tcx.is_mir_available(id)
            || self.tcx.intrinsic(id).is_some()
            || self.tcx.fn_sig(id).skip_binder().safety().is_unsafe()
        {
            return Ok(None);
        }
        if args.len() != self.tcx.generics_of(id).count() {
            return Ok(None);
        }
        let input_types: Vec<_> = hir_args
            .iter()
            .map(|arg| self.check.expr_ty_adjusted(arg))
            .collect();
        if input_types.iter().any(|input| match input.kind() {
            ty::Ref(_, _, hir::Mutability::Not) => !self.program.types.snapshot_ref(*input),
            _ if input.has_escaping_bound_vars() => true,
            _ => !self.program.types.is_copy(*input),
        }) {
            return Ok(None);
        }
        let body = self.tcx.optimized_mir(id);
        if body.arg_count != hir_args.len() {
            return Ok(None);
        }
        let suffix = e.hir_id.local_id.as_u32();
        let mut names = Vec::new();
        let mut env = HashMap::new();
        for (index, _) in hir_args.iter().enumerate() {
            let input_ty = input_types[index];
            let name = self.unique_local(format!("baMirArg{suffix}_{index}"));
            names.push(name.clone());
            env.insert(
                mir::Local::from_usize(index + 1),
                MirValue {
                    text: name,
                    ty: input_ty,
                    shape: MirShape::Plain,
                },
            );
        }
        let mut inline = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
        };
        let mut gas = 220;
        let mut path = HashSet::new();
        let result = match inline.eval_block(mir::BasicBlock::ZERO, env, &mut gas, &mut path) {
            Ok(result) => result,
            Err(_) => {
                return Ok(None);
            }
        };
        let mut lines = Vec::new();
        for (index, arg) in hir_args.iter().enumerate() {
            let input_ty = input_types[index];
            let name = &names[index];
            lines.push(format!(
                "let {name}: {} = {}",
                self.ty(input_ty)?,
                self.expr(arg)?
            ));
        }
        lines.push(result.text);
        if crate::types::result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
            self.std_results.insert(e.hir_id);
        }
        Ok(Some(block(&lines)))
    }
}
