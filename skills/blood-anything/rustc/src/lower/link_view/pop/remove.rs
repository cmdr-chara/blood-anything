//! Indexed removal delegates the two boundary cases, walks an exclusive
//! integer range, and splices out the selected interior allocation.
use super::*;

fn only<'a, 'tcx>(expr: &'a Expr<'tcx>) -> Option<&'a Expr<'tcx>> {
    let E::Block(body, None) = expr.kind else {
        return None;
    };
    let ([], value) = last(body)? else {
        return None;
    };
    Some(value)
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn remove_link_body(
        &mut self,
        view: &LinkView<'tcx>,
        owner_id: hir::HirId,
        index: hir::HirId,
        steps: &'tcx [hir::Stmt<'tcx>],
        tail: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        let at = &function.params[1].0;
        if steps.is_empty()
            && let E::MethodCall(_, arg, [offset], _) | E::Call(_, [arg, offset]) = tail.kind
            && self.expr_local(arg) == Some(owner_id)
            && self.expr_local(offset) == Some(index)
            && builtin_reborrow(self.check.expr_adjustments(arg))
            && !matches!(tail.kind, E::Call(fun, _) if !matches!(fun.kind, E::Path(_)))
        {
            let result = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let callee = self.program.functions.get(&call.target)?;
            return (callee.link_view.as_ref()?.access == view.access
                && callee.params[0].1 == function.params[0].1
                && callee.output == function.output)
                .then(|| block(&[result]));
        }
        let [bounds, first, last] = steps else {
            return None;
        };
        let E::If(test, panic, None) = statement(bounds)?.kind else {
            return None;
        };
        let E::Binary(op, length, offset) = strip(test).kind else {
            return None;
        };
        let count = self.link_header(length, owner_id)?;
        if op.node != hir::BinOpKind::Le
            || self.check.expr_ty(length) != self.tcx.types.u32
            || self.expr_local(offset)? != index
        {
            return None;
        }
        self.literal_bounds_panic(panic)?;
        let E::If(test, first, None) = statement(first)?.kind else {
            return None;
        };
        let E::Binary(or, left, right) = strip(test).kind else {
            return None;
        };
        let E::Binary(eq, offset, zero) = left.kind else {
            return None;
        };
        let E::MethodCall(_, head, [], _) = right.kind else {
            return None;
        };
        let end = self.link_header(head, owner_id)?;
        if or.node != hir::BinOpKind::Or
            || eq.node != hir::BinOpKind::Eq
            || self.expr_local(offset)? != index
            || !literal(zero, 0)
            || !self.real_option_method(self.check.type_dependent_def_id(right.hir_id)?, "is_none")
        {
            return None;
        }
        let E::If(test, last, None) = statement(last)?.kind else {
            return None;
        };
        let E::Binary(eq, final_index, offset) = strip(test).kind else {
            return None;
        };
        let E::Binary(sub, size, one) = final_index.kind else {
            return None;
        };
        if eq.node != hir::BinOpKind::Eq
            || sub.node != hir::BinOpKind::Sub
            || self.expr_local(offset)? != index
            || !literal(one, 1)
            || self.link_header(size, owner_id)? != count
        {
            return None;
        }
        let E::If(test, yes, Some(no)) = tail.kind else {
            return None;
        };
        let E::Let(binding_test) = strip(test).kind else {
            return None;
        };
        let cursor = binding(self.some_payload(binding_test.pat)?)?;
        if self.link_header(binding_test.init, owner_id)? != end
            || !view.roots.contains(&end)
            || !loan_option_none(self.tcx, &self.check, strip(no))
        {
            return None;
        }
        let opposite = view.roots.iter().find(|r| **r != end)?.clone();
        let E::Block(inside, None) = yes.kind else {
            return None;
        };
        let [walk] = inside.stmts else { return None };
        let inward = self.removal_walk(view, statement(walk)?, cursor, index)?;
        let outward = (1..=view.columns.len()).find(|c| *c != inward)?;
        let chain = Chain {
            end,
            opposite,
            count,
            inward,
            outward,
        };
        self.prove_splice(view, inside.expr?, owner_id, cursor, &chain)?;
        let front = self.remove_boundary(first, owner_id)?;
        let back = self.remove_boundary(last, owner_id)?;
        let mut lines = self.checked_chain(view, &chain);
        let length = format!("{owner}.0.{}", chain.count);
        let start = format!("{owner}.0.{}", chain.end);
        let next = format!("{owner}.{inward}");
        let prev = format!("{owner}.{outward}");
        let current = self.unique_local("baCurrent".into());
        let row = self.unique_local("baRemove".into());
        let neighbor = self.unique_local("baAdjacent".into());
        lines.extend([
            format!("assert {at} < {length}"),
            format!("if {at} == 0u32 || {start}.is_none() {{ return {front} }}"),
            format!("if {length} - 1u32 == {at} {{ return {back} }}"),
            format!("let {current} = {start}"),
            format!(
                "for _ in 0u32..{at} {{
    if {current} is .Some({row}) {{ {current} = {next}[{row}] }} else {{ assert false }}
}}"
            ),
            format!(
                "if {current} is .Some({row}) {{
    if {prev}[{row}] is .Some({neighbor}) {{ {next}[{neighbor}] = {next}[{row}] }}
    if {next}[{row}] is .Some({neighbor}) {{ {prev}[{neighbor}] = {prev}[{row}] }}
    {length} = {length} - 1u32
    {next}[{row}] = .None
    {prev}[{row}] = .None
    return std.mem.replace(mut {owner}.3[{row}], .None)
}}"
            ),
            format!("{}.None", function.output),
        ]);
        Some(block(&lines))
    }

    fn remove_boundary(&mut self, exit: &'tcx Expr<'tcx>, owner: hir::HirId) -> Option<String> {
        let E::Ret(Some(call)) = only(exit)?.kind else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = call.kind else {
            return None;
        };
        if self.expr_local(base)? != owner || !builtin_reborrow(self.check.expr_adjustments(base)) {
            return None;
        }
        let start = self.calls.len();
        let result = self.expr(call).ok()?;
        let [edge] = &self.calls[start..] else {
            return None;
        };
        let callee = self.program.functions.get(&edge.target)?;
        let function = &self.program.functions[&self.key];
        (callee.link_view.as_ref()?.access == Access::Pop
            && callee.params[0].1 == function.params[0].1
            && callee.output == function.output)
            .then_some(result)
    }

    fn literal_bounds_panic(&self, branch: &Expr<'tcx>) -> Option<()> {
        let mut expr = branch;
        while let Some(inner) = only(expr) {
            expr = inner;
        }
        let E::Call(fun, [message]) = expr.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let E::Call(make, [text]) = message.kind else {
            return None;
        };
        let ty::FnDef(format, _) = *self.check.expr_ty(make).kind() else {
            return None;
        };
        let owner = self.tcx.inherent_impl_of_assoc(format)?;
        let def = self.tcx.type_of(owner).skip_binder().ty_adt_def()?;
        (matches!(fun.kind, E::Path(_))
            && matches!(make.kind, E::Path(_))
            && self.tcx.is_lang_item(id, crate::LangItem::PanicFmt)
            && self
                .tcx
                .is_lang_item(def.did(), crate::LangItem::FormatArguments)
            && self.tcx.item_name(format).as_str() == "from_str"
            && matches!(text.kind, E::Lit(lit) if matches!(lit.node, LitKind::Str(..))))
        .then_some(())
    }

    fn removal_walk(
        &self,
        view: &LinkView<'tcx>,
        expr: &'tcx Expr<'tcx>,
        cursor: hir::HirId,
        index: hir::HirId,
    ) -> Option<usize> {
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) = strip(expr).kind else {
            return None;
        };
        let E::Call(_, [range]) = head.kind else {
            return None;
        };
        let E::Struct(_, [lo, hi], hir::StructTailExpr::None) = range.kind else {
            return None;
        };
        if !self.tcx.is_lang_item(
            self.check.expr_ty(range).ty_adt_def()?.did(),
            crate::LangItem::Range,
        ) || lo.ident.name.as_str() != "start"
            || hi.ident.name.as_str() != "end"
            || !literal(lo.expr, 0)
            || self.expr_local(hi.expr)? != index
        {
            return None;
        }
        let E::Loop(block, None, hir::LoopSource::ForLoop, _) = outer.body.kind else {
            return None;
        };
        let (_, some) = Self::for_loop_step(block).ok()?;
        let E::Match(field, [empty, step], MatchSource::Normal) = strip(some.body).kind else {
            return None;
        };
        let E::Assign(dst, src, _) = step.body.kind else {
            return None;
        };
        if !self.none_pattern(empty.pat)
            || empty.guard.is_some()
            || step.guard.is_some()
            || self.expr_local(dst)? != cursor
            || self.expr_local(src)? != self.some_binding(step.pat)?
        {
            return None;
        }
        self.literal_bounds_panic(empty.body)?;
        view.column(self.link_field(view, field, cursor)?)
    }

    fn prove_splice(
        &self,
        view: &LinkView<'tcx>,
        expr: &'tcx Expr<'tcx>,
        owner: hir::HirId,
        cursor: hir::HirId,
        chain: &Chain,
    ) -> Option<()> {
        let E::Block(block, None) = expr.kind else {
            return None;
        };
        let [take, fix_prev, fix_next, decrement] = block.stmts else {
            return None;
        };
        let (old, allocation) = local(take)?;
        self.prove_link_reclaim(view, allocation, cursor)?;
        let boxed = |e| self.reclaimed_field(e, old, allocation, view);
        for (step, source, target) in [
            (fix_prev, chain.outward, chain.inward),
            (fix_next, chain.inward, chain.outward),
        ] {
            let E::If(test, update, None) = statement(step)?.kind else {
                return None;
            };
            let E::Let(test) = strip(test).kind else {
                return None;
            };
            let id = binding(self.some_payload(test.pat)?)?;
            let E::Assign(field, value, _) = only(update)?.kind else {
                return None;
            };
            let E::Field(base, _) = field.kind else {
                return None;
            };
            let E::MethodCall(_, ptr, [], _) = base.kind else {
                return None;
            };
            self.non_null_call(view, base, ptr, id, "as_mut")?;
            if view.column(boxed(test.init)?)? != source
                || view.column(boxed(value)?)? != target
                || self.check.expr_ty_adjusted(base) != view.node
                || view.column(self.check.field_index(field.hir_id).as_usize())? != target
            {
                return None;
            }
        }
        let E::Call(fun, [payload]) = block.expr?.kind else {
            return None;
        };
        let ty::FnDef(some, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        (self.link_header(self.link_decrement(statement(decrement)?)?, owner)? == chain.count
            && matches!(fun.kind, E::Path(_))
            && matches!(self.tcx.def_kind(some), DefKind::Ctor(..))
            && self
                .tcx
                .is_lang_item(self.tcx.parent(some), crate::LangItem::OptionSome)
            && view.column(boxed(payload)?).is_none())
        .then_some(())
    }
}
