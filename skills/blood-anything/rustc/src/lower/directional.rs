//! Scope a skipped, direction-selecting exact chunk iterator to one local.
//! Row places are offsets into its fixed backing storage. Polling again
//! does not invalidate a previous row, even when the new row is empty.
use super::*;

#[derive(Default)]
pub(super) struct Cursors {
    pub(super) factory: Option<hir::HirId>,
    pub(super) rows: HashSet<hir::HirId>,
    pub(super) parts: HashSet<hir::HirId>,
    row_bindings: HashSet<hir::HirId>,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn bind_directed_cursor(
        &mut self,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        if let Some(code) = self.directed_parts(init)? {
            self.directed.parts.insert(key);
            lines.push(format!("let {} = {code}", self.local_name(key)));
            return Ok(true);
        }
        let E::MethodCall(_, factory, [count], _) = init.kind else {
            return Ok(false);
        };
        if !self.iterator_method(init, "skip") {
            return Ok(false);
        }
        let target = match factory.kind {
            E::MethodCall(..) => self.check.type_dependent_def_id(factory.hir_id),
            E::Call(fun, _) => match *self.check.expr_ty(fun).kind() {
                ty::FnDef(id, _) => Some(id),
                _ => None,
            },
            _ => None,
        };
        let Some(f) = target
            .and_then(|id| self.program.functions.get(&Key::original(id)))
            .filter(|f| !f.chunk_builders.is_empty())
        else {
            return Ok(false);
        };
        // Skip may call nth/advance_by. Require the exact next implementation
        // and no custom methods (including skip, nth, fold and try_fold).
        let cursor = self.check.expr_ty(factory);
        let next = self
            .tcx
            .lang_items()
            .get(crate::LangItem::IteratorNext)
            .ok_or("Iterator::next")?;
        let (step, _) = self.resolved(next, self.tcx.mk_args(&[cursor.into()]));
        let implementation = self
            .tcx
            .impl_of_assoc(step)
            .ok_or("directional iterator impl")?;
        if self.check.node_args(init.hir_id).type_at(0) != cursor
            || !self.check.expr_adjustments(factory).is_empty()
            || self.tcx.impl_item_implementor_ids(implementation).len() != 2
            || !self
                .program
                .functions
                .get(&Key::original(step))
                .is_some_and(|item| {
                    item.row_body.as_ref().is_some_and(|row| row.lends)
                        && item.params[0].1 == f.output
                })
        {
            return Err("unproven directional iterator step".into());
        }
        let place = self.local_name(key);
        self.directed.factory = Some(factory.hir_id);
        let constructor = self.expr(factory);
        self.directed.factory = None;
        lines.push(format!("let {place} = {}", constructor?));
        let skip = self.unique_local("baSkip".into());
        lines.push(format!("let {skip}: u64 = {}", self.expr(count)?));
        // No visible work happens on a discarded row. An oversized skip
        // stays exhausted; never add one to it or scale it by the stride.
        lines.push(format!("{place}.taken = {skip}"));
        self.directed.rows.insert(key);
        Ok(true)
    }

    pub(super) fn directed_next(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
        loop_id: Option<(hir::HirId, bool)>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, receiver, [], _) = local.init.kind else {
            return Ok(None);
        };
        let Some(root) = self
            .expr_local(receiver)
            .filter(|id| self.directed.rows.contains(id))
        else {
            return Ok(None);
        };
        if !self.iterator_method(local.init, "next")
            || self.check.node_args(local.init.hir_id).type_at(0) != self.check.expr_ty(receiver)
        {
            return Err("unsupported directional poll".into());
        }
        let key = self
            .some_binding(local.pat)
            .ok_or("directional row binding")?;
        let place = self.local_name(root);
        let at = self.unique_local(format!("baRowIndex{}", key.local_id.as_u32()));
        let count = format!("({place}.data.len() / {place}.width)");
        let chunk = MutableSliceChunk {
            source: format!("{place}.data"),
            width: format!("{place}.width"),
            at: at.clone(),
            window: None,
        };
        self.directed.row_bindings.insert(key);
        self.mutable_slice_chunks.insert(key, chunk);
        let body = if let Some((id, label)) = loop_id {
            self.loop_body(id, label, yes)
        } else {
            self.expr(yes)
        };
        self.mutable_slice_chunks.remove(&key);
        self.directed.row_bindings.remove(&key);
        let take = block(&[
            format!(
                "let {at} = if {place}.reverse {{ {count} - 1 - {place}.taken }} else {{ {place}.taken }}"
            ),
            format!("{place}.taken += 1"),
            body?,
        ]);
        let op = if loop_id.is_some() { "while" } else { "if" };
        let mut code = format!("{op} {place}.taken < {count} {take}");
        if let Some(no) = no {
            code.push_str(&format!(" else {}", self.expr(no)?));
        }
        Ok(Some(code))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn directed_parts(&mut self, init: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let Some((base, size, _)) = self.direct_mutable_exact_chunks_parts(init) else {
            return Ok(None);
        };
        if !self
            .expr_local(base)
            .is_some_and(|id| self.directed.row_bindings.contains(&id))
        {
            return Ok(None);
        }
        let chunk = self
            .mutable_slice_chunk(base)
            .ok_or("directional row")?
            .exact_window();
        let data = format!("{}[{}..{}]", chunk.base, chunk.start, chunk.end);
        let width = self.unique_local(format!("baWidth{}", init.hir_id.local_id.as_u32()));
        let cursor = self.ty(self.check.expr_ty(init))?;
        self.helper("baChunkMut");
        Ok(Some(block(&[
            format!("let {width}: u64 = {}", self.expr(size)?),
            format!("assert {width} != 0"),
            format!("{cursor} {{ data: baChunkMut(mut {data}), width: {width}, front: 0 }}"),
        ])))
    }

