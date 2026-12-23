use super::*;

#[derive(PartialEq)]
enum Overflow {
    Trap,
    Wrap,
    Flag,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn direct_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if wide_int(self.check.expr_ty(expr)) {
            self.wide_value(expr)
        } else {
            self.expr(expr)
        }
    }

    pub(super) fn wide_compare(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        let x = self.unique_local(format!("baLhs{}", lhs.hir_id.local_id.as_u32()));
        let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
        let high = |name: &str| {
            if self.check.expr_ty(lhs).is_signed() {
                format!("{name}.1.to_i64()")
            } else {
                format!("{name}.1")
            }
        };
        let comparison = format!(
            "if {x}.1 == {y}.1 {{ {x}.0 {op} {y}.0 }} else {{ {} {op} {} }}",
            high(&x),
            high(&y)
        );
        Ok(block(&[
            format!("let {x}: (u64, u64) = {}", self.wide_value(lhs)?),
            format!("let {y}: (u64, u64) = {}", self.wide_value(rhs)?),
            comparison,
        ]))
    }

    // Store the low word first and the high word second, both unsigned.
    // Only operations with an explicit pair implementation can consume it.
    pub(super) fn wide_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        let dest = self.check.expr_ty(expr);
        match expr.kind {
            E::Block(..) | E::If(..) | E::Match(..) => self.expr(expr),
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)) =>
            {
                self.path(expr, path)
            }
            E::Path(ref path)
                if let Res::Def(hir::def::DefKind::Const | hir::def::DefKind::AssocConst, id) =
                    self.check.qpath_res(path, expr.hir_id) =>
            {
                self.associated_scalar(id, expr)
            }
            E::Lit(lit) if let LitKind::Int(n, _) = lit.node => {
                let n = n.get();
                Ok(format!("({}u64, {}u64)", n as u64, n >> 64))
            }
            E::Cast(arg, _) => self.wide_cast(arg, dest),
            E::Field(tuple, field) if matches!(self.check.expr_ty(tuple).kind(), ty::Tuple(_)) => {
                Ok(format!("({}).{field}", self.expr(tuple)?))
            }
            E::Binary(op, lhs, rhs)
                if matches!(op.node.as_str(), "+" | "-" | "*")
                    && matches!(dest.kind(), ty::Uint(ty::UintTy::U128))
                    && self.check.expr_ty(lhs) == dest
                    && self.check.expr_ty(rhs) == dest
                    && self.check.type_dependent_def_id(expr.hir_id).is_none() =>
            {
                let overflow = if self.tcx.sess.overflow_checks() {
                    Overflow::Trap
                } else {
                    Overflow::Wrap
                };
                self.wide_arithmetic(lhs, rhs, op.node.as_str(), overflow)
            }
            E::Binary(op, lhs, rhs)
                if matches!(op.node.as_str(), "<<" | ">>")
                    && self.check.expr_ty(lhs) == dest
                    && self.check.expr_ty(rhs).is_integral()
                    && self.check.type_dependent_def_id(expr.hir_id).is_none() =>
            {
                let value = self.wide_value(lhs)?;
                let count = self.shift_count(dest, rhs)?;
                self.wide_shift(lhs, value, count, op.node.as_str())
            }
            E::Call(fun, args)
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && (id.is_local()
                        || self.integer_impl(id).is_some_and(wide_int)
                        || matches!(args, [arg] if self.primitive_conversion(id, arg, dest))) =>
            {
                self.with_callee(fun, |lower| lower.call(expr, fun, args))
            }
            E::MethodCall(_, arg, args, _)
                if let Some(id) = self.check.type_dependent_def_id(expr.hir_id)
                    && (self.integer_impl(id).is_some_and(wide_int)
                        || self.primitive_conversion(id, arg, dest)
                        || id.is_local()) =>
            {
                self.method(expr, arg, args)
            }
            _ => Err("unsupported 128-bit expression".into()),
        }
    }

    fn wide_arithmetic(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
        overflow: Overflow,
    ) -> Code {
        let left = self.wide_value(lhs)?;
        let right = self.wide_value(rhs)?;
        let x = self.unique_local(format!("baLhs{}", lhs.hir_id.local_id.as_u32()));
        let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
        let mut lines = vec![
            format!("let {x}: (u64, u64) = {left}"),
            format!("let {y}: (u64, u64) = {right}"),
        ];
        let checked = overflow == Overflow::Trap;
        if op == "*" {
            // Split the low words into 32-bit halves. The two middle
            // products each have room for one previous half-word carry.
            lines.extend([
                format!("let a = {x}.0 & 4294967295u64"),
                format!("let b = {x}.0 >> 32"),
                format!("let c = {y}.0 & 4294967295u64"),
                format!("let d = {y}.0 >> 32"),
                "let mid = b * c + ((a * c) >> 32)".into(),
                "let upper = a * d + (mid & 4294967295u64)".into(),
                "let carry = b * d + (mid >> 32) + (upper >> 32)".into(),
                format!("let low = {x}.0.wrapping_mul({y}.0)"),
            ]);
            if checked {
                // A high-high product lies entirely above bit 127. Blood
                // checks overflow of the remaining high word operations.
                lines.push(format!("assert {x}.1 == 0 || {y}.1 == 0"));
                lines.push(format!("(low, carry + {x}.1 * {y}.0 + {x}.0 * {y}.1)"));
            } else {
                lines.push(format!("(low, carry.wrapping_add({x}.1.wrapping_mul({y}.0)).wrapping_add({x}.0.wrapping_mul({y}.1)))"));
            }
        } else {
            let (method, comparison) = if op == "+" {
                ("wrapping_add", "<")
            } else {
                ("wrapping_sub", ">")
            };
            lines.push(format!("let low = {x}.0.{method}({y}.0)"));
            lines.push(format!(
                "let carry = if low {comparison} {x}.0 {{ 1u64 }} else {{ 0u64 }}"
            ));
            if checked {
                lines.push(format!("(low, {x}.1 {op} {y}.1 {op} carry)"));
            } else {
                lines.push(format!("let high = {x}.1.{method}({y}.1).{method}(carry)"));
                if overflow == Overflow::Flag {
                    let flag = if self.check.expr_ty(lhs).is_signed() {
                        // Addition overflows for equal signs, subtraction for
                        // opposite signs, when the result changes sign.
                        let relation = if op == "+" { "==" } else { "!=" };
                        format!(
                            "(({x}.1 >> 63) {relation} ({y}.1 >> 63)) && ((high >> 63) != ({x}.1 >> 63))"
                        )
                    } else {
                        format!(
                            "high {comparison} {x}.1 || (high == {x}.1 && low {comparison} {x}.0)"
                        )
                    };
                    lines.push(format!("((low, high), {flag})"));
                } else {
                    lines.push("(low, high)".into());
                }
            }
        }
        Ok(block(&lines))
    }

    pub(super) fn wide_method(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let ty = self.check.expr_ty(receiver);
        if !wide_int(ty) {
            return Err("borrowed 128-bit receiver".into());
        }
        if let [rhs] = args
            && self.check.expr_ty(rhs) == ty
        {
            let operation = match name {
                "wrapping_add" => Some(("+", Overflow::Wrap)),
                "wrapping_sub" => Some(("-", Overflow::Wrap)),
                "wrapping_mul" => Some(("*", Overflow::Wrap)),
                "overflowing_add" => Some(("+", Overflow::Flag)),
                "overflowing_sub" => Some(("-", Overflow::Flag)),
                _ => None,
            };
            if let Some((op, overflow)) = operation {
                return self.wide_arithmetic(receiver, rhs, op, overflow);
            }
        }
        let value = self.wide_value(receiver)?;
        let suffix = receiver.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baWide{suffix}"));
        let mut lines = vec![format!("let {x}: (u64, u64) = {value}")];
        match (name, args) {
            ("wrapping_neg", []) => {
                lines.push(format!("let low = 0u64.wrapping_sub({x}.0)"));
                lines.push(format!("let high = 0u64.wrapping_sub({x}.1)"));
                lines.push("(low, if low == 0 { high } else { high.wrapping_sub(1) })".into());
            }
            ("wrapping_shl" | "wrapping_shr" | "rotate_left" | "rotate_right", [arg]) => {
                let count = format!("(({}) % 128u32).to_u64()", self.expr(arg)?);
                return self.wide_shift(receiver, value, count, name);
            }
            ("leading_zeros" | "ilog2", []) => {
                let bits = self.unique_local(format!("baBits{suffix}"));
                let count = self.unique_local(format!("baCount{suffix}"));
                if name == "ilog2" && ty.is_signed() {
                    lines.push(format!("assert {x}.1 <= {}u64", i64::MAX));
                }
                lines.push(format!(
                    "let {bits}: u64 = if {x}.1 == 0 {{ {x}.0 }} else {{ {x}.1 }}"
                ));
                lines.push(format!(
                    "let {count}: u32 = if {x}.1 == 0 {{ 0u32 }} else {{ 64u32 }}"
                ));
                lines.push(format!(
                    "while {bits} != 0 {{ {bits} = {bits} >> 1\n{count} += 1 }}"
                ));
                if name == "ilog2" {
                    lines.push(format!("assert {count} > 0"));
                    lines.push(format!("{count} - 1"));
                } else {
                    lines.push(format!("128u32 - {count}"));
                }
            }
            _ => return Err(format!("unsupported 128-bit method {name}")),
        }
        Ok(block(&lines))
    }

    // The caller has already checked or masked the count. Split off a
    // whole-word move first, so every remaining native shift is in 1..64.
    fn wide_shift(&self, lhs: &Expr<'tcx>, value: String, count: String, op: &str) -> Code {
        let suffix = lhs.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baWide{suffix}"));
        let n = self.unique_local(format!("baShiftBy{suffix}"));
        let lo = self.unique_local(format!("baLow{suffix}"));
        let hi = self.unique_local(format!("baHigh{suffix}"));
        let rotate = matches!(op, "rotate_left" | "rotate_right");
        let right = matches!(op, ">>" | "wrapping_shr" | "rotate_right");
        let signed = right && !rotate && self.check.expr_ty(lhs).is_signed();
        let fill = if signed {
            format!("({x}.1.to_i64() >> 63).to_u64()")
        } else {
            "0u64".into()
        };
        let new_lo = if right || rotate {
            format!("{x}.1")
        } else {
            fill.clone()
        };
        let new_hi = if !right || rotate {
            format!("{x}.0")
        } else {
            fill
        };
        let mut lines = vec![
            format!("let {x}: (u64, u64) = {value}"),
            format!("let {n}: u64 = {count}"),
            format!("let {lo}: u64 = if {n} >= 64 {{ {new_lo} }} else {{ {x}.0 }}"),
            format!("let {hi}: u64 = if {n} >= 64 {{ {new_hi} }} else {{ {x}.1 }}"),
            format!("{n} = {n} % 64"),
        ];
        let mut low = if right {
            format!("({lo} >> {n})")
        } else {
            format!("({lo} << {n})")
        };
        let mut high = if signed {
            format!("({hi}.to_i64() >> {n}.to_i64()).to_u64()")
        } else if right {
            format!("({hi} >> {n})")
        } else {
            format!("({hi} << {n})")
        };
        let carry = if right { "<<" } else { ">>" };
        if right || rotate {
            low.push_str(&format!(" | ({hi} {carry} (64u64 - {n}))"));
        }
        if !right || rotate {
            high.push_str(&format!(" | ({lo} {carry} (64u64 - {n}))"));
        }
        lines.push(format!(
            "if {n} == 0 {{ ({lo}, {hi}) }} else {{ ({low}, {high}) }}"
        ));
        Ok(block(&lines))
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

    pub(super) fn wide_fits(&mut self, value: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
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
}
