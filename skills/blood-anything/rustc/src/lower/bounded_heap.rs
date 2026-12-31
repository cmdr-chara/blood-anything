//! Collect a fused prefix into a max heap, replace the root through a
//! statement-scoped PeekMut and drain it in ascending order. The standard
//! library's right child tie break matters for distinct but equal entries.
use super::*;
use crate::program::strip_trivial_hir as strip;

const HEAP: &str = r#"pub trait BaHeapInput<A> {
    fn last(move cursor: Self) -> Option<A>
    fn minimum(move cursor: Self) -> Option<A>
    fn begin(move cursor: Self, limit: u64) -> Self
    fn prefix_next(mut cursor: Self) -> Option<A>
    fn tail_next(mut cursor: Self) -> Option<A>
    fn finish(move cursor: Self)
    fn discard(move item: A)
    fn less(left: A, right: A) -> bool
    fn le(left: A, right: A) -> bool
    fn greater(left: A, right: A) -> bool
    fn ge(left: A, right: A) -> bool
}

priv fn baHeapSift<A: std.Storable, I: BaHeapInput<A>>(mut data: Vec<A>, start: u64, end: u64) {
    let pos = start
    while pos < end / 2u64 {
        let child = pos * 2u64 + 1u64
        if child + 1u64 < end {
            if BaHeapInput.le<I>(data[child], data[child + 1u64]) { child += 1u64 }
            if BaHeapInput.ge<I>(data[pos], data[child]) { break }
            data.swap(pos, child)
            pos = child
        } else {
            if BaHeapInput.less<I>(data[pos], data[child]) { data.swap(pos, child) }
            break
        }
    }
}"#;

fn literal(expr: &Expr<'_>, expected: u128) -> bool {
    matches!(expr.kind,E::Lit(lit) if matches!(lit.node,LitKind::Int(n,_) if n.get()==expected))
}

