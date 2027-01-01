use super::*;
use mir::{BinOp, CastKind, Operand, Place, ProjectionElem, Rvalue, UnOp};
use rustc_middle::ty::consts::ConstExt;

pub(super) fn words(x: u128) -> String {
    if x <= u64::MAX as u128 {
        format!("baMirScalar({x}u64)")
    } else {
        format!("baMirWords({}u64, {}u64)", x as u64, x >> 64)
    }
}

impl<'tcx> Emitter<'_, 'tcx> {
    fn width(&self, ty: Ty<'tcx>) -> Result<u64, String> {
        let pointer = self.tcx.data_layout.pointer_size().bits();
        match ty.kind() {
            ty::Bool => Ok(1),
            ty::Char => Ok(32),
            ty::Int(n) => Ok(n.bit_width().unwrap_or(pointer)),
            ty::Uint(n) => Ok(n.bit_width().unwrap_or(pointer)),
            _ => Err(format!("expected integer, found {ty}")),
        }
    }

    /// Keep a projection as an address until we know if it is being
    /// borrowed, written, moved or copied. Bind reads before mutating mem.
    pub(super) fn place(&mut self, p: Place<'tcx>) -> Code {
        let mut at = format!("frame + {}u64", p.local.as_u32());
        for (prefix, proj) in p.iter_projections() {
            let parent = format!("mem.slots[{at}]");
            let next = match proj {
                ProjectionElem::Deref => format!("baMirAddress({parent})"),
                ProjectionElem::Field(index, field) => {
                    let owner = prefix.ty(&self.body.local_decls, self.tcx).ty;
                    if let ty::Adt(def, args) = *owner.kind() {
                        // MaybeUninit<T>::value is ManuallyDrop<T>. These
                        // two transparent wrappers refer to the same slot.
                        if def.is_manually_drop() && field == args.type_at(0) {
                            continue;
                        }
                        if self
                            .tcx
                            .is_lang_item(def.did(), crate::LangItem::MaybeUninit)
                            && let ty::Adt(wrapper, inner) = *field.kind()
                            && wrapper.is_manually_drop()
                            && inner.type_at(0) == args.type_at(0)
                        {
                            continue;
                        }
                        if def.is_union() {
                            return Err(format!("overlapping union fields in {owner}"));
                        }
                    }
                    format!("baMirField({parent}, {}u64)", index.as_u32())
                }
                ProjectionElem::Index(local) => {
                    format!(
                        "baMirField({parent}, mem.slots[frame + {}u64].lo)",
                        local.as_u32()
                    )
                }
                ProjectionElem::ConstantIndex {
                    offset, from_end, ..
                } => {
                    let n = if from_end {
                        format!("{parent}.count - {offset}u64")
                    } else {
                        format!("{offset}u64")
                    };
                    format!("baMirField({parent}, {n})")
                }
                ProjectionElem::Subslice { from, to, from_end } => {
                    let owner = self.bind(parent);
                    let end = if from_end {
                        format!("{owner}.count - {to}u64")
                    } else {
                        format!("{to}u64")
                    };
                    format!("baMirSlice(mut mem, {owner}, {from}u64, {end})")
                }
                ProjectionElem::Downcast(..) | ProjectionElem::OpaqueCast(..) => continue,
                _ => return Err(format!("unsupported projection {proj:?}")),
            };
            at = self.bind(next);
        }
        Ok(at)
    }

    pub(super) fn operand(&mut self, op: &Operand<'tcx>) -> Code {
        let text = match op {
            Operand::RuntimeChecks(c) => words(c.value(self.tcx.sess) as u128),
            Operand::Move(p) | Operand::Copy(p) => {
                let at = self.place(*p)?;
                let val = format!("mem.slots[{at}]");
                let ty = self.place_ty(*p);
                if matches!(op, Operand::Copy(_))
                    && !ty.is_primitive()
                    && !ty.is_ref()
                    && !ty.is_raw_ptr()
                {
                    let saved = self.bind(val);
                    format!("baMirCopy(mut mem, {saved})")
                } else {
                    val
                }
            }
            Operand::Constant(c) => self.literal(c.const_)?,
        };
        Ok(self.bind(text))
    }

    pub(super) fn rvalue(&mut self, rv: &Rvalue<'tcx>) -> Code {
        match rv {
            Rvalue::Use(op, _) => self.operand(op),
            Rvalue::Discriminant(p) => {
                let addr = self.place(*p)?;
                Ok(format!("baMirScalar(mem.slots[{addr}].lo)"))
            }
            Rvalue::CopyForDeref(p) => self.operand(&Operand::Copy(*p)),
            Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) => {
                // A reborrow of a fat pointer retains its metadata.
                if let [ProjectionElem::Deref] = p.projection.as_slice() {
                    return Ok(format!("mem.slots[frame + {}u64]", p.local.as_u32()));
                }
                let addr = self.place(*p)?;
                if matches!(self.place_ty(*p).kind(), ty::Slice(_) | ty::Str) {
                    Ok(format!("baMirWords({addr}, mem.slots[{addr}].count)"))
                } else {
                    Ok(format!("baMirScalar({addr})"))
                }
            }
            Rvalue::Aggregate(kind, ops) => {
                let tag = match **kind {
                    mir::AggregateKind::Adt(id, _, _, _, None)
                        if self.tcx.adt_def(id).is_manually_drop() =>
                    {
                        return self
                            .operand(ops.iter().next().ok_or("missing ManuallyDrop payload")?);
                    }
                    mir::AggregateKind::Adt(id, variant, _, _, None) => {
                        let adt = self.tcx.adt_def(id);
                        if adt.is_enum() {
                            adt.discriminant_for_variant(self.tcx, variant).val
                        } else {
                            0
                        }
                    }
                    mir::AggregateKind::Closure(id, _) => {
                        self.local(id)?;
                        id.index.as_u32() as u128
                    }
                    mir::AggregateKind::Array(_) | mir::AggregateKind::Tuple => 0,
                    _ => return Err(format!("unsupported aggregate {kind:?}")),
                };
                if tag > u64::MAX as u128 {
                    return Err("wide discriminant".into());
                }
                if ops.is_empty() {
                    return Ok(words(tag));
                }
                let args = ops
                    .iter()
                    .map(|op| self.operand(op))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!(
                    "baMirRecord(mut mem, {tag}u64, [{}])",
                    args.join(", ")
                ))
            }
            Rvalue::Repeat(op, count) => {
                let val = self.operand(op)?;
                let n = if let Some(len) = count.try_to_target_usize(self.tcx) {
                    format!("{len}u64")
                } else {
                    let value = self.constant(format!("length {count}"));
                    format!("{}.lo", self.bind(value))
                };
                Ok(format!("baMirRepeat(mut mem, {val}, {n})"))
            }
            Rvalue::Cast(kind, op, dest) => {
                let src = self.ty(op);
                let x = self.operand(op)?;
                match kind {
                    CastKind::IntToInt => {
                        let from = self.width(src)?;
                        let to = self.width(*dest)?;
                        Ok(format!(
                            "baMirNarrow(baMirExtend({x}, {from}, {}), {to})",
                            src.is_signed()
                        ))
                    }
                    CastKind::IntToFloat
                        if src.is_integral()
                            && self.width(src)? <= 64
                            && matches!(
                                dest.kind(),
                                ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)
                            ) =>
                    {
                        let int = if src.is_signed() { "i" } else { "u" };
                        let width = self.width(src)?;
                        let input = if !src.is_signed() && width == 64 {
                            format!("{x}.lo")
                        } else {
                            format!("{x}.lo.to_{int}{width}()")
                        };
                        let widen = if *dest == self.tcx.types.f32 {
                            ".to_u64()"
                        } else {
                            ""
                        };
                        Ok(format!("baMirScalar({input}.to_{dest}().to_bits(){widen})"))
                    }
                    CastKind::FloatToFloat
                        if matches!(src.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64))
                            && matches!(
                                dest.kind(),
                                ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)
                            ) =>
                    {
                        if src == *dest {
                            return Ok(x);
                        }
                        if *dest == self.tcx.types.f32 {
                            Ok(format!(
                                "baMirScalar(f64.from_bits({x}.lo).to_f32().to_bits().to_u64())"
                            ))
                        } else {
                            Ok(format!(
                                "baMirScalar(f32.from_bits({x}.lo.to_u32()).to_f64().to_bits())"
                            ))
                        }
                    }
                    CastKind::FloatToInt
                        if matches!(src.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64))
                            && dest.is_integral()
                            && self.width(*dest)? <= 64 =>
                    {
                        // Only convert finite values inside Rust's saturating range.
                        let bits = self.width(*dest)?;
                        let limit = 1i128 << (bits - u64::from(dest.is_signed()));
                        let min = if dest.is_signed() { -limit } else { 0 };
                        let max = limit - 1;
                        let mask = (1i128 << bits) - 1;
                        let int = if dest.is_signed() { "i" } else { "u" };
                        let float = if src == self.tcx.types.f32 {
                            format!("f32.from_bits({x}.lo.to_u32())")
                        } else {
                            format!("f64.from_bits({x}.lo)")
                        };
                        let v = self.bind(float);
                        let convert = if !dest.is_signed() && bits == 64 {
                            format!("{v}.to_u64()")
                        } else {
                            format!("{v}.to_{int}{bits}().to_u64() & {mask}u64")
                        };
                        Ok(format!(
                            "baMirScalar(if {v}.is_nan() {{ 0u64 }} else if {v} <= {min}.0{src} {{ {}u64 }} else if {v} >= {limit}.0{src} {{ {max}u64 }} else {{ {convert} }})",
                            min & mask
                        ))
                    }
                    CastKind::PointerCoercion(..) if self.codec_cast(src, *dest) => Ok(x),
                    CastKind::PointerCoercion(..)
                        if self.native
                            && self.tcx.crate_name(self.id.krate).as_str() == "image"
                            && self
                                .tcx
                                .def_path_str(self.id)
                                .starts_with("hooks::GenericReader")
                            && src.to_string() == "std::boxed::Box<R>"
                            && dest.to_string() == "std::boxed::Box<dyn hooks::ReadSeek>" =>
                    {
                        Ok(x)
                    }
                    CastKind::PointerCoercion(..)
                        if self.native
                            && self.hooks()
                            && src
                                .to_string()
                                .starts_with("std::sync::Arc<std::boxed::Box<dyn ")
                            && dest.to_string().starts_with("std::sync::Arc<dyn ") =>
                    {
                        Ok(x)
                    }
                    CastKind::PointerCoercion(..)
                        if self.native && dest.to_string() == "&dyn std::fmt::Debug" =>
                    {
                        self.debug_cast(&src.to_string(), &x)
                    }
                    CastKind::PtrToPtr
                        if self.native
                            && (self.nodes() || self.list_insert() || self.codec_box())
                            && src.is_raw_ptr()
                            && dest.is_raw_ptr() =>
                    {
                        Ok(x)
                    }
                    CastKind::Transmute
                        if self.native
                            && (self.nodes() || self.list_insert() || self.codec_box())
                            && src.is_raw_ptr()
                            && *dest == self.tcx.types.usize =>
                    {
                        Ok(format!("baMirScalar({x}.lo * 8)"))
                    }
                    CastKind::Transmute
                        if self.native
                            && self.list_insert()
                            && dest.is_raw_ptr()
                            && src.to_string()
                                == "std::ptr::NonNull<data_structures::linked_list::Node<T>>" =>
                    {
                        Ok(x)
                    }
                    CastKind::Subtype | CastKind::BoxDerefTransmute => Ok(x),
                    CastKind::PtrToPtr if src.builtin_deref(true) == dest.builtin_deref(true) => {
                        Ok(x)
                    }
                    CastKind::PtrToPtr
                        if let Some(from) = src.builtin_deref(true)
                            && let Some(to) = dest.builtin_deref(true)
                            && let ty::Slice(element) = *from.kind()
                            && let ty::Adt(wrapper, args) = *element.kind()
                            && self
                                .tcx
                                .is_lang_item(wrapper.did(), crate::LangItem::MaybeUninit)
                            && let ty::Slice(inner) = *to.kind()
                            && inner == args.type_at(0) =>
                    {
                        Ok(x)
                    }
                    CastKind::PointerCoercion(..)
                        if let ty::Ref(_, a, _) = *src.kind()
                            && let ty::Ref(_, b, _) = *dest.kind()
                            && let ty::Array(t, _) = *a.kind()
                            && let ty::Slice(u) = *b.kind()
                            && t == u =>
                    {
                        Ok(format!("baMirWords({x}.lo, mem.slots[{x}.lo].count)"))
                    }
                    _ => {
                        let target = self
                            .f
                            .host("BaMirCasts", &format!("{kind:?} {src} -> {dest}"));
                        Ok(format!("BaMirCasts.cast(mut mem, cx, {target}, {x})"))
                    }
                }
            }
            Rvalue::UnaryOp(op, value) => {
                let ty = self.ty(value);
                let x = self.operand(value)?;
                match op {
                    UnOp::PtrMetadata => Ok(format!("baMirScalar({x}.hi)")),
                    UnOp::Not => Ok(format!(
                        "baMirNarrow(baMirWords({x}.lo ^ 18446744073709551615u64, {x}.hi ^ 18446744073709551615u64), {})",
                        self.width(ty)?
                    )),
                    UnOp::Neg if ty.is_floating_point() => {
                        let sign = match ty.kind() {
                            ty::Float(ty::FloatTy::F32) => 1u64 << 31,
                            ty::Float(ty::FloatTy::F64) => 1u64 << 63,
                            _ => return Err(format!("unsupported float {ty}")),
                        };
                        Ok(format!("baMirScalar({x}.lo ^ {sign}u64)"))
                    }
                    UnOp::Neg => Ok(format!(
                        "baMirNarrow(baMirDiff(baMirScalar(0), {x}, false).0, {})",
                        self.width(ty)?
                    )),
                }
            }
            Rvalue::BinaryOp(op, pair) => {
                let ty = self.ty(&pair.0);
                let x = self.operand(&pair.0)?;
                let y = self.operand(&pair.1)?;
                self.binary(*op, ty, x, y)
            }
            _ => Err(format!("unsupported rvalue {rv:?}")),
        }
    }

    fn binary(&mut self, op: BinOp, ty: Ty<'tcx>, x: String, y: String) -> Code {
        use BinOp::*;
        if ty.is_floating_point() {
            let float = |v: &str| match ty.kind() {
                ty::Float(ty::FloatTy::F32) => Ok(format!("f32.from_bits({v}.lo.to_u32())")),
                ty::Float(ty::FloatTy::F64) => Ok(format!("f64.from_bits({v}.lo)")),
                _ => Err(format!("unsupported float {ty}")),
            };
            let sign = match op {
                Add => "+",
                Sub => "-",
                Mul => "*",
                Div => "/",
                Eq => "==",
                Ne => "!=",
                Lt => "<",
                Le => "<=",
                Gt => ">",
                Ge => ">=",
                _ => return Err(format!("unsupported float operator {op:?}")),
            };
            let expr = format!("({} {sign} {})", float(&x)?, float(&y)?);
            return Ok(match op {
                Add | Sub | Mul | Div if ty == self.tcx.types.f32 => {
                    format!("baMirScalar({expr}.to_bits().to_u64())")
                }
                Add | Sub | Mul | Div => format!("baMirScalar({expr}.to_bits())"),
                _ => format!("baMirBool({expr})"),
            });
        }
        if ty.is_raw_ptr() && matches!(op, Eq | Ne) {
            let neg = if op == Ne { "!" } else { "" };
            return Ok(format!("baMirBool({neg}baMirEq({x}, {y}))"));
        }
        let width = self.width(ty)?;
        let signed = ty.is_signed();
        let extend = |v| format!("baMirExtend({v}, {width}, {signed})");
        let a = extend(&x);
        let b = extend(&y);
        let result = match op {
            Add | AddUnchecked | AddWithOverflow | Sub | SubUnchecked | SubWithOverflow | Mul
            | MulUnchecked | MulWithOverflow => {
                let method = match op {
                    Add | AddUnchecked | AddWithOverflow => "baMirSum",
                    Sub | SubUnchecked | SubWithOverflow => "baMirDiff",
                    _ => "baMirProduct",
                };
                let pair = format!("{method}({a}, {b}, {signed})");
                if matches!(op, AddWithOverflow | SubWithOverflow | MulWithOverflow) {
                    return Ok(format!("baMirChecked(mut mem, {pair}, {width}, {signed})"));
                }
                format!("{pair}.0")
            }
            Eq | Ne => {
                return Ok(format!(
                    "baMirBool({}baMirEq({x}, {y}))",
                    if op == Ne { "!" } else { "" }
                ));
            }
            Lt | Le | Gt | Ge => {
                let (l, r) = if matches!(op, Gt | Le) {
                    (b, a)
                } else {
                    (a, b)
                };
                let neg = if matches!(op, Le | Ge) { "!" } else { "" };
                return Ok(format!("baMirBool({neg}baMirLess({l}, {r}, {signed}))"));
            }
            Div | Rem => format!("baMirQuotient({a}, {b}, {signed}, {})", op == Rem),
            BitXor | BitAnd | BitOr => {
                let sign = match op {
                    BitXor => "^",
                    BitAnd => "&",
                    _ => "|",
                };
                format!("baMirWords({x}.lo {sign} {y}.lo, {x}.hi {sign} {y}.hi)")
            }
            Shl | ShlUnchecked | Shr | ShrUnchecked => {
                let left = matches!(op, Shl | ShlUnchecked);
                format!("baMirShift({a}, {y}.lo % {width}u64, {left}, {signed})")
            }
            _ => return Err(format!("unsupported binary operator {op:?}")),
        };
        Ok(format!("baMirNarrow({result}, {width})"))
    }
}
