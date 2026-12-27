//! Append to the reserved, uninitialized suffix of a byte vector. Each
//! returning path must initialize exactly the prefix it later publishes.
use super::*;
use byte_cursor::inherent_raw_pointer_method;

fn number(expr: &Expr<'_>) -> Option<u128> {
    let E::Lit(lit) = expr.kind else { return None };
    let LitKind::Int(value, _) = lit.node else {
        return None;
    };
    Some(value.get())
}

fn binding<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<(hir::HirId, &'tcx Expr<'tcx>)> {
    let StmtKind::Let(local) = stmt.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
        return None;
    };
    local.els.is_none().then_some((key, local.init?))
}

impl<'tcx> Lower<'_, 'tcx> {
    fn vec_operation(&self, expr: &Expr<'tcx>, owner: hir::HirId, name: &str) -> bool {
        let E::MethodCall(_, recv, _, _) = expr.kind else {
            return false;
        };
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return false;
        };
        self.expr_local(recv) == Some(owner)
            && self.tcx.item_name(id).as_str() == name
            && self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                self.tcx.impl_opt_trait_ref(imp).is_none()
                    && self
                        .tcx
                        .type_of(imp)
                        .skip_binder()
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
            })
    }

    fn pointer_op(&self, call: &Expr<'tcx>, name: &str) -> bool {
        self.check
            .type_dependent_def_id(call.hir_id)
            .is_some_and(|id| inherent_raw_pointer_method(self.tcx, id, name))
    }

    // Restrict every evaluated value to scalar computations. No pointer
    // escape, vector observation, reallocation or user-defined operator.
    fn append_scalar(&self, value: &Expr<'tcx>, count: hir::HirId) -> bool {
        if !self.check.expr_ty(value).is_integral()
            || !self.check.expr_adjustments(value).is_empty()
            || self.check.type_dependent_def_id(value.hir_id).is_some()
        {
            return false;
        }
        match value.kind {
            E::Path(_) => self.expr_local(value).is_some_and(|local| local != count),
            E::Lit(_) => true,
            E::Cast(inner, _) => self.append_scalar(inner, count),
            E::Binary(_, a, b) => self.append_scalar(a, count) && self.append_scalar(b, count),
            _ => false,
        }
    }

    fn append_write(
        &self,
        stmt: &hir::Stmt<'tcx>,
        pointer: hir::HirId,
        index: u128,
        written: u128,
        count: hir::HirId,
    ) -> Option<&'tcx Expr<'tcx>> {
        let StmtKind::Semi(call) = stmt.kind else {
            return None;
        };
        let E::MethodCall(_, dest, [byte], _) = call.kind else {
            return None;
        };
        if !self.pointer_op(call, "write") || !self.append_scalar(byte, count) {
            return None;
        }
        let base = if let E::MethodCall(_, base, [offset], _) = dest.kind {
            let offset = match offset.kind {
                E::Binary(op, n, delta)
                    if op.node == hir::BinOpKind::Sub && self.expr_local(n)? == count =>
                {
                    written.checked_sub(number(delta)?)?
                }
                _ => number(offset)?,
            };
            if !self.pointer_op(dest, "add") || offset != index {
                return None;
            }
            base
        } else if index == 0 {
            dest
        } else {
            return None;
        };
        (self.expr_local(base)? == pointer).then_some(byte)
    }

    pub(super) fn reserved_byte_append(
        &mut self,
        reserve: &'tcx Expr<'tcx>,
        tail: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, vector, [amount], _) = reserve.kind else {
            return Ok(None);
        };
        let Some(owner) = self.expr_local(vector) else {
            return Ok(None);
        };
        let ty::Ref(_, inner, hir::Mutability::Mut) = *self.check.expr_ty(vector).kind() else {
            return Ok(None);
        };
        let ty::Adt(def, args) = *inner.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, def.did())
            || args.type_at(0) != self.tcx.types.u8
            || !self.program.types.global_allocator(args)
            || !self.vec_operation(reserve, owner, "reserve")
        {
            return Ok(None);
        }
        let Some(capacity) = number(amount) else {
            return Ok(None);
        };
        let bits = self.tcx.data_layout.pointer_size().bits();
        if capacity > (1u128 << bits) - 1 {
            return Ok(None);
        }
        let E::Block(body, None) = tail.kind else {
            return Ok(None);
        };
        let [address, size, suffix @ .., publish] = body.stmts else {
            return Ok(None);
        };
        let Some((pointer, start)) = binding(address) else {
            return Ok(None);
        };
        let E::MethodCall(_, base, [len], _) = start.kind else {
            return Ok(None);
        };
        let Some((count, choice)) = binding(size) else {
            return Ok(None);
        };
        let E::Match(head, arms, MatchSource::Normal) = choice.kind else {
            return Ok(None);
        };
        let StmtKind::Semi(set) = publish.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, _, [new_len], _) = set.kind else {
            return Ok(None);
        };
        let E::Binary(op, old_len, extra) = new_len.kind else {
            return Ok(None);
        };
        if body.expr.is_some()
            || !self.pointer_op(start, "add")
            || !self.vec_operation(base, owner, "as_mut_ptr")
            || !self.vec_operation(len, owner, "len")
            || !self.vec_operation(set, owner, "set_len")
            || op.node != hir::BinOpKind::Add
            || !self.vec_operation(old_len, owner, "len")
            || self.expr_local(extra) != Some(count)
            || !self.append_scalar(head, count)
        {
            return Ok(None);
        }
        let recv = self.expr(vector)?;
        let mut branches = Vec::new();
        for arm in arms {
            if arm.guard.is_some() || !matches!(arm.pat.kind, PatKind::Range(..) | PatKind::Wild) {
                return Err("reserved bytes match guard or binding".into());
            }
            let pattern = self.arm_pattern(arm.pat)?;
            if self.check.expr_ty(arm.body).is_never()
                && let E::Call(fun, [message]) = arm.body.kind
                && matches!(fun.kind, E::Path(_))
                && matches!(message.kind, E::Lit(_))
                && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                && self.tcx.is_lang_item(id, crate::LangItem::Panic)
            {
                branches.push(format!("{pattern} => {{ assert false }}"));
                continue;
            }
            let E::Block(branch, None) = arm.body.kind else {
                return Err("reserved bytes arm".into());
            };
            let written = branch.stmts.len() + suffix.len();
            if branch.expr.and_then(number) != Some(written as u128) || written as u128 > capacity {
                return Err("unproven reserved byte count".into());
            }
            // A later byte may panic. Evaluate every byte before making
            // any of them visible through the vector's length.
            let mut values = Vec::new();
            let mut pushes = Vec::new();
            for (i, stmt) in branch.stmts.iter().chain(suffix).enumerate() {
                let byte = self
                    .append_write(stmt, pointer, i as u128, written as u128, count)
                    .ok_or("noncontiguous reserved byte write")?;
                let name = self.unique_local(format!("baByte{}", stmt.hir_id.local_id.as_u32()));
                values.push(format!("let {name}: u8 = {}", self.expr(byte)?));
                pushes.push(format!("{recv}.push({name})"));
            }
            values.extend(pushes);
            branches.push(format!("{pattern} => {}", block(&values)));
        }
        if !arms.iter().any(|arm| matches!(arm.pat.kind, PatKind::Wild)) {
            // Rust checked exhaustiveness before ranges became Blood guards.
            branches.push("_ => { assert false }".into());
        }
        let max = (1u128 << (bits - 1)) - 1;
        Ok(Some(block(&[
            format!("assert {capacity}u64 <= {max}u64 - {recv}.len()"),
            format!("match {} {{ {} }}", self.expr(head)?, branches.join(", ")),
        ])))
    }
}
