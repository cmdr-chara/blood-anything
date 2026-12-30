//! Reclaim a boxed endpoint from a closed list. The input supplies one
//! distinct, exclusively owned global Box allocation per occupied row.
//! Retiring a row clears all three slots without renumbering surviving nodes.
use super::*;
use crate::lower::pointer_cursor::{local, statement};
use crate::program::{builtin_reborrow, loan_option_none, strip_trivial_hir as strip};
use crate::types::owned_chain::last;

mod remove;

struct Chain {
    end: String,
    opposite: String,
    count: String,
    inward: usize,
    outward: usize,
}

fn literal(expr: &Expr<'_>, value: u128) -> bool {
    matches!(expr.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == value))
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn pop_link_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &LinkView<'tcx>,
        owner_id: hir::HirId,
    ) -> Option<String> {
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let (steps, tail) = last(outer)?;
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        if view.access == Access::Remove {
            return self.remove_link_body(
                view,
                owner_id,
                binding(body.params[1].pat)?,
                steps,
                tail,
            );
        }
        if steps.is_empty()
            && let E::MethodCall(_, arg, [], _) | E::Call(_, [arg]) = tail.kind
            && self.expr_local(arg) == Some(owner_id)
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
        if view.access == Access::Drain {
            if !steps.is_empty() {
                return None;
            }
            return self.drain_link_body(tail, owner_id, &function.params[0].1);
        }
        let E::MethodCall(_, link, [map], _) = tail.kind else {
            return None;
        };
        let E::Closure(closure) = map.kind else {
            return None;
        };
        let mapper = self.tcx.hir_body(closure.body);
        let [param] = mapper.params else { return None };
        let E::Block(inner, None) = mapper.value.kind else {
            return None;
        };
        let [take, fix, attach, decrement] = inner.stmts else {
            return None;
        };
        let (old, allocation) = local(take)?;
        self.prove_link_reclaim(view, allocation, binding(param.pat)?)?;
        let header = |e| self.link_header(e, owner_id);
        let boxed = |e| self.reclaimed_field(e, old, allocation, view);
        if !self.real_option_method(self.check.type_dependent_def_id(tail.hir_id)?, "map")
            || !self.check.expr_adjustments(map).is_empty()
            || view.column(boxed(inner.expr?)?).is_some()
        {
            return None;
        }
        let E::Match(neighbor, [present, absent], MatchSource::Normal) = statement(fix)?.kind
        else {
            return None;
        };
        let adjacent = binding(self.some_payload(present.pat)?)?;
        let E::Assign(back, none, _) = present.body.kind else {
            return None;
        };
        let E::Field(base, _) = back.kind else {
            return None;
        };
        let E::MethodCall(_, ptr, [], _) = base.kind else {
            return None;
        };
        self.non_null_call(view, base, ptr, adjacent, "as_mut")?;
        let E::Assign(other, empty, _) = absent.body.kind else {
            return None;
        };
        let E::Assign(replace, next, _) = statement(attach)?.kind else {
            return None;
        };
        let end = header(link)?;
        let opposite = header(other)?;
        let inward = view.column(boxed(neighbor)?)?;
        let outward = view.column(self.check.field_index(back.hir_id).as_usize())?;
        if present.guard.is_some()
            || absent.guard.is_some()
            || !self.none_pattern(absent.pat)
            || !view.roots.contains(&end)
            || !view.roots.contains(&opposite)
            || end == opposite
            || header(replace)? != end
            || self.check.expr_ty_adjusted(base) != view.node
            || outward == inward
            || view.column(boxed(next)?)? != inward
            || !loan_option_none(self.tcx, &self.check, none)
            || !loan_option_none(self.tcx, &self.check, empty)
        {
            return None;
        }
        let count = header(self.link_decrement(statement(decrement)?)?)?;
        match steps {
            [] => (),
            [guard] => {
                let E::If(test, exit, None) = statement(guard)?.kind else {
                    return None;
                };
                let E::Binary(op, length, zero) = strip(test).kind else {
                    return None;
                };
                let E::Block(exit, None) = exit.kind else {
                    return None;
                };
                let ([], ret) = last(exit)? else { return None };
                let E::Ret(Some(value)) = ret.kind else {
                    return None;
                };
                if op.node != hir::BinOpKind::Eq
                    || header(length)? != count
                    || !literal(zero, 0)
                    || !loan_option_none(self.tcx, &self.check, value)
                {
                    return None;
                }
            }
            _ => return None,
        }

        let chain = Chain {
            end,
            opposite,
            count,
            inward,
            outward,
        };
        let mut lines = self.checked_chain(view, &chain);
        let row = self.unique_local("baRow".into());
        let cursor = self.unique_local("baCursor".into());
        let end = format!("{owner}.0.{}", chain.end);
        let other = format!("{owner}.0.{}", chain.opposite);
        let count = format!("{owner}.0.{}", chain.count);
        let forward = format!("{owner}.{inward}");
        let backward = format!("{owner}.{outward}");
        lines.extend([
            // Both Rust decrements are exact on a validated nonempty list.
            format!("if {end} is .Some({row}) {{
    if {forward}[{row}] is .Some({cursor}) {{ {backward}[{cursor}] = .None }} else {{ {other} = .None }}
    {end} = {forward}[{row}]
    {count} = {count} - 1u32
    {forward}[{row}] = .None
    {backward}[{row}] = .None
    return std.mem.replace(mut {owner}.3[{row}], .None)
}}"),
            format!("{}.None", function.output)
        ]);
        Some(block(&lines))
    }

    fn link_header(&self, e: &Expr<'tcx>, owner: hir::HirId) -> Option<String> {
        let E::Field(base, name) = e.kind else {
            return None;
        };
        (self.expr_local(base)? == owner && builtin_reborrow(self.check.expr_adjustments(base)))
            .then(|| ident(name.name))
    }

    fn reclaimed_field(
        &self,
        e: &Expr<'tcx>,
        old: hir::HirId,
        allocation: &Expr<'tcx>,
        view: &LinkView<'tcx>,
    ) -> Option<usize> {
        let E::Field(base, _) = e.kind else {
            return None;
        };
        (self.expr_local(base)? == old
            && self.check.expr_ty(base) == self.check.expr_ty(allocation)
            && self.check.expr_ty_adjusted(base) == view.node
            && self.check.expr_adjustments(e).is_empty())
        .then(|| self.check.field_index(e.hir_id).as_usize())
    }

    fn checked_chain(&self, view: &LinkView<'tcx>, chain: &Chain) -> Vec<String> {
        let Chain {
            end,
            opposite,
            count,
            inward,
            outward,
        } = chain;
        let owner = &self.program.functions[&self.key].params[0].0;
        let row = self.unique_local("baRow".into());
        let cursor = self.unique_local("baCursor".into());
        let previous = self.unique_local("baPrevious".into());
        let live = self.unique_local("baLive".into());
        let end = format!("{owner}.0.{end}");
        let other = format!("{owner}.0.{opposite}");
        let count = format!("{owner}.0.{count}");
        let forward = format!("{owner}.{inward}");
        let backward = format!("{owner}.{outward}");
        let mut lines = view.guards(owner, &self.unique_local("baIndex".into()), &row);
        // A finite traversal with reciprocal links and exactly as many
        // steps as occupied rows proves uniqueness and excludes orphans.
        lines.extend([
            format!("let {live} = 0u64"),
            format!(
                "for {row} in 0u64..{owner}.3.len() {{
    if {owner}.3[{row}].is_some() {{ {live} = {live} + 1u64 }} else {{
        assert {forward}[{row}].is_none()
        assert {backward}[{row}].is_none()
    }}
}}"
            ),
            format!("assert {count}.to_u64() == {live}"),
            format!("let {cursor} = {end}"),
            format!("let {previous} = Option<u64>.None"),
            format!(
                "while {cursor} is .Some({row}) {{
    assert {live} > 0u64
    assert {owner}.3[{row}].is_some()
    assert {backward}[{row}] == {previous}
    {previous} = {cursor}
    {cursor} = {forward}[{row}]
    {live} = {live} - 1u64
}}"
            ),
            format!("assert {live} == 0u64"),
            format!("assert {previous} == {other}"),
        ]);
        lines
    }

    // Only the loop test may have effects. The callee validates the
    // entire owned chain and retires one row for each successful test.
    fn drain_link_body(
        &mut self,
        tail: &'tcx Expr<'tcx>,
        owner: hir::HirId,
        layout: &str,
    ) -> Option<String> {
        let E::Loop(inner, _, hir::LoopSource::While, _) = tail.kind else {
            return None;
        };
        let ([], test) = last(inner)? else {
            return None;
        };
        let E::If(cond, repeat, _) = test.kind else {
            return None;
        };
        let E::Block(empty, None) = repeat.kind else {
            return None;
        };
        let cond = strip(cond);
        let E::MethodCall(_, pop, [], _) = cond.kind else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = pop.kind else {
            return None;
        };
        if !empty.stmts.is_empty()
            || empty.expr.is_some()
            || !self.real_option_method(self.check.type_dependent_def_id(cond.hir_id)?, "is_some")
            || self.expr_local(base)? != owner
            || !builtin_reborrow(self.check.expr_adjustments(base))
        {
            return None;
        }
        let remove = self.expr(pop).ok()?;
        let [call] = self.calls.as_slice() else {
            return None;
        };
        let callee = self.program.functions.get(&call.target)?;
        (callee.link_view.as_ref()?.access == Access::Pop && callee.params[0].1 == layout)
            .then(|| block(&[format!("while {remove}.is_some() {{}}")]))
    }

    fn non_null_call(
        &self,
        view: &LinkView<'tcx>,
        call: &Expr<'tcx>,
        ptr: &Expr<'tcx>,
        id: hir::HirId,
        name: &str,
    ) -> Option<()> {
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        (self.expr_local(ptr)? == id
            && self.check.expr_ty(ptr) == view.pointer
            && !method.is_local()
            && self.tcx.crate_name(method.krate).as_str() == "core"
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.item_name(method).as_str() == name)
            .then_some(())
    }

    fn prove_link_reclaim(
        &self,
        view: &LinkView<'tcx>,
        allocation: &Expr<'tcx>,
        id: hir::HirId,
    ) -> Option<()> {
        let E::Call(fun, [raw]) = allocation.kind else {
            return None;
        };
        let E::MethodCall(_, ptr, [], _) = raw.kind else {
            return None;
        };
        let ty::Adt(def, args) = *self.check.expr_ty(allocation).kind() else {
            return None;
        };
        self.box_operation(fun, def, "from_raw")?;
        self.non_null_call(view, raw, ptr, id, "as_ptr")?;
        (self.program.types.global_allocator(args)
            && args.type_at(0) == view.node
            && self.check.expr_adjustments(raw).is_empty()
            && self.check.expr_adjustments(allocation).is_empty())
        .then_some(())
    }

    fn link_decrement(&self, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let length = match expr.kind {
            E::AssignOp(op, length, one)
                if op.node.as_str() == "-="
                    && literal(one, 1)
                    && self.check.type_dependent_def_id(expr.hir_id).is_none() =>
            {
                length
            }
            E::Assign(length, rhs, _) => {
                let E::MethodCall(_, sum, [zero], _) = rhs.kind else {
                    return None;
                };
                let E::MethodCall(_, base, [minus], _) = sum.kind else {
                    return None;
                };
                let E::Unary(UnOp::Neg, one) = minus.kind else {
                    return None;
                };
                let method = self.check.type_dependent_def_id(sum.hir_id)?;
                let (E::Field(a, _), E::Field(b, _)) = (length.kind, base.kind) else {
                    return None;
                };
                if !self
                    .real_option_method(self.check.type_dependent_def_id(rhs.hir_id)?, "unwrap_or")
                    || !literal(zero, 0)
                    || !literal(one, 1)
                    || self.expr_local(a)? != self.expr_local(b)?
                    || self.check.field_index(length.hir_id) != self.check.field_index(base.hir_id)
                    || method.is_local()
                    || self.tcx.crate_name(method.krate).as_str() != "core"
                    || self.tcx.trait_of_assoc(method).is_some()
                    || self.tcx.item_name(method).as_str() != "checked_add_signed"
                {
                    return None;
                }
                length
            }
            _ => return None,
        };
        (self.check.expr_ty(length) == self.tcx.types.u32).then_some(length)
    }
}
