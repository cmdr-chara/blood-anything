use super::*;
use hir::def::DefKind;

impl<'tcx> Lower<'_, 'tcx> {
    // Store the low word first and the high word second, both unsigned.
    // Only conversions opt into this representation. Ordinary operators
    // must never treat the pair as a native integer.
    pub(super) fn wide_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        let dest = self.check.expr_ty(expr);
        match expr.kind {
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)) =>
            {
                self.path(expr, path)
            }
            E::Lit(lit) if let LitKind::Int(n, _) = lit.node => {
                let n = n.get();
                Ok(format!("({}u64, {}u64)", n as u64, n >> 64))
            }
            E::Cast(arg, _) => self.wide_cast(arg, dest),
            E::Call(fun, [arg])
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.primitive_conversion(id, arg, dest) =>
            {
                self.with_callee(fun, |lower| lower.wide_cast(arg, dest))
            }
            E::MethodCall(_, arg, [], _)
                if let Some(id) = self.check.type_dependent_def_id(expr.hir_id)
                    && self.primitive_conversion(id, arg, dest) =>
            {
                self.wide_cast(arg, dest)
            }
            _ => Err("unsupported 128-bit expression".into()),
        }
    }

    pub(super) fn wide_cast(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        if source.is_bool() && wide_int(dest) {
            let value = self.expr(arg)?;
            return Ok(format!("(if {value} {{ 1u64 }} else {{ 0u64 }}, 0u64)"));
        }
        if !(source.is_integral() || source.is_char()) || !dest.is_integral() {
            return Err("non-integer 128-bit conversion".into());
        }
        if wide_int(source) {
            let value = self.wide_value(arg)?;
            if wide_int(dest) {
                return Ok(value);
            }
            let ty = self.ty(dest)?;
            let low = format!("({value}).0");
            return Ok(if ty == "u64" {
                low
            } else {
                format!("{low}.to_{ty}()")
            });
        }
        let ty = self.ty(source)?;
        let value = self.expr(arg)?;
        let temp = self.unique_local(format!("baNarrow{}", arg.hir_id.local_id.as_u32()));
        let low = if ty == "u64" {
            temp.clone()
        } else {
            format!("{temp}.to_u64()")
        };
        let high = if source.is_signed() {
            format!("if {temp} < 0 {{ {}u64 }} else {{ 0u64 }}", u64::MAX)
        } else {
            "0u64".into()
        };
        Ok(block(&[
            format!("let {temp}: {ty} = {value}"),
            format!("({low}, {high})"),
        ]))
    }

    fn wide_fits(&mut self, value: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(value);
        let temp = self.unique_local(format!("baInput{}", value.hir_id.local_id.as_u32()));
        let ty = self.program.types.signature_type(source)?;
        let input = if wide_int(source) {
            self.wide_value(value)?
        } else {
            self.expr(value)?
        };
        let check = if wide_int(dest) {
            match (source.is_signed(), dest.is_signed(), wide_int(source)) {
                (true, false, false) => format!("{temp} >= 0"),
                (a, b, true) if a != b => format!("{temp}.1 <= {}u64", i64::MAX),
                _ => "true".into(),
            }
        } else {
            let (size, signed) = dest.int_size_and_signed(self.tcx);
            let max = if signed {
                size.signed_int_max() as u64
            } else {
                size.unsigned_int_max() as u64
            };
            let positive = format!("({temp}.1 == 0 && {temp}.0 <= {max}u64)");
            if signed && source.is_signed() {
                let min = size.signed_int_min() as u64;
                format!(
                    "{positive} || ({temp}.1 == {}u64 && {temp}.0 >= {min}u64)",
                    u64::MAX
                )
            } else {
                positive
            }
        };
        Ok(block(&[format!("let {temp}: {ty} = {input}"), check]))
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

    // Validate before narrowing the count to Blood's same-width RHS.
    // For unchecked shifts, Rust masks the count to the operand width.
    pub(super) fn shift_count(&mut self, target: Ty<'tcx>, expr: &'tcx Expr<'tcx>) -> Code {
        let source = self.check.expr_ty(expr).peel_refs();
        let target = target.peel_refs();
        if !source.is_integral() || !target.is_integral() {
            return Err("non-integer shift".into());
        }
        let width = target.int_size_and_signed(self.tcx).0.bits();
        let target_ty = self.ty(target)?;
        // A valid literal count fits the LHS even when rustc inferred a
        // wider RHS. Compare its original magnitude before dropping the suffix.
        if let E::Lit(lit) = expr.kind
            && let LitKind::Int(n, _) = lit.node
            && n.get() < u128::from(width)
        {
            return Ok(format!("{}{target_ty}", n.get()));
        }
        let count = format!("baShift{}", expr.hir_id.local_id.as_u32());
        let source_ty = self.ty(source)?;
        let mut lines = vec![format!("let {count}: {source_ty} = {}", self.expr(expr)?)];
        let checked = self.tcx.sess.overflow_checks();
        if checked {
            if source.is_signed() {
                lines.push(format!("assert {count} >= 0"));
            }
            lines.push(format!("assert {count} < {width}"));
        }
        let value = if source_ty == target_ty {
            count
        } else {
            format!("{count}.to_{target_ty}()")
        };
        lines.push(if checked {
            value
        } else {
            format!("({value} & {})", width - 1)
        });
        Ok(block(&lines))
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
        let ty = self.ty(integer)?;
        let width = integer.int_size_and_signed(self.tcx).0.bits();
        let unsigned = format!("u{width}");
        // Snapshot both operands in Rust order. Overflow, comparisons and
        // masked shifts can otherwise evaluate the same expression twice.
        let suffix = e.hir_id.local_id.as_u32();
        let x = format!("baLhs{suffix}");
        let y = format!("baRhs{suffix}");
        let mut lines = vec![format!("let {x}: {ty} = {}", self.expr(receiver)?)];
        if let [rhs] = args {
            let rhs_ty = self.ty(self.check.expr_ty(rhs))?;
            lines.push(format!("let {y}: {rhs_ty} = {}", self.expr(rhs)?));
        }
        let result = match (name, args) {
            ("swap_bytes", []) if integer.is_signed() => {
                format!("{x}.to_{unsigned}().swap_bytes().to_{ty}()")
            }
            ("unsigned_abs", []) if width < 32 => {
                // Widen before taking the magnitude so MIN also fits.
                format!("{x}.to_i32().unsigned_abs().to_{unsigned}()")
            }
            ("abs" | "unsigned_abs" | "reverse_bits" | "swap_bytes", []) => format!("{x}.{name}()"),
            ("wrapping_neg", []) => format!("0{ty}.wrapping_sub({x})"),
            ("isolate_lowest_one", []) => format!("({x} & 0{ty}.wrapping_sub({x}))"),
            (
                "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "saturating_add"
                | "saturating_mul",
                [_],
            ) => {
                format!("{x}.{name}({y})")
            }
            ("checked_add" | "checked_sub" | "checked_mul", [_]) => {
                format!("(try {x}.{name}({y})).ok()")
            }
            ("overflowing_add" | "overflowing_sub" | "overflowing_mul", [_]) => {
                let op = name.strip_prefix("overflowing_").unwrap();
                format!("({x}.wrapping_{op}({y}), (try {x}.checked_{op}({y})).is_err())")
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
            ("wrapping_shl" | "wrapping_shr" | "rotate_left" | "rotate_right", [_]) => {
                let shift = format!("({y} % {width}u32)");
                let shift = if ty == "u32" {
                    shift
                } else {
                    format!("{shift}.to_{ty}()")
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
                    diff
                }
            }
            ("is_multiple_of", [_]) if !integer.is_signed() => {
                format!("if {y} == 0 {{ {x} == 0 }} else {{ {x} % {y} == 0 }}")
            }
            ("leading_zeros" | "trailing_zeros" | "count_ones" | "ilog2", []) => {
                let bits = format!("baBits{suffix}");
                let count = format!("baCount{suffix}");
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
                    "count_ones" => lines.push(format!("while {bits} != 0 {{ {bits} = {bits} & ({bits} - 1)\n{count} += 1 }}")),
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
        lines.push(result);
        Ok(block(&lines))
    }
}
