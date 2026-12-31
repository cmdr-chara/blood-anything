//! Forward ordering operations on collected iterator items. The iterator
//! witness selects the slice algorithm, including how it breaks ties and
//! when it calls a stateful comparator. A local merge sort is insufficient
//! for these callbacks.
use super::*;
use rustc_span::{Symbol, sym};

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn slice_order_statement(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, args, _) = expr.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let method = tcx.item_name(id);
        let (witness, keyed) = match method.as_str() {
            "sort_by" => ("BaSortBy", false),
            "sort_by_key" => ("BaSortByKey", true),
            "sort_by_cached_key" => ("BaSortByCachedKey", true),
            "sort_unstable_by" => ("BaSortUnstableBy", false),
            "sort_unstable_by_key" => ("BaSortUnstableByKey", true),
            "select_nth_unstable_by" => ("BaSelectNthUnstableBy", false),
            _ => return Ok(None),
        };
        // A selection returns three disjoint loans. This path is only
        // reached from a statement, so none of those loans is observed.
        if !self.key.is_original()
            || !self.inherent_slice_method(id, &[method.as_str()])
            || self.expr_local(receiver).is_none()
        {
            return Ok(None);
        }
        let ty::Adt(def, vec_args) = *self.check.expr_ty(receiver).kind() else {
            return Ok(None);
        };
        if !tcx.is_diagnostic_item(sym::Vec, def.did())
            || !self.program.types.global_allocator(vec_args)
        {
            return Ok(None);
        }
        let element = vec_args.type_at(0);
        let ty::Alias(_, alias) = *element.kind() else {
            return Ok(None);
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return Ok(None);
        };
        let owner = alias.args.type_at(0);
        if !tcx.is_diagnostic_item(sym::IteratorItem, def_id)
            || !matches!(owner.kind(), ty::Param(_))
        {
            return Ok(None);
        }
        let (index, callback) = match args {
            [callback] => (None, callback),
            [at, callback] => (Some(at), callback),
            _ => return Ok(None),
        };
        let value = match callback.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, inner) => inner,
            _ => callback,
        };
        let ty::Param(param) = *self.check.expr_ty(value).kind() else {
            return Ok(None);
        };
        let Some(binding) = self.expr_local(value) else {
            return Ok(None);
        };
        if !self.check.expr_adjustments(callback).is_empty()
            || !self.check.expr_adjustments(value).is_empty()
            || !tcx
                .hir_body_owned_by(self.id.expect_local())
                .params
                .iter()
                .any(|p| matches!(p.pat.kind, PatKind::Binding(_, k, _, None) if k == binding))
        {
            return Ok(None);
        }
        let Some(callable) = self.program.functions[&self.key]
            .callables
            .get(&param.index)
        else {
            return Ok(None);
        };
        let mut types = vec![owner.into(), element.into()];
        let item = self.ty(element)?;
        let (params, signature, expected) = if keyed {
            let Some(key) = self
                .check
                .node_args(expr.hir_id)
                .get(1)
                .and_then(|a| a.as_type())
            else {
                return Ok(None);
            };
            if !matches!(key.kind(), ty::Param(_)) {
                return Ok(None);
            }
            types.push(key.into());
            ("A, K", "(A) -> K", format!("({item}) -> {}", self.ty(key)?))
        } else {
            (
                "A",
                "(A, A) -> Ext_std__cmp__Ordering",
                format!("({item}, {item}) -> Ext_std__cmp__Ordering"),
            )
        };
        if callable.text != expected {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Ok(None);
        };
        let (at, argument) = if let Some(index) = index {
            let n = self.unique_local(format!("baNth{}", expr.hir_id.local_id.as_u32()));
            lines.push(format!("let {n}: u64 = {}", self.expr(index)?));
            lines.push(format!("assert ({n} < {place}.len())"));
            ("nth: u64, ", format!("{n}, "))
        } else {
            ("", String::new())
        };
        let source = self.expr(value)?;
        let cursor = self.ty(owner)?;
        let declaration = format!(
            "pub trait {witness}<{params}> {{\n    fn apply(mut values: [A], {at}f: {signature})\n}}"
        );
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(witness.to_string(), declaration);
        self.method_witnesses
            .push((Symbol::intern(witness), tcx.mk_args(&types)));
        lines.push(format!(
            "{witness}.apply<{cursor}>(mut {place}, {argument}{source})"
        ));
        Ok(Some(block(&lines)))
    }
}