    pub(super) fn directed_operation(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if self.directed.rows.is_empty() {
            return Ok(None);
        }
        if let E::Assign(lhs, rhs, _) = expr.kind
            && let Some(id) = self
                .expr_local(lhs)
                .filter(|k| self.directed.parts.contains(k))
        {
            let code = self
                .directed_parts(rhs)?
                .ok_or("unproven chunk replacement")?;
            return Ok(Some(format!("{} = {code}", self.local_name(id))));
        }
        let E::MethodCall(_, receiver, [arg], _) = expr.kind else {
            return Ok(None);
        };
        let mut setup = Vec::new();
        let mut limit = None;
        let base = if let E::MethodCall(_, borrow, [amount], _) = receiver.kind
            && self.iterator_method(receiver, "take")
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cursor) = borrow.kind
            && self
                .expr_local(cursor)
                .is_some_and(|id| self.directed.parts.contains(&id))
        {
            limit = Some(amount);
            cursor
        } else {
            receiver
        };
        let Some(root) = self.expr_local(base) else {
            return Ok(None);
        };
        let rows = self.directed.rows.contains(&root);
        if !rows && !self.directed.parts.contains(&root) {
            return Ok(None);
        }
        let place = self.local_name(root);
        let count = format!("({place}.data.len() / {place}.width)");
        let end = if rows {
            count
        } else {
            format!("({count} - {place}.back)")
        };
        let offset = if rows { "taken" } else { "front" };
        let position = format!("{place}.{offset}");
        let serial = expr.hir_id.local_id.as_u32();
        if self.iterator_method(expr, "nth")
            && !rows
            && limit.is_none()
            && matches!(self.tcx.parent_hir_node(expr.hir_id), hir::Node::Stmt(stmt) if matches!(stmt.kind, StmtKind::Semi(_)))
        {
            // Discarding nth still consumes its element. Saturate before
            // adding one so usize::MAX cannot overflow.
            let n = self.unique_local(format!("baDiscard{serial}"));
            return Ok(Some(block(&[
                format!("let {n}: u64 = {}", self.expr(arg)?),
                format!(
                    "{position} = if {n} >= {end} - {position} {{ {end} }} else {{ {position} + {n} + 1 }}"
                ),
            ])));
        }
        if !self.iterator_method(expr, "for_each") {
            return Ok(None);
        }
        let E::Closure(closure) = arg.kind else {
            return Err("scoped chunk callback".into());
        };
        let [param] = self.tcx.hir_body(closure.body).params else {
            return Err("chunk callback arity".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
            return Err("chunk callback binding".into());
        };
        let mut steps = Vec::new();
        if let Some(amount) = limit {
            let left = self.unique_local(format!("baLeft{serial}"));
            setup.push(format!("let {left}: u64 = {}", self.expr(amount)?));
            steps.push(format!("if {left} == 0 {{ break }}"));
            steps.push(format!("{left} -= 1"));
        }
        let at = self.unique_local(format!("baIndex{serial}"));
        let index = if rows {
            format!("if {place}.reverse {{ {end} - 1 - {position} }} else {{ {position} }}")
        } else {
            position.clone()
        };
        steps.push(format!("let {at} = {index}"));
        steps.push(format!("{position} += 1"));
        self.mutable_slice_chunks.insert(
            key,
            MutableSliceChunk {
                source: format!("{place}.data"),
                width: format!("{place}.width"),
                at: at.clone(),
                window: None,
            },
        );
        let body = self.inline_iterator_closure(closure, [(param.pat, at.as_str())], &mut setup);
        self.mutable_slice_chunks.remove(&key);
        steps.push(body?);
        setup.push(format!("while {position} < {end} {}", block(&steps)));
        Ok(Some(block(&setup)))
    }
}
