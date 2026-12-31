//! Mutable iterator elements stay in their owner's storage. A slot identifies
//! one Rust loan, including while a second loan is obtained from the back.
use super::*;
use crate::program::{builtin_reborrow, strip_trivial_hir as strip};
use rustc_span::Symbol;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn terminal_contract(&mut self, name: &str, ty: &[Ty<'tcx>], declaration: &str) {
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(name.into(), declaration.into());
        let args = ty.iter().map(|t| (*t).into()).collect::<Vec<_>>();
        self.method_witnesses
            .push((Symbol::intern(name), self.tcx.mk_args(&args)));
    }

    // Only the immediate assignment of a moved source element is permitted.
    // The destination is a reborrow of a mutable iterator parameter. Drop of
    // the displaced value belongs to the write, never to the next poll.
    pub(super) fn slot_writes(
        &mut self,
        count: &'tcx Expr<'tcx>,
        mapped: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::MethodCall(_, zip, [callback], _) = mapped.kind else {
            return None;
        };
        let E::MethodCall(_, from, [dest], _) = zip.kind else {
            return None;
        };
        let E::MethodCall(_, source, [], _) = from.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        if !self.key.is_original()
            || strip(self.tcx.hir_body_owned_by(self.id.expect_local()).value).hir_id
                != count.hir_id
            || !self.iterator_method(count, "count")
            || !self.iterator_method(mapped, "map")
            || !self.iterator_method(zip, "zip")
            || self.direct_opaque_into_call(from).is_none()
            || !self.fixed_local(source)
            || !self.fixed_local(dest)
            || !self.check.expr_adjustments(source).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(dest))
            || !self.tcx.closure_captures(closure.def_id).is_empty()
        {
            return None;
        }
        let ty::Ref(_, owner, hir::Mutability::Mut) = *self.check.expr_ty(dest).kind() else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [pair] = body.params else { return None };
        let PatKind::Tuple([x, y], dots) = pair.pat.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, new, _, None) = x.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, old, _, None) = y.kind else {
            return None;
        };
        let E::Assign(place, value, _) = strip(body.value).kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, slot) = place.kind else {
            return None;
        };
        let item = self.check.expr_ty(value);
        let input = self.check.expr_ty(source);
        let element = self.tcx.get_diagnostic_item(sym::IteratorItem)?;
        let stored = self.normalized_item(element, owner)?;
        if dots.as_opt_usize().is_some()
            || !matches!(item.kind(), ty::Param(_))
            || !matches!(owner.kind(), ty::Param(_))
            || !matches!(input.kind(), ty::Param(_))
            || self.expr_local(slot) != Some(old)
            || self.expr_local(value) != Some(new)
            || self.check.type_dependent_def_id(place.hir_id).is_some()
            || !self.check.expr_adjustments(value).is_empty()
            || !matches!(*stored.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == item)
            || self.normalized_item(element, self.check.expr_ty(from))? != item
            || self.check.expr_ty(place) != item
            || self.check.expr_ty_adjusted(dest) != self.check.expr_ty(dest)
            || !self
                .tcx
                .hir_body_owned_by(self.id.expect_local())
                .params
                .iter()
                .any(|p| Some(p.pat.hir_id) == self.expr_local(dest))
        {
            return None;
        }
        Some((|| {
            let mut lines = vec![];
            self.register_into_iter_witness_operation()
                .ok_or("into iterator")?;
            let next = self
                .opaque_iterator_source(source, input, &mut lines)?
                .ok_or("projected source")?;
            self.terminal_contract(
                "BaWriteSlots",
                &[owner, item],
                r#"pub trait BaWriteSlots<A> {
    fn next_slot(mut cursor: Self) -> Option<u64>
    fn replace(mut cursor: Self, slot: u64, move value: A)
    fn discard(move value: A)
}"#,
            );
            let name = self.ty(owner)?;
            let target = self.expr(dest)?;
            let n = self.unique_local("baWritten".into());
            let x = self.unique_local("baValue".into());
            let y = self.unique_local("baSlot".into());
            lines.push(format!("let {n}: u64 = 0"));
            lines.push(format!(
                "while true {{
    match move {next} {{
        .None => break,
        .Some({x}) => match BaWriteSlots.next_slot<{name}>(mut {target}) {{
            .None => {{ BaWriteSlots.discard<{name}>(move {x}); break }},
            .Some({y}) => {{
                BaWriteSlots.replace<{name}>(mut {target}, {y}, move {x})
                {n} += 1
            }}
        }}
    }}
}}"
            ));
            lines.push(n);
            Ok(block(&lines))
        })())
    }

    // Rust invokes rfind on the actual DoubleEndedIterator. Keep it as a
    // dependency operation: it may override rfind or try_rfold. The cursor
    // borrows the same predicate as the forward test.
    pub(super) fn slot_search(&mut self, b: &'tcx hir::Block<'tcx>) -> Option<Code> {
        let [counter, init, walk] = b.stmts else {
            return None;
        };
        let StmtKind::Let(start) = counter.kind else {
            return None;
        };
        let StmtKind::Let(iter) = init.kind else {
            return None;
        };
        let StmtKind::Expr(walk) = walk.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::MUT, total, _, None) = start.pat.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::MUT, cursor, _, None) = iter.pat.kind else {
            return None;
        };
        let call = iter.init?;
        let E::MethodCall(_, source, [], _) = call.kind else {
            return None;
        };
        if !self.key.is_original()
            || !matches!(self.tcx.hir_body_owned_by(self.id.expect_local()).value.kind,
                E::Block(root,None) if root.hir_id == b.hir_id)
            || start.els.is_some()
            || iter.els.is_some()
            || self.direct_opaque_into_call(call).is_none()
            || !self.fixed_local(source)
            || !self.check.expr_adjustments(source).is_empty()
            || !matches!(start.init?.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n,_) if n.get()==0))
            || self.expr_local(b.expr?) != Some(total)
            || !self.check.expr_ty(b.expr?).is_usize()
        {
            return None;
        }
        let E::Loop(inner, None, LoopSource::While, _) = strip(walk).kind else {
            return None;
        };
        let E::If(cond, yes, _) = inner.expr?.kind else {
            return None;
        };
        let E::Let(take) = cond.kind else { return None };
        let front = self.some_binding(take.pat)?;
        let E::MethodCall(_, receiver, [], _) = take.init.kind else {
            return None;
        };
        let E::Block(loop_body, None) = yes.kind else {
            return None;
        };
        let [test, inc] = loop_body.stmts else {
            return None;
        };
        let StmtKind::Semi(add) = inc.kind else {
            return None;
        };
        let E::AssignOp(op, lhs, rhs) = add.kind else {
            return None;
        };
        let StmtKind::Expr(branch) = test.kind else {
            return None;
        };
        let E::If(neg, then, None) = strip(branch).kind else {
            return None;
        };
        let E::Unary(UnOp::Not, invoke) = strip(neg).kind else {
            return None;
        };
        let E::Call(pred, [head]) = invoke.kind else {
            return None;
        };
        let E::Match(find, [hit, miss], MatchSource::Normal) = strip(then).kind else {
            return None;
        };
        let E::MethodCall(_, rev, [callback], _) = find.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let cb = self.tcx.hir_body(closure.body);
        let [candidate] = cb.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = candidate.pat.kind else {
            return None;
        };
        let E::Call(again, [arg]) = strip(cb.value).kind else {
            return None;
        };
        let E::Call(swap, [left, right]) = strip(hit.body).kind else {
            return None;
        };
        let ty::FnDef(method, _) = *self.check.expr_ty(swap).kind() else {
            return None;
        };
        let E::Break(dest, None) = strip(miss.body).kind else {
            return None;
        };
        let back = self.some_binding(hit.pat)?;
        let owner = self.check.expr_ty(source);
        let state = self.check.expr_ty(call);
        let ty::Ref(_, item, hir::Mutability::Mut) = *self.check.expr_ty(head).kind() else {
            return None;
        };
        let ty::Param(fun) = *self.check.expr_ty(pred).kind() else {
            return None;
        };
        let rfind = self.check.type_dependent_def_id(find.hir_id)?;
        let double = self.tcx.trait_of_assoc(rfind)?;
        if !matches!(owner.kind(), ty::Param(_))
            || !matches!(item.kind(), ty::Param(_))
            || !inner.stmts.is_empty()
            || loop_body.expr.is_some()
            || self.expr_local(receiver) != Some(cursor)
            || self.expr_local(rev) != Some(cursor)
            || !self.iterator_method(take.init, "next")
            || self.tcx.crate_name(double.krate).as_str() != "core"
            || self.tcx.item_name(double).as_str() != "DoubleEndedIterator"
            || self.tcx.item_name(rfind).as_str() != "rfind"
            || self.check.node_args(find.hir_id).type_at(0) != state
            || self.check.node_args(take.init.hir_id).type_at(0) != state
            || !matches!(closure.capture_clause, rustc_ast::CaptureBy::Ref)
            || self.expr_local(pred)? != self.expr_local(again)?
            || ![pred, again, head, arg, left, right, receiver, rev]
                .iter()
                .all(|e| builtin_reborrow(self.check.expr_adjustments(e)))
            || ![head, arg].iter().all(|e| {
                matches!(*self.check.expr_ty_adjusted(e).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == item)
            })
            || self.expr_local(head) != Some(front)
            || self.expr_local(arg) != Some(binding)
            || !matches!(swap.kind, E::Path(_))
            || !self
                .tcx
                .is_diagnostic_item(Symbol::intern("mem_swap"), method)
            || self.check.node_args(swap.hir_id).type_at(0) != item
            || self.expr_local(left) != Some(front)
            || self.expr_local(right) != Some(back)
            || !self.none_pattern(miss.pat)
            || hit.guard.is_some()
            || miss.guard.is_some()
            || dest.target_id.ok()? != strip(walk).hir_id
            || op.node.as_str() != "+="
            || self.expr_local(lhs) != Some(total)
            || !matches!(rhs.kind,E::Lit(lit) if matches!(lit.node, LitKind::Int(n,_) if n.get()==1))
        {
            return None;
        }
        let value = self.ty(item).ok()?;
        if self.program.functions[&self.key]
            .callables
            .get(&fun.index)?
            .text
            != format!("({value}) -> bool")
        {
            return None;
        }
        Some((|| {
            self.terminal_contract(
                "BaSearchSlots",
                &[state, item],
                r#"pub trait BaSearchSlots<A> {
    fn next_slot(mut cursor: Self) -> Option<u64>
    fn inspect(cursor: Self, slot: u64, pred: (A) -> bool) -> bool
    fn rfind(mut cursor: Self, pred: (A) -> bool) -> Option<u64>
    fn swap(mut cursor: Self, first: u64, second: u64)
    fn finish(move cursor: Self)
}"#,
            );
            let ty = self.ty(state)?;
            let input = self.expr(call)?;
            let f = self.expr(pred)?;
            let current = self.unique_local("baCursor".into());
            let n = self.unique_local("baAccepted".into());
            let x = self.unique_local("baFront".into());
            let y = self.unique_local("baBack".into());
            Ok(format!(
                "{{
    let {n}: u64 = 0
    let {current}: {ty} = {input}
    while true {{
        match BaSearchSlots.next_slot<{ty}>(mut {current}) {{
            .None => break,
            .Some({x}) => {{
                if !BaSearchSlots.inspect<{ty}>({current}, {x}, {f}) {{
                    match BaSearchSlots.rfind<{ty}>(mut {current}, {f}) {{
                        .None => break,
                        .Some({y}) => BaSearchSlots.swap<{ty}>(mut {current}, {x}, {y})
                    }}
                }}
                {n} += 1
            }}
        }}
    }}
    BaSearchSlots.finish<{ty}>(move {current})
    {n}
}}"
            ))
        })())
    }
}