fn statement<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    match stmt.kind {
        StmtKind::Expr(e) | StmtKind::Semi(e) => Some(e),
        _ => None,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // A fused cursor can enter the refill loop only after take(limit)
    // filled the buffer. Selection preserves its length, and truncate
    // preserves its capacity. Each push that reaches the limit is followed
    // immediately by another truncation. Thus the original length is a
    // sufficient lower bound for assert_ne!(buf.len(), buf.capacity()).
    // The allocator's actual capacity is never exposed.
    pub(super) fn refill_limit(
        &self,
        head: &Expr<'tcx>,
        len: &Expr<'tcx>,
        capacity: &Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, place, [], _) = capacity.kind else {
            return None;
        };
        let buffer = self.expr_local(place)?;
        let vec = |call: &Expr<'tcx>, name: &str| {
            matches!(call.kind, E::MethodCall(_, v, _, _) if self.expr_local(v)==Some(buffer))
                && self
                    .check
                    .type_dependent_def_id(call.hir_id)
                    .is_some_and(|id| self.inherent_vec_method(id, &[name]))
        };
        if !vec(capacity, "capacity") || !vec(len, "len") {
            return None;
        }
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let at = block.stmts.iter().position(|stmt| matches!(stmt.kind, StmtKind::Let(local)
            if matches!(local.pat.kind,PatKind::Binding(hir::BindingMode::MUT,key,_,None) if key==buffer)))?;
        let [init, check, select, truncate, visit, ..] = &block.stmts[at..] else {
            return None;
        };
        let StmtKind::Let(local) = init.kind else {
            return None;
        };
        let collect = local.init?;
        let E::MethodCall(_, take, [], _) = collect.kind else {
            return None;
        };
        let E::MethodCall(_, borrowed, [limit], _) = take.kind else {
            return None;
        };
        let E::MethodCall(_, iter, [], _) = borrowed.kind else {
            return None;
        };
        let source = self.expr_local(iter)?;
        let visit = statement(visit)?;
        let E::MethodCall(_, rest, [cb], _) = visit.kind else {
            return None;
        };
        if !self.iterator_method(collect, "collect")
            || !self.iterator_method(take, "take")
            || !self.iterator_method(borrowed, "by_ref")
            || !self.iterator_method(visit, "for_each")
            || !crate::types::is_std_iter_fuse(self.tcx, self.check.expr_ty(iter))
            || self.expr_local(rest) != Some(source)
        {
            return None;
        }
        let E::Binary(op, scale, k) = limit.kind else {
            return None;
        };
        let keep = self.expr_local(k)?;
        if op.node != hir::BinOpKind::Mul || self.check.expr_ty(k)!=self.tcx.types.usize
            || !matches!(scale.kind,E::Lit(l) if matches!(l.node,LitKind::Int(n,_) if n.get()>1))
            || !body.params.iter().any(|p| matches!(p.pat.kind, PatKind::Binding(hir::BindingMode::NONE,key,_,None) if key==keep))
        {
            return None;
        }
        let E::If(cond, short, None) = statement(check)?.kind else {
            return None;
        };
        let E::Binary(op, lhs, rhs) = cond.kind else {
            return None;
        };
        if op.node != hir::BinOpKind::Lt
            || !vec(lhs, "len")
            || self.expr_local(rhs) != Some(keep)
            || !definite_divergence(short)
        {
            return None;
        }
        let last = |index: &Expr<'tcx>| {
            matches!(index.kind,E::Binary(op, k, one)
            if op.node==hir::BinOpKind::Sub && self.expr_local(k)==Some(keep)
                && matches!(one.kind,E::Lit(l) if matches!(l.node,LitKind::Int(n,_) if n.get()==1)))
        };
        let shrink = |select: &hir::Stmt<'tcx>, truncate: &hir::Stmt<'tcx>| -> Option<()> {
            let select = statement(select)?;
            let E::MethodCall(_, v, [index, cmp], _) = select.kind else {
                return None;
            };
            let truncate = statement(truncate)?;
            let E::MethodCall(_, _, [n], _) = truncate.kind else {
                return None;
            };
            (self.inherent_slice_method(
                self.check.type_dependent_def_id(select.hir_id)?,
                &["select_nth_unstable_by"],
            ) && self.expr_local(v) == Some(buffer)
                && last(index)
                && self.expr_local_through_refs(cmp).is_some()
                && vec(truncate, "truncate")
                && self.expr_local(n) == Some(keep))
            .then_some(())
        };
        shrink(select, truncate)?;
        let E::Closure(closure) = cb.kind else {
            return None;
        };
        let closure = self.tcx.hir_body(closure.body);
        let [param] = closure.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = param.pat.kind else {
            return None;
        };
        let E::Block(step, None) = closure.value.kind else {
            return None;
        };
        let [guard, assertion, push] = step.stmts else {
            return None;
        };
        let E::Match(subject, _, _) = crate::program::strip_trivial_hir(statement(assertion)?).kind
        else {
            return None;
        };
        if subject.hir_id != head.hir_id {
            return None;
        }
        // The guard can inspect a single element through a shared borrow.
        // No callback can obtain the vector or change its length.
        let (cond, None) = self.closure_guard_return(guard)? else {
            return None;
        };
        let E::Binary(_, call, variant) = cond.kind else {
            return None;
        };
        let E::Call(cmp, [first, second]) = call.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, subscript) = second.kind else {
            return None;
        };
        let E::Index(v, i, _) = subscript.kind else {
            return None;
        };
        if self.expr_local(cmp).is_none()
            || !matches!(first.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, v)
                if self.expr_local(v) == Some(value))
            || self.expr_local(v) != Some(buffer)
            || !last(i)
            || !matches!(variant.kind, E::Path(_))
        {
            return None;
        }
        let push = statement(push)?;
        if !vec(push, "push")
            || !matches!(push.kind,E::MethodCall(_,_,[val],_) if self.expr_local(val) == Some(value))
        {
            return None;
        }
        let E::If(cond, full, None) = step.expr?.kind else {
            return None;
        };
        let E::Binary(op, lhs, rhs) = cond.kind else {
            return None;
        };
        let E::Binary(product, factor, n) = rhs.kind else {
            return None;
        };
        if op.node != hir::BinOpKind::Eq
            || !vec(lhs, "len")
            || product.node != hir::BinOpKind::Mul
            || self.expr_local(n) != Some(keep)
            || !matches!((scale.kind,factor.kind), (E::Lit(a),E::Lit(b)) if a.node==b.node)
        {
            return None;
        }
        let E::Block(restore, None) = full.kind else {
            return None;
        };
        let [partition, trim] = restore.stmts else {
            return None;
        };
        shrink(partition, trim)?;
        restore.expr.is_none().then_some(limit)
    }
}