fn stmt<'tcx>(statement: &'tcx hir::Stmt<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    match statement.kind {
        StmtKind::Expr(e) | StmtKind::Semi(e) => Some(strip(e)),
        _ => None,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn heap_guard(
        &self,
        statement: &'tcx hir::Stmt<'tcx>,
        limit: hir::HirId,
        k: u128,
    ) -> Option<&'tcx hir::Block<'tcx>> {
        let E::If(cond, yes, None) = stmt(statement)?.kind else {
            return None;
        };
        let E::Binary(op, lhs, rhs) = strip(cond).kind else {
            return None;
        };
        let E::Block(b, None) = yes.kind else {
            return None;
        };
        (op.node == hir::BinOpKind::Eq
            && self.expr_local(lhs) == Some(limit)
            && literal(rhs, k)
            && self.check.expr_ty(lhs).is_usize()
            && !self.check.is_method_call(strip(cond)))
        .then_some(b)
    }

    fn heap_into(&self, e: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, value, [], _) = e.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        self.tcx
            .is_lang_item(method, crate::LangItem::IntoIterIntoIter)
            .then_some(value)
    }

    // A local extension may give collect() a shorter name. Resolve the
    // concrete impl for Option::IntoIter before trusting its default body.
    fn collects_option(&self, collect: &'tcx Expr<'tcx>, input: &'tcx Expr<'tcx>) -> bool {
        if self.iterator_method(collect, "collect") {
            return true;
        }
        let Some(method) = self.check.type_dependent_def_id(collect.hir_id) else {
            return false;
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Ok(Some(instance)) =
            ty::Instance::try_resolve(self.tcx, env, method, self.check.node_args(collect.hir_id))
        else {
            return false;
        };
        let Some(id) = instance.def_id().as_local() else {
            return false;
        };
        let Some(body) = self.tcx.hir_maybe_body_owned_by(id) else {
            return false;
        };
        let [arg] = body.params else { return false };
        let check = self.tcx.typeck(id);
        let tail = strip(body.value);
        let E::MethodCall(_, owner, [], _) = tail.kind else {
            return false;
        };
        let Some(callee) = check.type_dependent_def_id(tail.hir_id) else {
            return false;
        };
        self.tcx.trait_of_assoc(callee) == self.tcx.lang_items().iterator_trait()
            && self.tcx.item_name(callee).as_str() == "collect"
            && matches!(owner.kind,E::Path(ref q) if check.qpath_res(q,owner.hir_id)==Res::Local(arg.pat.hir_id))
            && check.expr_adjustments(owner).is_empty()
            && self.check.expr_adjustments(input).is_empty()
    }

    fn heap_read(&self, e: &'tcx Expr<'tcx>, name: &str, heap: hir::HirId) -> bool {
        let E::MethodCall(_, owner, [], _) = e.kind else {
            return false;
        };
        let Some(method) = self.check.type_dependent_def_id(e.hir_id) else {
            return false;
        };
        self.expr_local(owner) == Some(heap)
            && self.tcx.crate_name(method.krate).as_str() == "alloc"
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.item_name(method).as_str() == name
            && self.tcx.impl_of_assoc(method).is_some_and(|id| {
                self.tcx.type_of(id).skip_binder().ty_adt_def()
                    == self.check.expr_ty(owner).ty_adt_def()
            })
    }

    fn heap_peek(&self, e: &'tcx Expr<'tcx>, name: &str, heap: hir::HirId) -> bool {
        let E::Unary(UnOp::Deref, unwrap) = e.kind else {
            return false;
        };
        let E::MethodCall(_, peek, [], _) = unwrap.kind else {
            return false;
        };
        self.check
            .type_dependent_def_id(unwrap.hir_id)
            .is_some_and(|id| self.is_option_unwrap(id))
            && self.heap_read(peek, name, heap)
    }

    // The optional debug guard is accepted only with the two primitive
    // operands of the real core macro. A user expression must never be
    // discarded as though it were a diagnostic.
    fn heap_debug_guard(
        &self,
        e: &'tcx Expr<'tcx>,
        heap: hir::HirId,
        limit: hir::HirId,
    ) -> Option<bool> {
        if !e
            .span
            .macro_backtrace()
            .filter_map(|m| m.macro_def_id)
            .any(|id| {
                self.tcx.crate_name(id.krate).as_str() == "core"
                    && self.tcx.item_name(id).as_str() == "debug_assert_eq"
            })
        {
            return None;
        }
        let E::If(cond, yes, None) = strip(e).kind else {
            return None;
        };
        let E::Lit(lit) = strip(cond).kind else {
            return None;
        };
        let LitKind::Bool(enabled) = lit.node else {
            return None;
        };
        let E::Match(head, [arm], MatchSource::Normal) = shared_write::single(yes)?.kind else {
            return None;
        };
        let E::Tup([l, r]) = head.kind else {
            return None;
        };
        let (E::AddrOf(_, _, lhs), E::AddrOf(_, _, rhs)) = (l.kind, r.kind) else {
            return None;
        };
        if arm.guard.is_some()
            || !self.heap_read(lhs, "len", heap)
            || self.expr_local(rhs) != Some(limit)
        {
            return None;
        }
        // Extra arguments to the panic formatter could themselves run code.
        // On this path the guard is provably true: all k prefix elements
        // were present and each root replacement preserves length.
        Some(enabled)
    }

    fn heap_replace(
        &self,
        callback: &'tcx Expr<'tcx>,
        heap: hir::HirId,
        limit: hir::HirId,
        item: Ty<'tcx>,
    ) -> Option<bool> {
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = param.pat.kind else {
            return None;
        };
        let E::Block(b, None) = body.value.kind else {
            return None;
        };
        let (prefix, branch) = if let Some(tail) = b.expr {
            (b.stmts, tail)
        } else {
            let (last, rest) = b.stmts.split_last()?;
            (rest, stmt(last)?)
        };
        let debug = match prefix {
            [] => false,
            [guard] => self.heap_debug_guard(stmt(guard)?, heap, limit)?,
            _ => return None,
        };
        let E::If(test, yes, None) = strip(branch).kind else {
            return None;
        };
        let E::Binary(op, left, right) = strip(test).kind else {
            return None;
        };
        let E::Assign(place, rhs, _) = shared_write::single(yes)?.kind else {
            return None;
        };
        if !matches!(closure.capture_clause, rustc_ast::CaptureBy::Ref)
            || op.node != hir::BinOpKind::Gt
            || self.expr_local(right) != Some(value)
            || self.expr_local(rhs) != Some(value)
            || self.check.expr_ty(rhs) != item
            || self.check.expr_ty(left) != item
            || self.check.expr_ty(place) != item
            || !self.heap_peek(left, "peek", heap)
            || !self.heap_peek(place, "peek_mut", heap)
            || !self
                .check
                .type_dependent_def_id(strip(test).hir_id)
                .is_some_and(|m| {
                    self.tcx
                        .trait_of_assoc(m)
                        .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::PartialOrd, tr))
                })
        {
            return None;
        }
        Some(debug)
    }

    pub(super) fn bounded_heap(&mut self, b: &'tcx hir::Block<'tcx>) -> Option<Code> {
        let stmts = match b.stmts {
            [first, rest @ ..] if matches!(first.kind, StmtKind::Item(_)) => rest,
            stmts => stmts,
        };
        let [zero, one, fused, init, visit] = stmts else {
            return None;
        };
        let StmtKind::Let(local) = init.kind else {
            return None;
        };
        let collect = local.init?;
        let heap_ty = self.check.expr_ty(collect);
        let ty::Adt(def, args) = *heap_ty.kind() else {
            return None;
        };
        if !self.key.is_original()
            || def.did().is_local()
            || self.tcx.crate_name(def.did().krate).as_str() != "alloc"
            || self.tcx.def_path_str(def.did()) != "std::collections::BinaryHeap"
            || !self.program.types.global_allocator(args)
            || !self.iterator_method(collect, "collect")
        {
            return None;
        }
        let item = args.type_at(0);
        let ty::Alias(_, projection) = *item.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projection.kind else {
            return None;
        };
        let owner = projection.args.type_at(0);
        let function = self.tcx.hir_body_owned_by(self.id.expect_local());
        let [source, k] = function.params else {
            return None;
        };
        let limit = k.pat.hir_id;
        let StmtKind::Let(binding) = fused.kind else {
            return None;
        };
        let fuse = binding.init?;
        let E::MethodCall(_, input, [], _) = fuse.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::MUT, state, _, None) = binding.pat.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::MUT, heap, _, None) = local.pat.kind else {
            return None;
        };
        let E::MethodCall(_, take, [], _) = collect.kind else {
            return None;
        };
        let E::MethodCall(_, borrow, [count], _) = take.kind else {
            return None;
        };
        let E::MethodCall(_, cursor, [], _) = borrow.kind else {
            return None;
        };
        let each = stmt(visit)?;
        let E::MethodCall(_, remaining, [callback], _) = each.kind else {
            return None;
        };
        let tail = b.expr?;
        let sorted = self.heap_into(tail)?;
        if binding.els.is_some()
            || local.els.is_some()
            || !matches!(owner.kind(), ty::Param(_))
            || !self.tcx.is_diagnostic_item(sym::IteratorItem, def_id)
            || !matches!(function.value.kind,E::Block(root,None) if root.hir_id==b.hir_id)
            || self.expr_local(input) != Some(source.pat.hir_id)
            || self.check.expr_ty(input) != owner
            || !self.check.expr_adjustments(input).is_empty()
            || !self.iterator_method(fuse, "fuse")
            || self.expr_local(cursor) != Some(state)
            || self.expr_local(remaining) != Some(state)
            || self.expr_local(count) != Some(limit)
            || !self.iterator_method(take, "take")
            || !self.iterator_method(borrow, "by_ref")
            || !self.iterator_method(each, "for_each")
            || !self.heap_read(sorted, "into_sorted_vec", heap)
            || self
                .program
                .types
                .vec_into_iter_item(self.check.expr_ty(tail))
                != Some(item)
        {
            return None;
        }
        let z = self.heap_guard(zero, limit, 0)?;
        let o = self.heap_guard(one, limit, 1)?;
        let ([last, empty], [single]) = (z.stmts, o.stmts) else {
            return None;
        };
        let last = stmt(last)?;
        let E::MethodCall(_, a, [], _) = last.kind else {
            return None;
        };
        let E::Ret(Some(empty)) = stmt(empty)?.kind else {
            return None;
        };
        let empty = self.heap_into(empty)?;
        let E::Call(new, []) = empty.kind else {
            return None;
        };
        let ty::FnDef(method, _) = *self.check.expr_ty(new).kind() else {
            return None;
        };
        let E::Ret(Some(single)) = stmt(single)?.kind else {
            return None;
        };
        let vector = self.heap_into(single)?;
        let E::MethodCall(_, opt, [], _) = vector.kind else {
            return None;
        };
        let min = self.heap_into(opt)?;
        let E::MethodCall(_, c, [], _) = min.kind else {
            return None;
        };
        if z.expr.is_some()
            || o.expr.is_some()
            || self.expr_local(a) != Some(source.pat.hir_id)
            || self.expr_local(c) != Some(source.pat.hir_id)
            || !self.iterator_method(last, "last")
            || !self.iterator_method(min, "min")
            || !matches!(new.kind, E::Path(_))
            || !self.inherent_vec_method(method, &["new"])
            || self.program.types.vec_element(self.check.expr_ty(empty)) != Some(item)
            || self.program.types.option_payload(self.check.expr_ty(min)) != Some(item)
            || self.program.types.vec_element(self.check.expr_ty(vector)) != Some(item)
            || !self.collects_option(vector, opt)
        {
            return None;
        }
        let debug = self.heap_replace(callback, heap, limit, item)?;
        Some((|| {
            let ty = self.ty(item)?;
            let id = self.ty(owner)?;
            let input = self.expr(input)?;
            let k = self.expr(count)?;
            self.terminal_contract("BaHeapInput", &[owner, item], HEAP);
            let data = self.unique_local("baHeap".into());
            let iter = self.unique_local("baFeed".into());
            let x = self.unique_local("baItem".into());
            let n = self.unique_local("baSize".into());
            let pos = self.unique_local("baParent".into());
            let old = self.unique_local("baOld".into());
            let guard = if debug {
                format!("assert {data}.len() == {k}")
            } else {
                String::new()
            };
            Ok(format!("{{
    let {data}: Vec<{ty}> = []
    if {k} == 0u64 {{
        match move BaHeapInput.last<{id}>(move {input}) {{ .Some({x}) => BaHeapInput.discard<{id}>(move {x}), .None => () }}
        return move {data}
    }}
    if {k} == 1u64 {{
        match move BaHeapInput.minimum<{id}>(move {input}) {{ .Some({x}) => {data}.push(move {x}), .None => () }}
        return move {data}
    }}
    let {iter} = BaHeapInput.begin<{id}>(move {input}, {k})
    while {data}.len() < {k} {{
        match move BaHeapInput.prefix_next<{id}>(mut {iter}) {{
            .Some({x}) => {data}.push(move {x}),
            .None => break
        }}
    }}
    let {n} = {data}.len()
    let {pos} = {n} / 2u64
    while {pos} > 0u64 {{
        {pos} -= 1u64
        baHeapSift<{ty}, {id}>(mut {data}, {pos}, {n})
    }}
    if {n} == {k} {{
        while true {{
            match move BaHeapInput.tail_next<{id}>(mut {iter}) {{
                .None => break,
                .Some({x}) => {{
                    {guard}
                    if BaHeapInput.greater<{id}>({data}[0], {x}) {{
                        let {old} = std.mem.replace(mut {data}[0], move {x})
                        BaHeapInput.discard<{id}>(move {old})
                        baHeapSift<{ty}, {id}>(mut {data}, 0u64, {n})
                    }} else {{ BaHeapInput.discard<{id}>(move {x}) }}
                }}
            }}
        }}
    }}
    BaHeapInput.finish<{id}>(move {iter})
    while {n} > 1u64 {{
        {n} -= 1u64
        {data}.swap(0u64, {n})
        baHeapSift<{ty}, {id}>(mut {data}, 0u64, {n})
    }}
    move {data}
}}"))
        })())
    }
}
