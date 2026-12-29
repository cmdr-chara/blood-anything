//! Search before allocating. A Box leaked directly into the table has a
//! fresh identity, the next 1-based index. Existing indices survive growth.
use super::*;
use crate::lower::pointer_cursor::local;

impl<'tcx> TreeLookup<'tcx> {
    pub(crate) fn insert_input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [owner, key, value] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, header, hir::Mutability::Mut) = *owner.kind() else {
            return None;
        };
        if sig.safety().is_unsafe() || !sig.output().is_unit() {
            return None;
        }
        let view = Self::table(types, header)?;
        if !types.default_node_allocator() {
            return None;
        }
        (*key == view.rows.key && *value == view.rows.value).then_some(view)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn tree_insert_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &TreeLookup<'tcx>,
    ) -> Option<String> {
        let [first, second, third] = body.params else {
            return None;
        };
        let owner = binding(first.pat)?;
        let key = binding(second.pat)?;
        let value = binding(third.pat)?;
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let ([], tail) = last(outer)? else {
            return None;
        };
        if let E::MethodCall(_, arg, [k, v], _) | E::Call(_, [arg, k, v]) = tail.kind {
            if matches!(tail.kind, E::Call(fun, _) if !matches!(fun.kind, E::Path(_)))
                || self.expr_local(arg)? != owner
                || self.expr_local(k)? != key
                || self.expr_local(v)? != value
                || ![arg, k, v]
                    .iter()
                    .all(|e| builtin_reborrow(self.check.expr_adjustments(e)))
            {
                return None;
            }
            let code = self.expr(tail).ok()?;
            let [edge] = self.calls.as_slice() else {
                return None;
            };
            let target = self.program.functions.get(&edge.target)?;
            return (target.tree_insert.as_ref()?.layout == view.layout).then(|| block(&[code]));
        }
        let E::Block(inner, None) = tail.kind else {
            return None;
        };
        let ([parent_slot, cursor_slot, scan, alloc, attach, backlink], balance) = last(inner)?
        else {
            return None;
        };
        let (parent, null) = local(parent_slot)?;
        let (cursor, root) = local(cursor_slot)?;
        let table = &self.program.functions[&self.key].params[0].0;
        let edit = Update {
            view,
            table,
            owner,
            loop_id: None,
        };
        if !self.direct_null_mut(null) || self.check.expr_ty(null) != view.rows.pointer {
            return None;
        }
        let E::Field(base, _) = root.kind else {
            return None;
        };
        if self.expr_local(base)? != owner {
            return None;
        }
        let entry = self.tree_link_place(&edit, root)?;
        let nodes = format!("{table}.1");
        let row = self.unique_local("baIndex".into());
        let at = self.local_name(cursor);
        let saved = self.local_name(parent);
        self.bindings.insert(cursor, at.clone());
        self.bindings.insert(parent, saved.clone());
        let walk = self.pointer_loop(statement(scan)?, cursor, view.rows.pointer)?;
        let ([remember], step) = last(walk)? else {
            return None;
        };
        let E::Assign(place, source, _) = statement(remember)?.kind else {
            return None;
        };
        if self.expr_local(place)? != parent || self.expr_local(source)? != cursor {
            return None;
        }
        let next = self.tree_insert_step(&edit, cursor, key, value, step)?;
        let E::Assign(place, allocation, _) = statement(alloc)?.kind else {
            return None;
        };
        if self.expr_local(place)? != cursor {
            return None;
        }
        let fresh = self.tree_box(view, allocation, key, value)?;
        let links = self.tree_write_expr(&edit, statement(attach)?)?;
        let back = self.tree_write_expr(&edit, statement(backlink)?)?;
        let repair = self.tree_write_expr(&edit, balance)?;
        Some(block(&[
            format!("let {saved} = 0u64"),
            format!("let {at} = {entry}"),
            format!("assert {at} <= {nodes}.len()"),
            view.rows.validate(&nodes, &row),
            format!(
                "while {at} != 0u64 {}",
                block(&[format!("{saved} = {at}"), format!("{at} = {next}")])
            ),
            format!("{nodes}.push({fresh})"),
            format!("{at} = {nodes}.len()"),
            links,
            back,
            repair,
        ]))
    }

    pub(super) fn tree_key_less(
        &self,
        edit: &Update<'_, 'tcx>,
        test: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let E::Binary(op, left, right) = test.kind else {
            return None;
        };
        if self.program.functions[&self.key].tree_insert.is_none()
            || op.node != hir::BinOpKind::Lt
            || !self.blood_ordered(edit.view.rows.key)
        {
            return None;
        }
        let lhs = self.tree_data(edit, left, edit.view.rows.key)?;
        let rhs = self.tree_data(edit, right, edit.view.rows.key)?;
        Some(format!("{lhs} < {rhs}"))
    }

    fn tree_insert_step(
        &mut self,
        edit: &Update<'_, 'tcx>,
        cursor: hir::HirId,
        key: hir::HirId,
        value: hir::HirId,
        step: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let E::Assign(place, switch, _) = step.kind else {
            return None;
        };
        let E::Match(compare, arms, MatchSource::Normal) = switch.kind else {
            return None;
        };
        let E::MethodCall(_, field, [arg], _) = compare.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, query) = arg.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(compare.hir_id)?;
        if self.expr_local(place)? != cursor
            || self.expr_local(query)? != key
            || !self
                .tcx
                .is_diagnostic_item(sym::Ord, self.tcx.trait_of_assoc(method)?)
            || self.tcx.item_name(method).as_str() != "cmp"
            || !self.blood_ordered(edit.view.rows.key)
            || arms.len() != 3
        {
            return None;
        }
        let lhs = self.tree_data(edit, field, edit.view.rows.key)?;
        self.expr_substitutions.insert(field.hir_id, lhs);
        for arm in arms {
            if arm.guard.is_some() || !matches!(arm.pat.kind, PatKind::Expr(_)) {
                return None;
            }
            let branch = if let E::Block(exit, None) = arm.body.kind {
                let ([replace], ret) = last(exit)? else {
                    return None;
                };
                let E::Assign(place, val, _) = statement(replace)?.kind else {
                    return None;
                };
                if self.expr_local(val)? != value || !matches!(ret.kind, E::Ret(None)) {
                    return None;
                }
                let dest = self.tree_data(edit, place, edit.view.rows.value)?;
                let rhs = self.bindings.get(&value)?;
                block(&[format!("{dest} = {rhs}"), "return".into()])
            } else {
                self.tree_link_place(edit, arm.body)?
            };
            self.expr_substitutions.insert(arm.body.hir_id, branch);
        }
        self.expr(switch).ok()
    }

    fn tree_box(
        &mut self,
        view: &TreeLookup<'tcx>,
        allocation: &'tcx Expr<'tcx>,
        key: hir::HirId,
        value: hir::HirId,
    ) -> Option<String> {
        let E::Call(leak, [boxed]) = allocation.kind else {
            return None;
        };
        let E::Call(allocate, [node]) = boxed.kind else {
            return None;
        };
        let E::Call(make, [k, v]) = node.kind else {
            return None;
        };
        let ty::Adt(def, args) = *self.check.expr_ty(boxed).kind() else {
            return None;
        };
        let ty::RawPtr(target, _) = *view.rows.pointer.kind() else {
            return None;
        };
        if !def.is_box()
            || !self.program.types.global_allocator(args)
            || args.type_at(0) != target
            || self.check.expr_ty(allocation) != view.rows.pointer
            || self.check.expr_ty(node) != target
            || self.expr_local(k)? != key
            || self.expr_local(v)? != value
            || !matches!(make.kind, E::Path(_))
            || ![allocation, boxed, node, k, v]
                .iter()
                .all(|arg| self.check.expr_adjustments(arg).is_empty())
        {
            return None;
        }
        self.box_operation(leak, def, "into_raw")?;
        self.box_operation(allocate, def, "new")?;
        // Temporarily admit this exact call as the consumer of an initial
        // record. Its normal body proof rejects non-null initial links.
        self.tree_constructor = Some(node.hir_id);
        let count = self.calls.len();
        let result = self.expr(node);
        self.tree_constructor = None;
        let [edge] = &self.calls[count..] else {
            return None;
        };
        self.program
            .functions
            .get(&edge.target)?
            .variant_output
            .as_ref()?;
        result.ok()
    }
}
