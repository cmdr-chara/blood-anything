use super::*;
use hir::def::DefKind;

pub(super) fn count_set_bits(bits: &str, count: &str) -> String {
    format!("while {bits} != 0 {{ {bits} = {bits} & ({bits} - 1)\n{count} += 1 }}")
}

// These inherent methods lower to typed expressions that use each operand
// once, without introducing a new try scope.
fn direct_method(name: &str) -> bool {
    matches!(
        name,
        "wrapping_add"
            | "wrapping_sub"
            | "wrapping_mul"
            | "wrapping_neg"
            | "wrapping_shl"
            | "wrapping_shr"
            | "rotate_left"
            | "rotate_right"
            | "saturating_add"
            | "saturating_mul"
            | "swap_bytes"
            | "reverse_bits"
            | "unsigned_abs"
    )
}

impl<'tcx> Lower<'_, 'tcx> {
    // Forward the primitive's digits to the current Formatter. A caller
    // supplying flags must still pass the format-hole checks: forwarding
    // the formatter is not a write-only use that can ignore a spec.
    pub(super) fn push_integer_hex(
        &mut self,
        buf: &str,
        ty: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Code {
        let value = self.expr(receiver)?;
        let mut lines = Vec::new();
        if wide_int(ty) {
            // A nonzero high limb makes all sixteen low digits significant.
            let pair = self.unique_local("baHexPair".into());
            let low = self.unique_local("baHexLow".into());
            self.program.types.fmt_radix_used.set(true);
            lines.push(format!("let {pair}: (u64, u64) = {value}"));
            lines.push(format!(
                "if {pair}.1 == 0 {{ baFmtRadix(mut {buf}, {pair}.0, 16u64, false) }} else {{
    baFmtRadix(mut {buf}, {pair}.1, 16u64, false)
    let {low} = \"\".clone()
    baFmtRadix(mut {low}, {pair}.0, 16u64, false)
    std.text.push_pad_start(mut {buf}, {low}, 16u64, std.text.Char(48u32))
}}"
            ));
        } else {
            self.fmt_push_typed(
                buf,
                ty,
                value,
                receiver,
                None,
                FmtCtor::LowerHex,
                &[],
                &[],
                &mut lines,
            )?;
        }
        Ok(block(&lines))
    }

    // Compare in the original type. Only bounds strictly inside its range
    // need a check, so each emitted constant is representable in Blood.
    pub(super) fn integer_fits(&mut self, value: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(value);
        if wide_int(source) || wide_int(dest) {
            return self.wide_fits(value, dest);
        }
        let source_name = self.ty(source)?;
        self.ty(dest)?;
        let bounds = |ty: Ty<'tcx>| {
            let (size, signed) = ty.int_size_and_signed(self.tcx);
            if signed {
                (size.signed_int_min(), size.signed_int_max())
            } else {
                (0, size.unsigned_int_max() as i128)
            }
        };
        let (min, max) = bounds(source);
        let (lower, upper) = bounds(dest);
        let temp = format!("baInput{}", value.hir_id.local_id.as_u32());
        let mut checks = Vec::new();
        if min < lower {
            checks.push(format!("{temp} >= {lower}"));
        }
        if max > upper {
            checks.push(format!("{temp} <= {upper}"));
        }
        // Even an infallible conversion must evaluate its argument once.
        Ok(block(&[
            format!("let {temp}: {source_name} = {}", self.expr(value)?),
            if checks.is_empty() {
                "true".into()
            } else {
                checks.join(" && ")
            },
        ]))
    }

    fn integer_conversion(
        &self,
        conversion: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let mut value = None;
        if let E::Call(fun, [input]) = conversion.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
            && self
                .tcx
                .trait_of_assoc(callee)
                .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::TryFrom, tr))
        {
            value = Some(input);
        }
        if let E::MethodCall(_, input, [], _) = conversion.kind
            && self
                .check
                .type_dependent_def_id(conversion.hir_id)
                .and_then(|callee| self.tcx.trait_of_assoc(callee))
                .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::TryInto, tr))
        {
            value = Some(input);
        }
        let value = value?;
        let (dest, _) = result_parts(self.tcx, self.check.expr_ty(conversion))?;
        let source = self.check.expr_ty(value);
        (source.is_integral() && dest.is_integral()).then_some((value, dest))
    }

    // Neither map_err nor the implicit From conversion can run when every
    // source value fits. Constructing the mapper must also be unobservable.
    pub(super) fn infallible_mapped_integer(&mut self, expr: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, conversion, [mapper], _) = expr.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(expr.hir_id)?;
        if method.is_local() || self.tcx.item_name(method).as_str() != "map_err"
            || self.tcx.trait_of_assoc(method).is_some()
        {
            return None;
        }
        let E::Closure(closure) = mapper.kind else { return None };
        if !self.tcx.closure_captures(closure.def_id).is_empty() {
            return None;
        }
        let (value, dest) = self.integer_conversion(conversion)?;
        let source = self.check.expr_ty(value);
        if wide_int(source) || wide_int(dest) || !self.check.expr_adjustments(value).is_empty() {
            return None;
        }
        let (from, signed) = source.int_size_and_signed(self.tcx);
        let (to, target_signed) = dest.int_size_and_signed(self.tcx);
        let fits = if signed == target_signed {
            from <= to
        } else {
            target_signed && from < to
        };
        fits.then(|| self.integer_try_from_unwrap(value, dest))
    }

    // A primitive integer `TryFrom` conversion consumed only by a refutable
    // `Ok`/`Err` test can use a unit stand-in for the error payload. Coherence
    // fixes the primitive conversion semantics, and the caller-side pattern
    // proof shows that the real error value cannot be observed or escape.
    pub(super) fn integer_try_from_unobserved(
        &mut self,
        conversion: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((value, dest)) = self.integer_conversion(conversion) else {
            return Ok(None);
        };
        let source = self.check.expr_ty(value);
        let constructor = |pat: &'tcx Pat<'tcx>| {
            let PatKind::TupleStruct(path, parts, dots) = pat.kind else {
                return false;
            };
            if dots.as_opt_usize().is_some() || parts.len() != 1 {
                return false;
            }
            let Some(ctor) = self.check.qpath_res(&path, pat.hir_id).opt_def_id() else {
                return false;
            };
            let parent = self.tcx.parent(ctor);
            if self.tcx.is_lang_item(parent, crate::LangItem::ResultOk) {
                true
            } else {
                self.tcx.is_lang_item(parent, crate::LangItem::ResultErr)
                    && matches!(parts[0].kind, PatKind::Wild)
            }
        };
        let unobserved = match pat.kind {
            PatKind::Wild => true,
            PatKind::Or(parts) => parts.iter().all(|part| constructor(part)),
            _ => constructor(pat),
        };
        if !unobserved {
            return Ok(None);
        }
        let target = self.ty(dest)?;
        let (mut lines, fits, converted) = if wide_int(source) || wide_int(dest) {
            self.wide_conversion_parts(value, dest)?
        } else {
            let source_name = self.ty(source)?;
            let bounds = |ty: Ty<'tcx>| {
                let (size, signed) = ty.int_size_and_signed(self.tcx);
                if signed {
                    (size.signed_int_min(), size.signed_int_max())
                } else {
                    (0, size.unsigned_int_max() as i128)
                }
            };
            let (min, max) = bounds(source);
            let (lower, upper) = bounds(dest);
            let temp = self.unique_local(format!("baConvertCond{}", value.hir_id.local_id.as_u32()));
            let mut checks = Vec::new();
            if min < lower {
                checks.push(format!("{temp} >= {lower}"));
            }
            if max > upper {
                checks.push(format!("{temp} <= {upper}"));
            }
            let fits = if checks.is_empty() {
                "true".to_owned()
            } else {
                checks.join(" && ")
            };
            let converted = if target == source_name {
                temp.clone()
            } else {
                format!("{temp}.to_{target}()")
            };
            (vec![format!("let {temp}: {source_name} = {}", self.expr(value)?)], fits, converted)
        };
        let result = format!("std.Result<{target}, ()>");
        lines.push(format!(
            "if {fits} {{ {result}.Ok({converted}) }} else {{ {result}.Err(()) }}"
        ));
        Ok(Some(block(&lines)))
    }

    // Primitive integer TryFrom/TryInto input to a combinator that
    // structurally discards every error payload. The unit error is never
    // observed; coherence fixes the primitive conversion semantics and the
    // range test is exact.
    pub(super) fn integer_try_from_discarded_error(
        &mut self,
        conversion: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let Some((value, dest)) = self.integer_conversion(conversion) else {
            return Ok(None);
        };
        let source = self.check.expr_ty(value);
        if wide_int(source) || wide_int(dest) {
            return Ok(None);
        }
        let target = self.ty(dest)?;
        let source_name = self.ty(source)?;
        let bounds = |ty: Ty<'tcx>| {
            let (size, signed) = ty.int_size_and_signed(self.tcx);
            if signed {
                (size.signed_int_min(), size.signed_int_max())
            } else {
                (0, size.unsigned_int_max() as i128)
            }
        };
        let (min, max) = bounds(source);
        let (lower, upper) = bounds(dest);
        let temp = self.unique_local(format!("baConvertDisc{}", value.hir_id.local_id.as_u32()));
        let mut checks = Vec::new();
        if min < lower {
            checks.push(format!("{temp} >= {lower}"));
        }
        if max > upper {
            checks.push(format!("{temp} <= {upper}"));
        }
        let fits = if checks.is_empty() {
            "true".to_owned()
        } else {
            checks.join(" && ")
        };
        let converted = if target == source_name {
            temp.clone()
        } else {
            format!("{temp}.to_{target}()")
        };
        let result = format!("std.Result<{target}, ()>");
        let code = block(&[
            format!("let {temp}: {source_name} = {}", self.expr(value)?),
            format!("if {fits} {{ {result}.Ok({converted}) }} else {{ {result}.Err(()) }}"),
        ]);
        Ok(Some((code, result)))
    }

    // `try_from`/`try_into` feeding `.ok()` drops the error entirely, so the
    // conversion can lower straight to an Option: no error representation is
    // ever materialized. The input is evaluated exactly once, before the
    // range test, matching Rust's order.
    pub(super) fn integer_try_from_ok(
        &mut self,
        value: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> Code {
        let source = self.check.expr_ty(value);
        if wide_int(source) || wide_int(dest) || !source.is_integral() || !dest.is_integral() {
            return Err("unsupported integer conversion".into());
        }
        let source_name = self.ty(source)?;
        let target = self.ty(dest)?;
        let bounds = |ty: Ty<'tcx>| {
            let (size, signed) = ty.int_size_and_signed(self.tcx);
            if signed {
                (size.signed_int_min(), size.signed_int_max())
            } else {
                (0, size.unsigned_int_max() as i128)
            }
        };
        let (min, max) = bounds(source);
        let (lower, upper) = bounds(dest);
        let temp = self.unique_local(format!("baConvertOk{}", value.hir_id.local_id.as_u32()));
        let mut lines = vec![format!("let {temp}: {source_name} = {}", self.expr(value)?)];
        let mut checks = Vec::new();
        if min < lower {
            checks.push(format!("{temp} >= {lower}"));
        }
        if max > upper {
            checks.push(format!("{temp} <= {upper}"));
        }
        let fits = if checks.is_empty() {
            "true".to_owned()
        } else {
            checks.join(" && ")
        };
        let converted = if target == source_name {
            temp
        } else {
            format!("{temp}.to_{target}()")
        };
        let option = self.ty(output)?;
        lines.push(format!(
            "if {fits} {{ {option}.Some({converted}) }} else {{ {option}.None }}"
        ));
        Ok(block(&lines))
    }

    // `TryFrom` integer conversion followed by `unwrap`. The range assert is
    // the unwrap trap; conversion methods are exact after that assert.
    pub(super) fn integer_try_from_unwrap(
        &mut self,
        value: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
    ) -> Code {
        let source = self.check.expr_ty(value);
        if wide_int(source) || wide_int(dest) || !source.is_integral() || !dest.is_integral() {
            return Err("unsupported integer conversion".into());
        }
        let source_name = self.ty(source)?;
        let target = self.ty(dest)?;
        let bounds = |ty: Ty<'tcx>| {
            let (size, signed) = ty.int_size_and_signed(self.tcx);
            if signed {
                (size.signed_int_min(), size.signed_int_max())
            } else {
                (0, size.unsigned_int_max() as i128)
            }
        };
        let (min, max) = bounds(source);
        let (lower, upper) = bounds(dest);
        let temp = self.unique_local(format!("baConvert{}", value.hir_id.local_id.as_u32()));
        let mut lines = vec![format!("let {temp}: {source_name} = {}", self.expr(value)?)];
        let mut checks = Vec::new();
        if min < lower {
            checks.push(format!("{temp} >= {lower}"));
        }
        if max > upper {
            checks.push(format!("{temp} <= {upper}"));
        }
        if !checks.is_empty() {
            lines.push(format!("assert {}", checks.join(" && ")));
        }
        lines.push(if target == source_name {
            temp
        } else {
            format!("{temp}.to_{target}()")
        });
        Ok(block(&lines))
    }

    // Validate before narrowing the count to Blood's same-width RHS.
    // For unchecked shifts, Rust masks the count to the operand width.
    pub(super) fn shift_count(&mut self, target: Ty<'tcx>, expr: &'tcx Expr<'tcx>) -> Code {
        let source = self.check.expr_ty(expr).peel_refs();
        let target = target.peel_refs();
        if !source.is_integral() || !target.is_integral() {
            return Err("non-integer shift".into());
        }
        let width = target.int_size_and_signed(self.tcx).0.bits();
        let target_ty = if wide_int(target) {
            "u64".to_owned()
        } else {
            self.ty(target)?
        };
        // A valid literal count fits the LHS even when rustc inferred a
        // wider RHS. Compare its original magnitude before dropping the suffix.
        if let E::Lit(lit) = expr.kind
            && let LitKind::Int(n, _) = lit.node
        {
            if n.get() < u128::from(width) {
                return Ok(format!("{}{target_ty}", n.get()));
            }
            return Err("unsupported width".into());
        }
        if wide_int(source) {
            let raw = self.wide_value(expr)?;
            let count = self.unique_local(format!("baShiftWide{}", expr.hir_id.local_id.as_u32()));
            let mut lines = vec![format!("let {count}: (u64, u64) = {raw}")];
            let bits = if self.tcx.sess.overflow_checks() {
                lines.push(format!("assert {count}.1 == 0 && {count}.0 < {width}"));
                format!("{count}.0")
            } else {
                format!("({count}.0 & {}u64)", width - 1)
            };
            let result = if target_ty == "u64" {
                bits
            } else {
                format!("{bits}.to_{target_ty}()")
            };
            return Ok(with_setup(lines, result));
        }
        let source_ty = self.ty(source)?;
        let raw = self.expr(expr)?;
        let mut lines = Vec::new();
        let count = self.scalar_atom(expr, &raw, &source_ty).unwrap_or_else(|| {
            let count = self.unique_local(format!("baShift{}", expr.hir_id.local_id.as_u32()));
            lines.push(format!("let {count}: {source_ty} = {raw}"));
            count
        });
        let checked = self.tcx.sess.overflow_checks();
        if checked {
            if source.is_signed() {
                lines.push(format!("assert {count} >= 0"));
            }
            // All nonnegative i8 counts fit a 128-bit shift. The upper
            // bound itself would overflow the type of the comparison.
            if source_ty != "i8" || width != 128 {
                lines.push(format!("assert {count} < {width}"));
            }
        }
        let value = if source_ty == target_ty {
            count
        } else {
            format!("{count}.to_{target_ty}()")
        };
        let result = if checked {
            value
        } else {
            format!("({value} & {})", width - 1)
        };
        Ok(with_setup(lines, result))
    }

    // Only inherent primitive methods, never an extension trait with the same name.
    pub(super) fn integer_impl(&self, id: DefId) -> Option<Ty<'tcx>> {
        let imp = self.tcx.impl_of_assoc(id)?;
        if id.is_local() || !matches!(self.tcx.def_kind(imp), DefKind::Impl { of_trait: false }) {
            return None;
        }
        let ty = self
            .tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization();
        ty.is_integral().then_some(ty)
    }

    // Only chain through known primitive methods. In particular, a call that
    // mutates the receiver's source in a nested RHS still needs a snapshot.
    pub(super) fn simple_integer_chain(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let ty = self.check.expr_ty(expr);
        if !ty.is_integral() || wide_int(ty) {
            return false;
        }
        match expr.kind {
            E::Lit(_) => true,
            E::Path(ref path) => {
                matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(id)
                    if self.bindings.get(&id).is_none_or(|value| plain_name(value)))
            }
            // A no-op cast can leave an unsuffixed literal without context.
            E::Cast(arg, _) => {
                self.simple_integer_chain(arg)
                    && self.check.expr_ty(arg).int_size_and_signed(self.tcx)
                        != ty.int_size_and_signed(self.tcx)
            }
            E::MethodCall(_, receiver, args, _) => {
                self.check
                    .type_dependent_def_id(expr.hir_id)
                    .is_some_and(|id| {
                        self.integer_impl(id).is_some()
                            && direct_method(self.tcx.item_name(id).as_str())
                    })
                    && self.simple_integer_chain(receiver)
                    && args.iter().all(|arg| self.simple_integer_chain(arg))
            }
            _ => false,
        }
    }

    pub(super) fn big_endian_bytes(&self, name: &str) -> bool {
        name.ends_with("_be_bytes")
            || (name.ends_with("_ne_bytes") && self.tcx.data_layout.endian == rustc_abi::Endian::Big)
    }

    pub(super) fn encode_bytes(
        &mut self,
        e: &'tcx Expr<'tcx>,
        number: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
    ) -> Code {
        if self.check.expr_ty(receiver).peel_refs() != number {
            return Err("overloaded byte conversion receiver".into());
        }
        let width = self.scalar_width(number).ok_or("unsupported byte width")?;
        let unsigned = format!("u{width}");
        let bits = self.unique_local(format!("baByteBits{}", e.hir_id.local_id.as_u32()));
        // Snapshot the typed value before extracting bits, including NaN payloads.
        let held = self.unique_local(format!("baNumber{}", e.hir_id.local_id.as_u32()));
        let conversion = if number.is_floating_point() {
            format!("{held}.to_bits()")
        } else if number.is_signed() {
            format!("{held}.to_{unsigned}()")
        } else {
            held.clone()
        };
        let bytes = Self::byte_expressions(&bits, width, self.big_endian_bytes(name));
        Ok(block(&[
            format!("let {held}: {} = {}", self.ty(number)?, self.expr(receiver)?),
            format!("let {bits}: {unsigned} = {conversion}"),
            format!("[{}]", bytes.join(", ")),
        ]))
    }

    // Reading a packed scalar from a slice uses the same bit assembly as
    // the intrinsic on [u8; N]. The caller checks the complete input size.
    pub(super) fn scalar_from_bytes(
        &self,
        number: Ty<'tcx>,
        source: &str,
        offset: Option<&str>,
        big_endian: bool,
    ) -> Code {
        let width = self.scalar_width(number).ok_or("unsupported byte width")?;
        let ty = self.ty(number)?;
        let mut parts = Vec::new();
        for i in 0..width / 8 {
            let at = match offset {
                Some(base) => format!("{base} + {i}u64"),
                None => i.to_string(),
            };
            let byte = format!("{source}[{at}]");
            if width == 8 {
                parts.push(byte);
            } else {
                let shift = if big_endian { width - 8 - 8 * i } else { 8 * i };
                parts.push(format!("({byte}.to_u{width}() << {shift})"));
            }
        }
        let combined = parts.join(" | ");
        Ok(if number.is_floating_point() {
            format!("{ty}.from_bits({combined})")
        } else if number.is_signed() {
            format!("({combined}).to_{ty}()")
        } else if width == 8 {
            combined
        } else {
            format!("({combined})")
        })
    }

    pub(super) fn byte_expressions(bits: &str, width: u64, big_endian: bool) -> Vec<String> {
        let unsigned = format!("u{width}");
        (0..width / 8)
            .map(|i| {
                let shift = if big_endian { width - 8 - 8 * i } else { 8 * i };
                if width == 8 {
                    bits.to_owned()
                } else {
                    format!("(({bits} >> {shift}) & 255{unsigned}).to_u8()")
                }
            })
            .collect()
    }

    pub(super) fn integer(
        &mut self,
        e: &'tcx Expr<'tcx>,
        integer: Ty<'tcx>,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if self.check.expr_ty(receiver).peel_refs() != integer {
            return Err("non-primitive integer receiver or overloaded dereference".into());
        }
        let name = self.tcx.item_name(id);
        let name = name.as_str();
        if wide_int(integer) {
            return self.wide_method(receiver, name, args, id, e.hir_id);
        }
        if matches!(name, "to_be_bytes" | "to_le_bytes" | "to_ne_bytes") && args.is_empty() {
            return self.encode_bytes(e, integer, receiver, name);
        }
        let ty = self.ty(integer)?;
        let width = integer.int_size_and_signed(self.tcx).0.bits();
        let unsigned = format!("u{width}");
        let suffix = e.hir_id.local_id.as_u32();
        // The pow loop mutates both operands. A computed RHS may also
        // overwrite the receiver's source, so snapshot both in Rust order.
        let snapshot = matches!(name, "pow" | "saturating_pow" | "midpoint" | "next_multiple_of")
            || args.iter().any(|arg| !self.simple_integer_chain(arg));
        let mut lines = Vec::new();
        let mut operand = |expr: &'tcx Expr<'tcx>, prefix: &str| -> Code {
            let mapped = self.ty(self.check.expr_ty(expr).peel_refs())?;
            let value = self.expr(expr)?;
            if !snapshot {
                if let Some(atom) = self.scalar_atom(expr, &value, &mapped) {
                    return Ok(atom);
                }
                if direct_method(name)
                    && matches!(expr.kind, E::MethodCall(..) | E::Cast(..))
                    && self.simple_integer_chain(expr)
                {
                    return Ok(value);
                }
            }
            let temp = self.unique_local(format!("{prefix}{suffix}"));
            lines.push(format!("let {temp}: {mapped} = {value}"));
            Ok(temp)
        };
        let x = operand(receiver, "baLhs")?;
        let y = if let [rhs] = args {
            operand(rhs, "baRhs")?
        } else {
            String::new()
        };
        let result = match (name, args) {
            ("midpoint", [_]) => {
                // Split the sum into common and differing bits to avoid
                // overflow. A signed shift rounds down, so negative odd
                // sums need one step back towards zero.
                let diff = self.unique_local(format!("baDiff{suffix}"));
                let floor = self.unique_local(format!("baFloor{suffix}"));
                lines.push(format!("let {diff}: {ty} = {x} ^ {y}"));
                lines.push(format!("let {floor}: {ty} = ({x} & {y}) + ({diff} >> 1)"));
                if integer.is_signed() {
                    format!("if {floor} < 0 {{ {floor} + ({diff} & 1) }} else {{ {floor} }}")
                } else {
                    floor
                }
            }
            ("swap_bytes", []) if integer.is_signed() => {
                format!("{x}.to_{unsigned}().swap_bytes().to_{ty}()")
            }
            ("unsigned_abs", []) if width < 32 => {
                // Widen before taking the magnitude so MIN also fits.
                format!("{x}.to_i32().unsigned_abs().to_{unsigned}()")
            }
            ("abs" | "unsigned_abs" | "reverse_bits" | "swap_bytes", []) => format!("{x}.{name}()"),
            ("is_negative", []) => format!("({x} < 0{ty})"),
            ("is_positive", []) => format!("({x} > 0{ty})"),
            ("wrapping_neg", []) => format!("0{ty}.wrapping_sub({x})"),
            ("wrapping_abs", []) if integer.is_signed() => {
                format!("(if {x} < 0{ty} {{ 0{ty}.wrapping_sub({x}) }} else {{ {x} }})")
            }
            ("isolate_lowest_one", []) => format!("({x} & 0{ty}.wrapping_sub({x}))"),
            (
                "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "saturating_add"
                | "saturating_mul",
                [_],
            ) => {
                format!("{x}.{name}({y})")
            }
            ("unchecked_add" | "unchecked_sub" | "unchecked_mul", [_]) => {
                // Overflow is outside the Rust contract of these unsafe
                // methods. Checked arithmetic is a valid refinement: every
                // defined input is exact, while overflowing input traps.
                let operator = match name {
                    "unchecked_add" => "+",
                    "unchecked_sub" => "-",
                    _ => "*",
                };
                format!("({x} {operator} {y})")
            }
            ("checked_add" | "checked_sub" | "checked_mul", [_]) => {
                format!("(try {x}.{name}({y})).ok()")
            }
            ("overflowing_add" | "overflowing_sub" | "overflowing_mul", [_]) => {
                let op = name.strip_prefix("overflowing_").unwrap();
                format!("({x}.wrapping_{op}({y}), (try {x}.checked_{op}({y})).is_err())")
            }
            ("to_ascii_lowercase" | "to_ascii_uppercase", []) if integer == self.tcx.types.u8 => {
                let test = if name == "to_ascii_lowercase" {
                    super::calls::ascii_ranges(&x, u8::is_ascii_uppercase)
                } else {
                    super::calls::ascii_ranges(&x, u8::is_ascii_lowercase)
                };
                format!("(if {test} {{ {x} ^ 32u8 }} else {{ {x} }})")
            }
            ("is_power_of_two", []) if !integer.is_signed() => {
                format!("({x} != 0 && ({x} & {x}.wrapping_sub(1)) == 0)")
            }
            ("next_power_of_two", []) if !integer.is_signed() => {
                let bits = self.unique_local(format!("baPowerBits{suffix}"));
                let mut inner = vec![format!("let {bits}: {ty} = {x} - 1")];
                let mut shift = 1;
                while shift < width {
                    inner.push(format!("{bits} = {bits} | ({bits} >> {shift})"));
                    shift *= 2;
                }
                inner.push(if self.tcx.sess.overflow_checks() {
                    format!("{bits} + 1")
                } else {
                    format!("{bits}.wrapping_add(1)")
                });
                format!("if {x} <= 1 {{ 1 }} else {{\n{}\n}}", block(&inner))
            }
            ("pow", [_]) => {
                // Skip the final square, which can overflow when the power fits.
                let power = self.unique_local(format!("baPower{suffix}"));
                lines.push(format!("let {power}: {ty} = 1"));
                lines.push(format!("while {y} > 0 {{\n    if ({y} & 1) == 1 {{ {power} = {power} * {x} }}\n    {y} = {y} >> 1\n    if {y} > 0 {{ {x} = {x} * {x} }}\n}}"));
                power
            }
            ("saturating_pow", [_]) if !integer.is_signed() => {
                // Exponentiation by squaring is monotone for unsigned values,
                // so saturating each partial product is equivalent to the
                // checked-power-then-MAX primitive implementation. Skip the
                // final square: it cannot change the already saturated result.
                let power = self.unique_local(format!("baPower{suffix}"));
                lines.push(format!("let {power}: {ty} = 1"));
                lines.push(format!("while {y} > 0 {{\n    if ({y} & 1) == 1 {{ {power} = {power}.saturating_mul({x}) }}\n    {y} = {y} >> 1\n    if {y} > 0 {{ {x} = {x}.saturating_mul({x}) }}\n}}"));
                power
            }
            ("next_multiple_of", [_]) if !integer.is_signed() => {
                let remainder = self.unique_local(format!("baRemainder{suffix}"));
                lines.push(format!("let {remainder}: {ty} = {x} % {y}"));
                let add = if self.tcx.sess.overflow_checks() {
                    format!("{x} + ({y} - {remainder})")
                } else {
                    format!("{x}.wrapping_add({y} - {remainder})")
                };
                format!("if {remainder} == 0 {{ {x} }} else {{ {add} }}")
            }
            ("wrapping_div", [_]) => {
                lines.push(format!("assert {y} != 0"));
                if integer.is_signed() {
                    // MIN / -1 wraps to MIN. Avoid the overflowing division.
                    let min = integer.int_size_and_signed(self.tcx).0.signed_int_min();
                    format!("(if {x} == {min} && {y} == -1 {{ {x} }} else {{ {x} / {y} }})")
                } else {
                    format!("({x} / {y})")
                }
            }
            ("div_euclid" | "rem_euclid", [_]) => {
                lines.push(format!("assert {y} != 0"));
                if !integer.is_signed() {
                    let op = if name == "div_euclid" { "/" } else { "%" };
                    format!("({x} {op} {y})")
                } else {
                    // Both methods panic on MIN / -1 even with overflow checks off.
                    let min = integer.int_size_and_signed(self.tcx).0.signed_int_min();
                    lines.push(format!("assert !({x} == {min} && {y} == -1)"));
                    let rem = self.unique_local(format!("baRemEuclid{suffix}"));
                    lines.push(format!("let {rem}: {ty} = {x} % {y}"));
                    // Correct a negative truncated remainder without negating MIN.
                    if name == "div_euclid" {
                        let div = self.unique_local(format!("baDivEuclid{suffix}"));
                        lines.push(format!("let {div}: {ty} = {x} / {y}"));
                        format!(
                            "if {rem} < 0 {{ if {y} < 0 {{ {div} + 1 }} else {{ {div} - 1 }} }} else {{ {div} }}"
                        )
                    } else {
                        format!(
                            "if {rem} < 0 {{ if {y} < 0 {{ {rem} - {y} }} else {{ {rem} + {y} }} }} else {{ {rem} }}"
                        )
                    }
                }
            }
            ("saturating_sub", [_]) => {
                let min = if integer.is_signed() {
                    -(1i128 << (width - 1))
                } else {
                    0
                };
                let max = if integer.is_signed() { -min - 1 } else { 0 };
                let limit = if integer.is_signed() {
                    format!("if {y} < 0 {{ {max}{ty} }} else {{ {min}{ty} }}")
                } else {
                    format!("0{ty}")
                };
                format!("(try {x}.checked_sub({y})).ok().unwrap_or({limit})")
            }
            ("wrapping_shl" | "wrapping_shr" | "rotate_left" | "rotate_right", [rhs]) => {
                let shift = if let E::Lit(lit) = rhs.kind
                    && let LitKind::Int(n, _) = lit.node
                {
                    format!("{}{ty}", n.get() % u128::from(width))
                } else if ty == "u32" {
                    format!("({y} % {width}u32)")
                } else {
                    format!("({y} % {width}u32).to_{ty}()")
                };
                match name {
                    "wrapping_shl" => format!("({x} << {shift})"),
                    "wrapping_shr" => format!("({x} >> {shift})"),
                    _ => format!("{x}.{name}({shift})"),
                }
            }
            ("abs_diff", [_]) => {
                let diff = format!(
                    "if {x} >= {y} {{ {x}.wrapping_sub({y}) }} else {{ {y}.wrapping_sub({x}) }}"
                );
                if integer.is_signed() {
                    format!("({diff}).to_{unsigned}()")
                } else {
                    format!("({diff})")
                }
            }
            ("is_multiple_of", [_]) if !integer.is_signed() => {
                format!("(if {y} == 0 {{ {x} == 0 }} else {{ {x} % {y} == 0 }})")
            }
            ("div_ceil", [_]) if !integer.is_signed() => {
                format!("(if {x} % {y} > 0 {{ {x} / {y} + 1 }} else {{ {x} / {y} }})")
            }
            ("leading_zeros" | "trailing_zeros" | "count_ones" | "ilog2" | "bit_width", []) => {
                let bits = self.unique_local(format!("baBits{suffix}"));
                let count = self.unique_local(format!("baCount{suffix}"));
                let raw = if integer.is_signed() {
                    format!("{x}.to_{unsigned}()")
                } else {
                    x.clone()
                };
                if name == "ilog2" {
                    lines.push(format!("assert {x} > 0"));
                }
                lines.push(format!("let {bits}: {unsigned} = {raw}"));
                lines.push(format!("let {count}: u32 = 0"));
                match name {
                    "count_ones" => lines.push(count_set_bits(&bits, &count)),
                    "trailing_zeros" => lines.push(format!("while {count} < {width} && ({bits} & 1) == 0 {{ {bits} = {bits} >> 1\n{count} += 1 }}")),
                    _ => lines.push(format!("while {bits} != 0 {{ {bits} = {bits} >> 1\n{count} += 1 }}")),
                }
                match name {
                    "leading_zeros" => format!("{width}u32 - {count}"),
                    "ilog2" => format!("{count} - 1"),
                    _ => count,
                }
            }
            _ => return Err(format!("method {}", self.tcx.def_path_str(id))),
        };
        Ok(with_setup(lines, result))
    }
}
