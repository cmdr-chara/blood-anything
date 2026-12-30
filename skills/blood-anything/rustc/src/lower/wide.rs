use super::*;

#[derive(PartialEq)]
pub(super) enum Overflow {
    Trap,
    Wrap,
    Flag,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn direct_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if let Some(place) = self.temporary_loan_roots.get(&expr.hir_id) {
            return Ok(place.clone());
        }
        if wide_int(self.check.expr_ty(expr)) {
            self.wide_value(expr)
        } else {
            self.text_copy_value(expr)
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
        let comparison = Self::wide_compare_parts(&x, &y, op, self.check.expr_ty(lhs).is_signed());
        Ok(block(&[
            format!("let {x}: (u64, u64) = {}", self.wide_value(lhs)?),
            format!("let {y}: (u64, u64) = {}", self.wide_value(rhs)?),
            comparison,
        ]))
    }

    pub(super) fn wide_compare_parts(x: &str, y: &str, op: &str, signed: bool) -> String {
        let high = |name: &str| {
            if signed {
                format!("{name}.1.to_i64()")
            } else {
                format!("{name}.1")
            }
        };
        format!(
            "if {x}.1 == {y}.1 {{ {x}.0 {op} {y}.0 }} else {{ {} {op} {} }}",
            high(&x),
            high(&y)
        )
    }