// An unstable sort of records can permute distinct values having equal keys.
// Keep the original element type in the service so the host can select the
// exact Rust slice implementation. The generated closure reads the field.
impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn unstable_record_key(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Closure(closure) = callback.kind else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let ty::Adt(vec, args) = *self.check.expr_ty(receiver).kind() else {
            return Ok(None);
        };
        if !tcx.is_diagnostic_item(sym::Vec, vec.did())
            || !self.program.types.global_allocator(args)
            || self.expr_local(receiver).is_none()
            || !tcx.closure_captures(closure.def_id).is_empty()
        {
            return Ok(None);
        }
        let element = args.type_at(0);
        let ty::Adt(def, params) = *element.kind() else {
            return Ok(None);
        };
        if !def.did().is_local()
            || !def.is_struct()
            || !params.is_empty()
            || def.has_dtor(tcx)
            || self.program.types.is_partial_view(element)
            || !matches!(self.check.expr_ty_adjusted(receiver).peel_refs().kind(), ty::Slice(inner) if *inner == element)
        {
            return Ok(None);
        }
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
            return Ok(None);
        };
        let result = crate::program::strip_trivial_hir(body.value);
        let (field, reverse) = match result.kind {
            E::Call(fun, [value])
                if let ty::FnDef(ctor, _) = *self.check.expr_ty(fun).kind()
                    && matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
                    && self.reverse_element(self.check.expr_ty(result))
                        == Some(self.check.expr_ty(value)) =>
            {
                (value, true)
            }
            _ => (result, false),
        };
        let E::Field(base, name) = field.kind else {
            return Ok(None);
        };
        let scalar = self.check.expr_ty(field);
        if self.expr_local(base) != Some(binding)
            || self.check.expr_ty(base).peel_refs() != element
            || self.check.expr_ty_adjusted(base).peel_refs() != element
            || !Self::builtin_read(&self.check, base)
            || !self.check.expr_adjustments(field).is_empty()
            || !scalar.is_integral()
            || wide_int(scalar)
            || !def
                .non_enum_variant()
                .fields
                .iter()
                .any(|f| f.name == name.name)
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Ok(None);
        };
        let record = self.ty(element)?;
        if !record.chars().all(|c| c == '_' || c.is_alphanumeric()) {
            return Ok(None);
        }
        let key = self.ty(scalar)?;
        let service = format!("BaUnstableKey_{record}_{key}");
        let column = ident(name.name);
        let declaration = format!(
            "pub service {service} {{\n    fn apply(mut values: [{record}], key: ({record}) -> {key}, reverse: bool);\n}}"
        );
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(service.clone(), declaration);
        self.effects.needs.insert(service.clone());
        lines.push(format!("{service}.apply(mut {place}, {{ (row: {record}) -> {key} => row.{column} }}, {reverse})"));
        Ok(Some(block(&lines)))
    }
}