    // Core forwards bitwise operators on &i128 and &u128 to the same
    // primitive operation on copies. Check the selected trait impl and
    // both input types before using the erased values as limbs.
    fn wide_bitwise_inputs(
        &self,
        expr: &'tcx Expr<'tcx>,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
    ) -> bool {
        let dest = self.check.expr_ty(expr);
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return self.check.expr_ty(lhs) == dest && self.check.expr_ty(rhs) == dest;
        };
        if !wide_int(dest) || ![lhs, rhs].into_iter().all(|arg| {
            let ty = self.check.expr_ty(arg);
            ty == dest || matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == dest)
        }) {
            return false;
        }
        let method = self.resolve(id, expr.hir_id);
        method.krate == id.krate && self.tcx.trait_impl_of_assoc(method).is_some()
    }

    // In a monomorphized generic body rustc still records the trait method
    // for a primitive integer operator. The impl it selects is the compiler's
    // arithmetic for that exact primitive, so the operation is the built-in
    // one even though typeck kept a witness edge.
    fn primitive_wide_operator(
        &self,
        expr: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
        item: crate::LangItem,
    ) -> bool {
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return true;
        };
        let (target, _) = self.resolved(id, self.check.node_args(expr.hir_id));
        let Some(imp) = self.tcx.trait_impl_of_assoc(target) else {
            return false;
        };
        let tr = self
            .tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization()
            .def_id;
        self.tcx.is_lang_item(tr, item)
            && matches!(self.tcx.crate_name(imp.krate).as_str(), "core" | "std")
            && self
                .tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization()
                == dest
    }

    // Store the low word first and the high word second, both unsigned.
    // Only operations with an explicit pair implementation can consume it.
    pub(super) fn wide_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if let Some(code) = self.expr_substitutions.get(&expr.hir_id) {
            return Ok(code.clone());
        }
        let dest = self.check.expr_ty(expr);
        match expr.kind {
            E::Block(..) | E::If(..) | E::Match(..) => self.expr(expr),
            E::Index(..) => self.expr(expr),
            E::Unary(UnOp::Deref, arg) if self.check.expr_ty(arg).is_ref() => self.expr(arg),
            E::DropTemps(inner) | E::AddrOf(_, _, inner) | E::Use(inner, _) => {
                self.wide_value(inner)
            }
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)) =>
            {
                self.path(expr, path)
            }
            E::Path(ref path)
                if let Res::Def(hir::def::DefKind::Const | hir::def::DefKind::AssocConst, id) =
                    self.check.qpath_res(path, expr.hir_id) =>
            {
                self.associated_constant(id, expr)
            }
            E::Lit(lit) if let LitKind::Int(n, _) = lit.node => {
                let n = n.get();
                Ok(format!("({}u64, {}u64)", n as u64, n >> 64))
            }
            E::MethodCall(segment, receiver, [], _)
                if matches!(segment.ident.name.as_str(), "clone" | "to_owned")
                    && wide_int(dest)
                    && self.check.expr_ty(receiver) == dest
                    && self.check.type_dependent_def_id(expr.hir_id).is_some_and(|id| {
                        let resolved = self.resolve(id, expr.hir_id);
                        let method_trait = |method| {
                            self.tcx.trait_of_assoc(method).or_else(|| {
                                self.tcx.trait_impl_of_assoc(method).map(|imp| {
                                    self.tcx
                                        .impl_trait_ref(imp)
                                        .instantiate_identity()
                                        .skip_normalization()
                                        .def_id
                                })
                            })
                        };
                        let tr = method_trait(resolved).or_else(|| method_trait(id));
                        if segment.ident.name.as_str() == "clone" {
                            tr.is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Clone))
                        } else {
                            tr.is_some_and(|tr| self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("ToOwned"), tr))
                        }
                    }) =>
            {
                // Wide integer primitives are Copy. Their standard Clone and
                // blanket ToOwned implementations are bit-preserving copies;
                // custom implementations cannot exist for these primitive types.
                self.wide_value(receiver)
            }
            E::Cast(arg, _) => self.wide_cast(arg, dest),
            E::Field(base, field) => {
                let name = match self.check.expr_ty_adjusted(base).peel_refs().kind() {
                    ty::Adt(..) => ident(field),
                    ty::Tuple(fields) if fields.len() == 1 => ident(field),
                    _ => field.to_string(),
                };
                Ok(format!("({}).{name}", self.expr(base)?))
            }
            // A local Neg implementation may return a wide integer even
            // when the operand has a completely different representation.
            E::Unary(UnOp::Neg, arg)
                if wide_int(dest)
                    && let Some(id) = self.check.type_dependent_def_id(expr.hir_id) =>
            {
                let (target, args) = self.resolved(id, self.check.node_args(expr.hir_id));
                if !target.is_local() {
                    return Err("overloaded unary operation".into());
                }
                self.invoke(self.call_key(target, args)?, &[arg], None)
            }
            E::Unary(UnOp::Neg, arg)
                if wide_int(dest)
                    && dest.is_signed()
                    && matches!(arg.kind, E::Lit(lit)
                        if matches!(lit.node, LitKind::Int(n, _) if n.get() == 1u128 << 127)) =>
            {
                // A negative decimal literal with exactly this magnitude is
                // Rust's spelling of i128::MIN, not a runtime negation that
                // overflows. Modulo two's complement gives the same pair.
                self.wide_value(arg)
            }
            E::Unary(UnOp::Neg, arg) if wide_int(dest) && self.check.expr_ty(arg) == dest => {
                let value = self.wide_value(arg)?;
                let x = self.unique_local(format!("baWideNeg{}", arg.hir_id.local_id.as_u32()));
                let low = self.unique_local(format!("baWideNegLow{}", arg.hir_id.local_id.as_u32()));
                let high0 = self.unique_local(format!("baWideNegHigh0{}", arg.hir_id.local_id.as_u32()));
                let high = self.unique_local(format!("baWideNegHigh{}", arg.hir_id.local_id.as_u32()));
                let mut lines = vec![
                    format!("let {x}: (u64, u64) = {value}"),
                ];
                if dest.is_signed() && self.tcx.sess.overflow_checks() {
                    lines.push(format!(
                        "assert !({x}.0 == 0 && {x}.1 == 9223372036854775808u64)"
                    ));
                }
                lines.extend([
                    format!("let {low}: u64 = 0u64.wrapping_sub({x}.0)"),
                    format!("let {high0}: u64 = 0u64.wrapping_sub({x}.1)"),
                    format!("let {high}: u64 = if {x}.0 != 0 {{ {high0}.wrapping_sub(1) }} else {{ {high0} }}"),
                    format!("({low}, {high})"),
                ]);
                Ok(block(&lines))
            }
            E::Unary(UnOp::Not, arg) if dest.is_integral() => {
                let value = self.wide_value(arg)?;
                let x = self.unique_local(format!("baWide{}", arg.hir_id.local_id.as_u32()));
                Ok(block(&[
                    format!("let {x}: (u64, u64) = {value}"),
                    format!("(~{x}.0, ~{x}.1)"),
                ]))
            }
            E::Binary(op, lhs, rhs)
                if matches!(op.node.as_str(), "&" | "|" | "^")
                    && self.wide_bitwise_inputs(expr, lhs, rhs) =>
            {
                let left = self.direct_value(lhs)?;
                let right = self.direct_value(rhs)?;
                let x = self.unique_local(format!("baLhs{}", lhs.hir_id.local_id.as_u32()));
                let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
                let op = op.node.as_str();
                Ok(block(&[
                    format!("let {x}: (u64, u64) = {left}"),
                    format!("let {y}: (u64, u64) = {right}"),
                    format!("({x}.0 {op} {y}.0, {x}.1 {op} {y}.1)"),
                ]))
            }
            // Two signed operands widened from at most 64 bits have a
            // product in [-2^126, 2^126]. Its low 128 bits are the exact
            // two's-complement result even with overflow checks enabled.
            E::Binary(op, lhs, rhs)
                if op.node.as_str() == "*"
                    && dest == self.tcx.types.i128
                    && self.check.type_dependent_def_id(expr.hir_id).is_none()
                    && [lhs, rhs].iter().all(|operand| {
                        matches!(operand.kind, E::Cast(source, _)
                            if self.check.expr_ty(operand) == dest
                                && self.check.expr_ty(source).is_signed()
                                && !wide_int(self.check.expr_ty(source)))
                    }) =>
            {
                self.wide_arithmetic(lhs, rhs, "*", Overflow::Wrap, false)
            }
            E::Binary(op, lhs, rhs)
                if matches!(op.node.as_str(), "+" | "-" | "*")
                    && wide_int(dest)
                    && self.check.expr_ty(lhs) == dest
                    && self.check.expr_ty(rhs) == dest
                    && self.primitive_wide_operator(
                        expr,
                        dest,
                        match op.node.as_str() {
                            "+" => crate::LangItem::Add,
                            "-" => crate::LangItem::Sub,
                            _ => crate::LangItem::Mul,
                        },
                    ) =>
            {
                let overflow = if self.tcx.sess.overflow_checks() {
                    Overflow::Trap
                } else {
                    Overflow::Wrap
                };
                self.wide_arithmetic(lhs, rhs, op.node.as_str(), overflow, false)
            }
            E::Binary(op, lhs, rhs)
                if matches!(op.node.as_str(), "/" | "%")
                    && wide_int(dest)
                    && self.check.expr_ty(lhs) == dest
                    && self.check.expr_ty(rhs) == dest
                    && self.check.type_dependent_def_id(expr.hir_id).is_none() =>
            {
                if dest.is_signed() {
                    self.wide_signed_divrem(lhs, rhs, op.node.as_str(), false)
                } else {
                    self.wide_unsigned_divrem(lhs, rhs, op.node.as_str(), false)
                }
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
                if let ty::FnDef(id, types) = *self.check.expr_ty(fun).kind()
                    && (id.is_local()
                        || self.tcx.trait_of_assoc(id).is_some_and(|owner| {
                            self.tcx.is_lang_item(owner, crate::LangItem::Neg)
                                && self.resolved(id, types.skip_binder()).0.is_local()
                        })
                        || self.integer_impl(id).is_some_and(wide_int)
                        || matches!(args, [arg] if self.primitive_conversion(id, arg, dest))) =>
            {
                self.with_callee(fun, |lower| lower.call(expr, fun, args))
            }
            E::MethodCall(_, arg, args, _)
                if let Some(id) = self.check.type_dependent_def_id(expr.hir_id)
                    && (self.resolve(id, expr.hir_id).is_local()
                        || (self.tcx.item_name(id).as_str() == "product"
                            && self.tcx.trait_of_assoc(id) == self.tcx.lang_items().iterator_trait())
                        || self.check.expr_ty(arg).peel_refs().ty_adt_def()
                            .is_some_and(|def| crate::types::is_duration(self.tcx, def.did()))
                        || self.integer_impl(id).is_some_and(wide_int)
                        || self.wide_ord_method(id, self.tcx.item_name(id).as_str())
                        || self.primitive_conversion(id, arg, dest)
                        || (matches!(self.tcx.item_name(id).as_str(), "unwrap" | "expect")
                            && self.tcx.trait_of_assoc(id).is_none()
                            && matches!(
                                self.check.expr_ty(arg).kind(),
                                ty::Adt(def, payload_args)
                                    if (self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                                        || result_parts(self.tcx, self.check.expr_ty(arg)).is_some())
                                        && payload_args.type_at(0) == dest
                            ))) =>
            {
                self.method(expr, arg, args)
            }
            _ => Err("unsupported 128-bit expression".into()),
        }
    }

    // Built-in compound assignment evaluates the RHS before reading the
    // destination. Binary operators and method calls evaluate left to right.
    pub(super) fn wide_operands(x: &str, left: String, y: &str, right: String, compound: bool) -> Vec<String> {
        let lhs = format!("let {x}: (u64, u64) = {left}");
        let rhs = format!("let {y}: (u64, u64) = {right}");
        if compound { vec![rhs, lhs] } else { vec![lhs, rhs] }
    }

    pub(super) fn wide_arithmetic(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
        overflow: Overflow,
        compound: bool,
    ) -> Code {
        let left = self.wide_value(lhs)?;
        let right = self.wide_value(rhs)?;
        let x = self.unique_local(format!("baLhs{}", lhs.hir_id.local_id.as_u32()));
        let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
        let mut lines = Self::wide_operands(&x, left, &y, right, compound);
        let checked = overflow == Overflow::Trap;
        if op == "*" && self.check.expr_ty(lhs).is_signed() {
            let n = lhs.hir_id.local_id.as_u32();
            let v = |name: &str| self.unique_local(format!("baSMul{name}{n}"));
            let xneg = v("XNeg");
            let yneg = v("YNeg");
            let negative = v("Negative");
            let axl = v("AXL");
            let axh0 = v("AXH0");
            let axh = v("AXH");
            let ayl = v("AYL");
            let ayh0 = v("AYH0");
            let ayh = v("AYH");
            let ax = v("AX");
            let ay = v("AY");
            let a = v("A");
            let b = v("B");
            let c = v("C");
            let d = v("D");
            let mid = v("Mid");
            let upper = v("Upper");
            let carry = v("Carry");
            let low = v("Low");
            let cross_low_a = v("CrossLowA");
            let cross_low_b = v("CrossLowB");
            let high_partial = v("HighPartial");
            let high = v("High");
            let mut cross_names = Vec::new();
            lines.extend([
                format!("let {xneg} = ({x}.1 >> 63) == 1"),
                format!("let {yneg} = ({y}.1 >> 63) == 1"),
                format!("let {negative} = {xneg} != {yneg}"),
                format!("let {axl}: u64 = if {xneg} {{ 0u64.wrapping_sub({x}.0) }} else {{ {x}.0 }}"),
                format!("let {axh0}: u64 = if {xneg} {{ 0u64.wrapping_sub({x}.1) }} else {{ {x}.1 }}"),
                format!("let {axh}: u64 = if {xneg} && {x}.0 != 0 {{ {axh0}.wrapping_sub(1) }} else {{ {axh0} }}"),
                format!("let {ayl}: u64 = if {yneg} {{ 0u64.wrapping_sub({y}.0) }} else {{ {y}.0 }}"),
                format!("let {ayh0}: u64 = if {yneg} {{ 0u64.wrapping_sub({y}.1) }} else {{ {y}.1 }}"),
                format!("let {ayh}: u64 = if {yneg} && {y}.0 != 0 {{ {ayh0}.wrapping_sub(1) }} else {{ {ayh0} }}"),
                format!("let {ax}: (u64, u64) = ({axl}, {axh})"),
                format!("let {ay}: (u64, u64) = ({ayl}, {ayh})"),
                format!("let {a}: u64 = {ax}.0 & 4294967295u64"),
                format!("let {b}: u64 = {ax}.0 >> 32"),
                format!("let {c}: u64 = {ay}.0 & 4294967295u64"),
                format!("let {d}: u64 = {ay}.0 >> 32"),
                format!("let {mid}: u64 = {b} * {c} + (({a} * {c}) >> 32)"),
                format!("let {upper}: u64 = {a} * {d} + ({mid} & 4294967295u64)"),
                format!("let {carry}: u64 = {b} * {d} + ({mid} >> 32) + ({upper} >> 32)"),
                format!("let {low}: u64 = {ax}.0.wrapping_mul({ay}.0)"),
                format!("let {cross_low_a}: u64 = {ax}.1.wrapping_mul({ay}.0)"),
                format!("let {cross_low_b}: u64 = {ax}.0.wrapping_mul({ay}.1)"),
                format!("let {high_partial}: u64 = {carry}.wrapping_add({cross_low_a})"),
                format!("let {high}: u64 = {high_partial}.wrapping_add({cross_low_b})"),
            ]);
            for (prefix, left, right) in [
                ("a", format!("{ax}.1"), format!("{ay}.0")),
                ("b", format!("{ax}.0"), format!("{ay}.1")),
            ] {
                let ca = v(&format!("C{prefix}A"));
                let cb = v(&format!("C{prefix}B"));
                let cc = v(&format!("C{prefix}C"));
                let cd = v(&format!("C{prefix}D"));
                let cmid = v(&format!("C{prefix}Mid"));
                let cupper = v(&format!("C{prefix}Upper"));
                let chigh = v(&format!("C{prefix}High"));
                lines.extend([
                    format!("let {ca}: u64 = {left} & 4294967295u64"),
                    format!("let {cb}: u64 = {left} >> 32"),
                    format!("let {cc}: u64 = {right} & 4294967295u64"),
                    format!("let {cd}: u64 = {right} >> 32"),
                    format!("let {cmid}: u64 = {cb} * {cc} + (({ca} * {cc}) >> 32)"),
                    format!("let {cupper}: u64 = {ca} * {cd} + ({cmid} & 4294967295u64)"),
                    format!("let {chigh}: u64 = {cb} * {cd} + ({cmid} >> 32) + ({cupper} >> 32)"),
                ]);
                cross_names.push(chigh);
            }
            let beyond = v("Beyond");
            let exact_min = v("ExactMin");
            let overflowed = v("Overflowed");
            let out_low = v("OutLow");
            let out_high0 = v("OutHigh0");
            let out_high = v("OutHigh");
            lines.extend([
                format!(
                    "let {beyond} = ({ax}.1 != 0 && {ay}.1 != 0) || {} != 0 || {} != 0 || {high_partial} < {carry} || {high} < {high_partial}",
                    cross_names[0], cross_names[1]
                ),
                format!("let {exact_min} = {low} == 0 && {high} == 9223372036854775808u64"),
                format!(
                    "let {overflowed} = {beyond} || (({high} >> 63) != 0 && (!{negative} || !{exact_min}))"
                ),
            ]);
            if overflow == Overflow::Trap {
                lines.push(format!("assert !{overflowed}"));
                lines.extend([
                    format!("let {out_low}: u64 = if {negative} {{ 0u64.wrapping_sub({low}) }} else {{ {low} }}"),
                    format!("let {out_high0}: u64 = if {negative} {{ 0u64.wrapping_sub({high}) }} else {{ {high} }}"),
                    format!("let {out_high}: u64 = if {negative} && {low} != 0 {{ {out_high0}.wrapping_sub(1) }} else {{ {out_high0} }}"),
                    format!("({out_low}, {out_high})"),
                ]);
            } else if overflow == Overflow::Wrap {
                lines.extend([
                    format!("let {out_low}: u64 = if {negative} {{ 0u64.wrapping_sub({low}) }} else {{ {low} }}"),
                    format!("let {out_high0}: u64 = if {negative} {{ 0u64.wrapping_sub({high}) }} else {{ {high} }}"),
                    format!("let {out_high}: u64 = if {negative} && {low} != 0 {{ {out_high0}.wrapping_sub(1) }} else {{ {out_high0} }}"),
                    format!("({out_low}, {out_high})"),
                ]);
            } else {
                lines.extend([
                    format!("let {out_low}: u64 = if {negative} {{ 0u64.wrapping_sub({low}) }} else {{ {low} }}"),
                    format!("let {out_high0}: u64 = if {negative} {{ 0u64.wrapping_sub({high}) }} else {{ {high} }}"),
                    format!("let {out_high}: u64 = if {negative} && {low} != 0 {{ {out_high0}.wrapping_sub(1) }} else {{ {out_high0} }}"),
                    format!("(({out_low}, {out_high}), {overflowed})"),
                ]);
            }
            return Ok(block(&lines));
        }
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
            lines.extend([
                format!("let cross_low_a = {x}.1.wrapping_mul({y}.0)"),
                format!("let cross_low_b = {x}.0.wrapping_mul({y}.1)"),
                "let high_partial = carry.wrapping_add(cross_low_a)".into(),
                "let high = high_partial.wrapping_add(cross_low_b)".into(),
            ]);
            if overflow == Overflow::Wrap {
                lines.push("(low, high)".into());
            } else {
                // Cross products can overflow even when one high input word is
                // zero. Compare each 64-bit cross product's high half and every
                // carry into bit 128. Reuse the same 32-bit decomposition that
                // produced the low product.
                for (prefix, left, right) in [
                    ("a", format!("{x}.1"), format!("{y}.0")),
                    ("b", format!("{x}.0"), format!("{y}.1")),
                ] {
                    lines.extend([
                        format!("let ca{prefix} = {left} & 4294967295u64"),
                        format!("let cb{prefix} = {left} >> 32"),
                        format!("let cc{prefix} = {right} & 4294967295u64"),
                        format!("let cd{prefix} = {right} >> 32"),
                        format!(
                            "let cmid{prefix} = cb{prefix} * cc{prefix} + ((ca{prefix} * cc{prefix}) >> 32)"
                        ),
                        format!(
                            "let cupper{prefix} = ca{prefix} * cd{prefix} + (cmid{prefix} & 4294967295u64)"
                        ),
                        format!(
                            "let chigh{prefix} = cb{prefix} * cd{prefix} + (cmid{prefix} >> 32) + (cupper{prefix} >> 32)"
                        ),
                    ]);
                }
                lines.push(format!(
                    "let overflow = ({x}.1 != 0 && {y}.1 != 0) || chigha != 0 || chighb != 0 || high_partial < carry || high < high_partial"
                ));
                if checked {
                    lines.push("assert !overflow".into());
                    lines.push("(low, high)".into());
                } else {
                    lines.push("((low, high), overflow)".into());
                }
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
            if checked && !self.check.expr_ty(lhs).is_signed() {
                lines.push(format!("(low, {x}.1 {op} {y}.1 {op} carry)"));
            } else {
                lines.push(format!("let high = {x}.1.{method}({y}.1).{method}(carry)"));
                let signed_flag = || {
                    // Addition overflows for equal signs, subtraction for
                    // opposite signs, when the result changes sign.
                    let relation = if op == "+" { "==" } else { "!=" };
                    format!(
                        "(({x}.1 >> 63) {relation} ({y}.1 >> 63)) && ((high >> 63) != ({x}.1 >> 63))"
                    )
                };
                if overflow == Overflow::Flag {
                    let flag = if self.check.expr_ty(lhs).is_signed() {
                        signed_flag()
                    } else {
                        format!(
                            "high {comparison} {x}.1 || (high == {x}.1 && low {comparison} {x}.0)"
                        )
                    };
                    lines.push(format!("((low, high), {flag})"));
                } else {
                    if checked {
                        lines.push(format!("assert !({})", signed_flag()));
                    }
                    lines.push("(low, high)".into());
                }
            }
        }
        Ok(block(&lines))
    }

    fn simple_wide_place(&self, place: &'tcx Expr<'tcx>) -> bool {
        match place.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, place.hir_id), Res::Local(_)),
            E::Field(base, _) => self.simple_wide_place(base),
            _ => false,
        }
    }

    pub(super) fn wide_compound_value(
        &mut self,
        x: &'tcx Expr<'tcx>,
        y: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        let place = self.check.expr_ty(x);
        let shift = matches!(op, "<<=" | ">>=");
        let value = if shift {
            let current = self.wide_value(x)?;
            let count = self.shift_count(place, y)?;
            self.wide_shift_ordered(x, current, count, &op[..2], true)?
        } else if matches!(op, "&=" | "|=" | "^=") {
            self.wide_bitwise_assign(x, y, &op[..1])?
        } else if matches!(op, "+=" | "-=" | "*=") {
            let overflow = if self.tcx.sess.overflow_checks() {
                Overflow::Trap
            } else {
                Overflow::Wrap
            };
            self.wide_arithmetic(x, y, &op[..1], overflow, true)?
        } else if matches!(op, "/=" | "%=") {
            if place.is_signed() {
                self.wide_signed_divrem(x, y, &op[..1], true)?
            } else {
                self.wide_unsigned_divrem(x, y, &op[..1], true)?
            }
        } else {
            return Err("compound 128-bit assignment".into());
        };
        Ok(value)
    }

    // Materialize each index after the RHS and before the next bounds check.
    // Boolean operations also support an exclusive input with a fixed binding.
    pub(super) fn stable_compound_place(
        &mut self,
        place: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
        allow_mut_input: bool,
    ) -> Code {
        match place.kind {
            E::DropTemps(inner) | E::Use(inner, _) => {
                self.stable_compound_place(inner, lines, allow_mut_input)
            }
            E::Path(ref path) if let Res::Local(id) = self.check.qpath_res(path, place.hir_id) => {
                let ty = self.check.expr_ty(place);
                if ty.is_ref()
                    && !(allow_mut_input
                        && self.origins.contains_key(&id)
                        && self.fixed_local(place)
                        && matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if !inner.is_ref()))
                {
                    return Err("128-bit compound place".into());
                }
                self.path(place, path)
            }
            E::Field(base, field)
                if !self.check.expr_ty(place).is_ref()
                    && !self.box_write_place(place)
                    && !self.check.expr_adjustments(base).iter().any(|adjustment| {
                        matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                    }) =>
            {
                let base_ty = self.check.expr_ty_adjusted(base);
                let base = self.stable_compound_place(base, lines, allow_mut_input)?;
                let name = match base_ty.peel_refs().kind() {
                    ty::Adt(..) => ident(field),
                    ty::Tuple(fields) if fields.len() == 1 => ident(field),
                    _ => field.to_string(),
                };
                Ok(format!("{base}.{name}"))
            }
            E::Index(base, index, _) if self.builtin_index(base, index)
                && !self.check.expr_ty(base).peel_refs().is_box() => {
                let base = self.stable_compound_place(base, lines, allow_mut_input)?;
                let at = self.unique_local(format!("baWideAt{}", index.hir_id.local_id.as_u32()));
                let bound = self.slice_bound(index)?;
                lines.push(format!("let {at}: u64 = {bound}"));
                // Rust bounds-checks each indexed place before evaluating the
                // next index expression. The final write checks again; this
                // first assert preserves trap order without adding a user
                // effect. Owned vectors, slices and arrays all expose len().
                lines.push(format!("assert {at} < {base}.len()"));
                Ok(format!("{base}[{at}]"))
            }
            _ => Err("128-bit compound place".into()),
        }
    }

    pub(super) fn wide_assign_indexed(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        let suffix = place.hir_id.local_id.as_u32();
        let first = self.unique_local(format!("baWideAssigned{suffix}"));
        let mut lines = vec![format!(
            "let {first}: (u64, u64) = {}",
            self.wide_value(value)?
        )];
        let stable = self.stable_compound_place(place, &mut lines, false)?;
        lines.push(format!("{stable} = {first}"));
        Ok(block(&lines))
    }

    pub(super) fn wide_compound_indexed(
        &mut self,
        place: &'tcx Expr<'tcx>,
        operand: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        let shift = matches!(op, "<<=" | ">>=");
        let operand_ty = self.check.expr_ty(operand);
        if shift && operand_ty.is_ref() {
            return Err("128-bit compound shift operand".into());
        }
        let suffix = place.hir_id.local_id.as_u32();
        let rhs = self.unique_local(format!("baWideOperand{suffix}"));
        let rhs_ty = if shift {
            self.ty(operand_ty)?
        } else {
            "(u64, u64)".into()
        };
        let rhs_value = if shift {
            self.direct_value(operand)?
        } else {
            self.wide_value(operand)?
        };
        let mut lines = vec![format!("let {rhs}: {rhs_ty} = {rhs_value}")];
        let stable = self.stable_compound_place(place, &mut lines, false)?;
        // Reuse the ordinary operator lowering with both operands already evaluated.
        let saved = std::mem::replace(
            &mut self.expr_substitutions,
            HashMap::from([(place.hir_id, stable.clone()), (operand.hir_id, rhs)]),
        );
        let value = self.wide_compound_value(place, operand, op);
        self.expr_substitutions = saved;
        lines.push(format!("{stable} = {}", value?));
        Ok(block(&lines))
    }

    pub(super) fn wide_place(&mut self, place: &'tcx Expr<'tcx>) -> Code {
        match place.kind {
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, place.hir_id), Res::Local(_)) =>
            {
                self.path(place, path)
            }
            E::Field(base, field) if self.simple_wide_place(place) => {
                Ok(format!("{}.{field}", self.expr(base)?))
            }
            _ => Err("128-bit compound place".into()),
        }
    }

    pub(super) fn wide_bitwise_assign(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        let left = self.wide_value(lhs)?;
        let right = self.wide_value(rhs)?;
        let x = self.unique_local(format!("baLhs{}", lhs.hir_id.local_id.as_u32()));
        let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
        // Compound assignment evaluates its RHS before reading the place.
        Ok(block(&[
            format!("let {y}: (u64, u64) = {right}"),
            format!("let {x}: (u64, u64) = {left}"),
            format!("({x}.0 {op} {y}.0, {x}.1 {op} {y}.1)"),
        ]))
    }

    // Primitive integer `Ord::min/max` implementations are compiler-known
    // wrappers around the integer intrinsic. Prove that the resolved method
    // is exactly one direct intrinsic call consuming both method arguments
    // once and returning its result; any extra control flow or effect remains
    // untranslated rather than assuming the primitive implementation.
    fn wide_ord_intrinsic(&self, target: DefId, ty: Ty<'tcx>, name: &str) -> bool {
        use rustc_middle::mir::{self, TerminatorKind};

        let tcx = self.tcx;
        let body = tcx.optimized_mir(target);
        if body.arg_count != 2 || body.return_ty() != ty {
            return false;
        }
        let wanted = if name == "min" {
            sym::integer_min
        } else {
            sym::integer_max
        };
        let mut at = mir::START_BLOCK;
        let mut called = false;
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(at) || !body[at].statements.is_empty() {
                return false;
            }
            match &body[at].terminator().kind {
                TerminatorKind::Goto { target } => at = *target,
                TerminatorKind::Return => return called,
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } if !called && args.len() == 2 => {
                    let ty::FnDef(callee, nested) = *func.ty(&body.local_decls, tcx).kind() else {
                        return false;
                    };
                    let nested = nested.skip_binder();
                    let intrinsic = tcx.intrinsic(callee).is_some_and(|intrinsic| {
                        intrinsic.name == wanted && nested.type_at(0) == ty
                    });
                    if !intrinsic {
                        return false;
                    }
                    if destination.local != mir::RETURN_PLACE || !destination.projection.is_empty() {
                        return false;
                    }
                    for (index, arg) in args.iter().enumerate() {
                        let matches_input = match &arg.node {
                            mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                                place.local.as_usize() == index + 1 && place.projection.is_empty()
                            }
                            _ => false,
                        };
                        if !matches_input {
                            return false;
                        }
                    }
                    called = true;
                    at = *next;
                }
                _ => return false,
            }
        }
    }

    pub(super) fn wide_ord_method(&self, id: DefId, name: &str) -> bool {
        matches!(name, "min" | "max") && {
            let tr = self.tcx.trait_of_assoc(id).or_else(|| {
                self.tcx.trait_impl_of_assoc(id).map(|imp| {
                    self.tcx
                        .impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .def_id
                })
            });
            tr.is_some_and(|tr| self.tcx.is_diagnostic_item(sym::Ord, tr))
        }
    }

    pub(super) fn wide_method(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
        id: DefId,
        site: hir::HirId,
    ) -> Code {
        let ty = self.check.expr_ty(receiver);
        if !wide_int(ty) {
            return Err("borrowed 128-bit receiver".into());
        }
        if matches!(name, "to_be_bytes" | "to_le_bytes" | "to_ne_bytes") && args.is_empty() {
            let value = self.wide_value(receiver)?;
            let x = self.unique_local(format!("baWideBytes{}", receiver.hir_id.local_id.as_u32()));
            let big = self.big_endian_bytes(name);
            let mut bytes = Vec::new();
            for index in 0..16 {
                let high = if big { index < 8 } else { index >= 8 };
                let byte = if big {
                    if high { index } else { index - 8 }
                } else if high {
                    15 - index
                } else {
                    7 - index
                };
                let shift = (7 - byte) * 8;
                let word = if high { format!("{x}.1") } else { format!("{x}.0") };
                bytes.push(format!("(({word} >> {shift}u64) & 255u64).to_u8()"));
            }
            return Ok(block(&[
                format!("let {x}: (u64, u64) = {value}"),
                format!("[{}]", bytes.join(", ")),
            ]));
        }
        if name == "pow"
            && let [exponent] = args
            && self.check.expr_ty(exponent) == self.tcx.types.u32
            && self.integer_impl(id) == Some(ty)
        {
            let value = self.wide_value(receiver)?;
            let x = self.unique_local(format!("baWidePow{}", receiver.hir_id.local_id.as_u32()));
            let exponent = self.expr(exponent)?;
            self.helper("baWidePow128");
            return Ok(block(&[
                format!("let {x}: (u64, u64) = {value}"),
                format!(
                    "baWidePow128({x}, {exponent}, {}, {})",
                    ty.is_signed(),
                    self.tcx.sess.overflow_checks()
                ),
            ]));
        }
        if matches!(name, "min" | "max")
            && let [rhs] = args
            && self.check.expr_ty(rhs) == ty
        {
                let (target, _) = self.resolved(id, self.check.node_args(site));
            if !self.wide_ord_method(id, name) || !self.wide_ord_intrinsic(target, ty, name) {
                return Err("overloaded wide integer ordering".into());
            }
            let left = self.wide_value(receiver)?;
            let right = self.wide_value(rhs)?;
            let x = self.unique_local(format!("baLhs{}", receiver.hir_id.local_id.as_u32()));
            let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
            let high = |name: &str| {
                if ty.is_signed() {
                    format!("{name}.1.to_i64()")
                } else {
                    format!("{name}.1")
                }
            };
            let op = if name == "min" { "<=" } else { ">=" };
            let ordered = format!(
                "if {x}.1 == {y}.1 {{ {x}.0 {op} {y}.0 }} else {{ {} {op} {} }}",
                high(&x),
                high(&y)
            );
            return Ok(block(&[
                format!("let {x}: (u64, u64) = {left}"),
                format!("let {y}: (u64, u64) = {right}"),
                format!("if {ordered} {{ ({x}.0, {x}.1) }} else {{ ({y}.0, {y}.1) }}"),
            ]));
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
                "overflowing_mul" => Some(("*", Overflow::Flag)),
                _ => None,
            };
            if let Some((op, overflow)) = operation {
                return self.wide_arithmetic(receiver, rhs, op, overflow, false);
            }
            let checked = match name {
                "checked_add" => Some("+"),
                "checked_sub" => Some("-"),
                "checked_mul" => Some("*"),
                _ => None,
            };
            if let Some(op) = checked {
                let pair =
                    self.unique_local(format!("baChecked{}", receiver.hir_id.local_id.as_u32()));
                let arithmetic = self.wide_arithmetic(receiver, rhs, op, Overflow::Flag, false)?;
                let option = format!("Option<{}>", self.ty(ty)?);
                return Ok(block(&[
                    format!("let {pair} = {arithmetic}"),
                    format!("if {pair}.1 {{ {option}.None }} else {{ {option}.Some({pair}.0) }}"),
                ]));
            }
            if name == "abs_diff" {
                let x = self.unique_local(format!("baLhs{}", receiver.hir_id.local_id.as_u32()));
                let y = self.unique_local(format!("baRhs{}", rhs.hir_id.local_id.as_u32()));
                let left = self.wide_value(receiver)?;
                let right = self.wide_value(rhs)?;
                let high = |name: &str| {
                    if ty.is_signed() {
                        format!("{name}.1.to_i64()")
                    } else {
                        format!("{name}.1")
                    }
                };
                let ordered = format!(
                    "if {} == {} {{ {x}.0 >= {y}.0 }} else {{ {} >= {} }}",
                    high(&x),
                    high(&y),
                    high(&x),
                    high(&y)
                );
                return Ok(block(&[
                    format!("let {x}: (u64, u64) = {left}"),
                    format!("let {y}: (u64, u64) = {right}"),
                    format!("let xy_low = {x}.0.wrapping_sub({y}.0)"),
                    format!("let xy_borrow = if xy_low > {x}.0 {{ 1u64 }} else {{ 0u64 }}"),
                    format!("let xy_high = {x}.1.wrapping_sub({y}.1).wrapping_sub(xy_borrow)"),
                    format!("let yx_low = {y}.0.wrapping_sub({x}.0)"),
                    format!("let yx_borrow = if yx_low > {y}.0 {{ 1u64 }} else {{ 0u64 }}"),
                    format!("let yx_high = {y}.1.wrapping_sub({x}.1).wrapping_sub(yx_borrow)"),
                    format!("if {ordered} {{ (xy_low, xy_high) }} else {{ (yx_low, yx_high) }}"),
                ]));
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
            ("is_negative", []) if ty.is_signed() => {
                lines.push(format!("{x}.1 >> 63 == 1"));
            }
            ("abs" | "unsigned_abs", []) if ty.is_signed() && self.integer_impl(id) == Some(ty) => {
                // The magnitude of i128::MIN fits in u128.
                if name == "abs" {
                    lines.push(format!(
                        "assert !({x}.0 == 0 && {x}.1 == 9223372036854775808u64)"
                    ));
                }
                lines.push(format!("let low = 0u64.wrapping_sub({x}.0)"));
                lines.push(format!("let high = 0u64.wrapping_sub({x}.1)"));
                lines.push(format!(
                    "if {x}.1 >> 63 == 1 {{ (low, if low == 0 {{ high }} else {{ high.wrapping_sub(1) }}) }} else {{ ({x}.0, {x}.1) }}"
                ));
            }
            ("count_ones", []) if self.integer_impl(id) == Some(ty) => {
                let count = self.unique_local(format!("baCount{suffix}"));
                lines.push(format!("let {count}: u32 = 0"));
                for limb in 0..2 {
                    let bits = self.unique_local(format!("baBits{suffix}_{limb}"));
                    lines.push(format!("let {bits}: u64 = {x}.{limb}"));
                    lines.push(super::integer::count_set_bits(&bits, &count));
                }
                lines.push(count);
            }
            ("trailing_zeros", []) => {
                let bits = self.unique_local(format!("baBits{suffix}"));
                let high = self.unique_local(format!("baHighBits{suffix}"));
                let count = self.unique_local(format!("baCount{suffix}"));
                lines.push(format!("let {bits}: u64 = {x}.0"));
                lines.push(format!(
                    "let {high}: u64 = if {x}.0 == 0 {{ {x}.1 }} else {{ 1u64 }}"
                ));
                lines.push(format!("let {count}: u32 = 0u32"));
                lines.push(format!(
                    "while {count} < 64 && ({bits} & 1) == 0 {{ {bits} = {bits} >> 1\n{count} += 1 }}"
                ));
                lines.push(format!(
                    "while {count} < 128 && ({high} & 1) == 0 {{ {high} = {high} >> 1\n{count} += 1 }}"
                ));
                lines.push(count);
            }
            ("is_power_of_two", []) if !ty.is_signed() => {
                // Exactly one limb must be nonzero and have exactly one bit.
                let bits = self.unique_local(format!("baBits{suffix}"));
                lines.push(format!("let {bits}: u64 = {x}.0 | {x}.1"));
                lines.push(format!(
                    "({x}.0 == 0 || {x}.1 == 0) && {bits} != 0 && ({bits} & {bits}.wrapping_sub(1)) == 0"
                ));
            }
            ("leading_zeros" | "ilog2" | "bit_width", []) => {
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
                } else if name == "bit_width" {
                    lines.push(count);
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
    pub(super) fn wide_shift(
        &self,
        lhs: &Expr<'tcx>,
        value: String,
        count: String,
        op: &str,
    ) -> Code {
        self.wide_shift_ordered(lhs, value, count, op, false)
    }

    pub(super) fn wide_shift_ordered(
        &self,
        lhs: &Expr<'tcx>,
        value: String,
        count: String,
        op: &str,
        count_first: bool,
    ) -> Code {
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
        let value_line = format!("let {x}: (u64, u64) = {value}");
        let count_line = format!("let {n}: u64 = {count}");
        let mut lines = if count_first {
            // Compound assignment evaluates its RHS before reading the place.
            vec![count_line, value_line]
        } else {
            vec![value_line, count_line]
        };
        lines.extend([
            format!("let {lo}: u64 = if {n} >= 64 {{ {new_lo} }} else {{ {x}.0 }}"),
            format!("let {hi}: u64 = if {n} >= 64 {{ {new_hi} }} else {{ {x}.1 }}"),
            format!("{n} = {n} % 64"),
        ]);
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

    fn float_wide_cast(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        let (fraction_bits, exponent_mask, bias, target) = match *source.kind() {
            ty::Float(ty::FloatTy::F32) => (23i32, 0xffu32, 127i32, "f32"),
            ty::Float(ty::FloatTy::F64) => (52i32, 0x7ffu32, 1023i32, "f64"),
            _ => return Err("non-float 128-bit conversion".into()),
        };
        let suffix = arg.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baFloatIn{suffix}"));
        let bits = self.unique_local(format!("baFloatBits{suffix}"));
        let exponent = self.unique_local(format!("baFloatExp{suffix}"));
        let mantissa = self.unique_local(format!("baFloatMant{suffix}"));
        let shift = self.unique_local(format!("baFloatShift{suffix}"));
        let count = self.unique_local(format!("baFloatShiftCount{suffix}"));
        let magnitude = self.unique_local(format!("baFloatMagnitude{suffix}"));
        let low = self.unique_local(format!("baFloatLow{suffix}"));
        let high = self.unique_local(format!("baFloatHigh{suffix}"));
        let zero = "(0u64, 0u64)";
        let negative = if target == "f32" {
            format!("{bits} >> 31 == 1")
        } else {
            format!("{bits} >> 63 == 1")
        };
        let bits_ty = if target == "f32" { "u32" } else { "u64" };
        let one = if target == "f32" { "1.0f32" } else { "1.0f64" };
        let minus_one = if target == "f32" {
            "-1.0f32"
        } else {
            "-1.0f64"
        };
        let positive_limit = if target == "f32" {
            if dest.is_signed() {
                "f32.from_bits(2130706432u32)"
            } else {
                "f32.from_bits(2139095040u32)"
            }
        } else if dest.is_signed() {
            "f64.from_bits(5179139571476070400u64)"
        } else {
            "f64.from_bits(5183643171103440896u64)"
        };
        let negative_limit = if target == "f32" {
            "f32.from_bits(4278190080u32)"
        } else {
            "f64.from_bits(14402511608330846208u64)"
        };
        let max_pair = if dest.is_signed() {
            "(18446744073709551615u64, 9223372036854775807u64)"
        } else {
            "(18446744073709551615u64, 18446744073709551615u64)"
        };
        let min_pair = "(0u64, 9223372036854775808u64)";
        let lower = if dest.is_signed() {
            format!(
                "if {x} >= {positive_limit} {{ {max_pair} }} else if {x} < {negative_limit} {{ {min_pair} }} else "
            )
        } else {
            format!("if {x} >= {positive_limit} {{ {max_pair} }} else ")
        };
        let zero_range = if dest.is_signed() {
            format!("if {x} > {minus_one} && {x} < {one} {{ {zero} }} else ")
        } else {
            format!("if {x} < {one} {{ {zero} }} else ")
        };
        let conversion = if dest.is_signed() {
            format!(
                "let {low}: u64 = 0u64.wrapping_sub({magnitude}.0)\nlet {high}: u64 = 0u64.wrapping_sub({magnitude}.1)\nif {negative} {{ ({low}, if {low} == 0 {{ {high} }} else {{ {high}.wrapping_sub(1) }}) }} else {{ ({magnitude}.0, {magnitude}.1) }}"
            )
        } else {
            format!("({magnitude}.0, {magnitude}.1)")
        };
        let hidden = 1u64 << fraction_bits;
        let fraction_mask = hidden - 1;
        let body = block(&[
            format!(
                "let {exponent}: i32 = (({bits} >> {fraction_bits}) & {exponent_mask}{bits_ty}).to_i32()"
            ),
            format!(
                "let {mantissa}: u64 = {} | {hidden}u64",
                if bits_ty == "u64" {
                    format!("({bits} & {fraction_mask}{bits_ty})")
                } else {
                    format!("(({bits} & {fraction_mask}{bits_ty}).to_u64())")
                }
            ),
            format!("let {shift}: i32 = {exponent} - {bias} - {fraction_bits}"),
            format!(
                "let {magnitude}: (u64, u64) = if {shift} < 0 {{ ({mantissa} >> (0 - {shift}).to_u32(), 0u64) }} else {{ let {count}: u64 = {shift}.to_u64()\nif {count} >= 64 {{ (0u64, {mantissa} << ({count} - 64)) }} else if {count} == 0 {{ ({mantissa}, 0u64) }} else {{ ({mantissa} << {count}, {mantissa} >> (64u64 - {count})) }} }}"
            ),
            conversion,
        ]);
        Ok(block(&[
            format!("let {x}: {target} = {}", self.expr(arg)?),
            format!("let {bits}: {bits_ty} = {x}.to_bits()"),
            format!("if {x} != {x} {{ {zero} }} else {lower}{zero_range}{body}"),
        ]))
    }

    fn wide_float_cast(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        let (precision, target) = match *dest.kind() {
            ty::Float(ty::FloatTy::F32) => (24u64, "f32"),
            ty::Float(ty::FloatTy::F64) => (53u64, "f64"),
            _ => return Err("non-float 128-bit conversion".into()),
        };
        let suffix = arg.hir_id.local_id.as_u32();
        let raw = self.unique_local(format!("baCastRaw{suffix}"));
        let mag = self.unique_local(format!("baCastMag{suffix}"));
        let bits = self.unique_local(format!("baCastBits{suffix}"));
        let count = self.unique_local(format!("baCastCount{suffix}"));
        let shift = self.unique_local(format!("baCastShift{suffix}"));
        let trunc = self.unique_local(format!("baCastTrunc{suffix}"));
        let round = self.unique_local(format!("baCastRound{suffix}"));
        let sticky = self.unique_local(format!("baCastSticky{suffix}"));
        let mant = self.unique_local(format!("baCastMant{suffix}"));
        let scale = self.unique_local(format!("baCastScale{suffix}"));
        let remaining = self.unique_local(format!("baCastRemaining{suffix}"));
        let positive = self.unique_local(format!("baCastPositive{suffix}"));
        let negative = if source.is_signed() {
            format!("{raw}.1 >> 63 == 1")
        } else {
            "false".into()
        };
        let magnitude = if source.is_signed() {
            format!(
                "if {negative} {{ (0u64.wrapping_sub({raw}.0), if 0u64.wrapping_sub({raw}.0) == 0 {{ 0u64.wrapping_sub({raw}.1) }} else {{ 0u64.wrapping_sub({raw}.1).wrapping_sub(1) }}) }} else {{ ({raw}.0, {raw}.1) }}"
            )
        } else {
            format!("({raw}.0, {raw}.1)")
        };
        let half = format!(
            "if {shift} <= 64 {{ ({mag}.0 >> ({shift} - 1)) & 1 }} else {{ ({mag}.1 >> ({shift} - 65)) & 1 }}"
        );
        let below = format!(
            "if {shift} <= 64 {{ ({mag}.0 << (65u64 - {shift})) != 0 }} else if {shift} == 65 {{ {mag}.0 != 0 }} else {{ {mag}.0 != 0 || ({mag}.1 << (129u64 - {shift})) != 0 }}"
        );
        let high = format!(
            "if {shift} >= 64 {{ {mag}.1 >> ({shift} - 64) }} else {{ ({mag}.0 >> {shift}) | ({mag}.1 << (64u64 - {shift})) }}"
        );
        let power = 1u64 << precision;
        let one = if target == "f32" { "1.0f32" } else { "1.0f64" };
        let two = if target == "f32" { "2.0f32" } else { "2.0f64" };
        let zero = if target == "f32" { "0.0f32" } else { "0.0f64" };
        let large = block(&[
            format!("let {bits}: u64 = {mag}.1"),
            format!("let {count}: u32 = 64u32"),
            format!("while {bits} != 0 {{ {bits} = {bits} >> 1\n{count} += 1 }}"),
            format!("let {shift}: u64 = {count}.to_u64() - {precision}u64"),
            format!("let {trunc}: u64 = {high}"),
            format!("let {round}: u64 = {half}"),
            format!("let {sticky}: bool = {below}"),
            format!(
                "let {mant}: u64 = {trunc} + if {round} == 1 && ({sticky} || {trunc} & 1 == 1) {{ 1u64 }} else {{ 0u64 }}"
            ),
            format!("if {mant} == {power}u64 {{ {mant} = {mant} >> 1\n{shift} += 1 }}"),
            format!("let {scale}: {target} = {one}"),
            format!("let {remaining}: u64 = {shift}"),
            format!(
                "while {remaining} != 0 {{ {scale} = {scale} * {two}\n{remaining} = {remaining} - 1 }}"
            ),
            format!("{mant}.to_{target}() * {scale}"),
        ]);
        Ok(block(&[
            format!("let {raw}: (u64, u64) = {}", self.wide_value(arg)?),
            format!("let {mag}: (u64, u64) = {magnitude}"),
            format!(
                "let {positive}: {target} = if {mag}.1 == 0 {{ {mag}.0.to_{target}() }} else {large}"
            ),
            format!("if {negative} {{ {zero} - {positive} }} else {{ {positive} }}"),
        ]))
    }

    pub(super) fn wide_cast(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        if wide_int(source) && dest.is_floating_point() {
            return self.wide_float_cast(arg, dest);
        }
        if source.is_floating_point() && wide_int(dest) {
            return self.float_wide_cast(arg, dest);
        }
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

    pub(super) fn wide_conversion_parts(
        &mut self,
        value: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
    ) -> Result<(Vec<String>, String, String), String> {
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
        let converted = if wide_int(dest) {
            if wide_int(source) {
                temp.clone()
            } else {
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
                format!("({low}, {high})")
            }
        } else if wide_int(source) {
            let narrow = self.ty(dest)?;
            let low = format!("{temp}.0");
            if narrow == "u64" {
                low
            } else {
                format!("{low}.to_{narrow}()")
            }
        } else {
            let narrow = self.ty(dest)?;
            if narrow == ty {
                temp.clone()
            } else {
                format!("{temp}.to_{narrow}()")
            }
        };
        Ok((vec![format!("let {temp}: {ty} = {input}")], check, converted))
    }

    pub(super) fn wide_fits(&mut self, value: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let (mut lines, check, _) = self.wide_conversion_parts(value, dest)?;
        lines.push(check);
        Ok(block(&lines))
    }
}
