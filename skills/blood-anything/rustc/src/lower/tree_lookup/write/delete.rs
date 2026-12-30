//! Reclaim one node from an exclusively owned allocation table. Keep
//! indices stable and make freed rows inaccessible, including to fixup.
use super::*;
use crate::lower::pointer_cursor::local;

impl<'tcx> TreeLookup<'tcx> {
    pub(crate) fn delete_input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [owner, query] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, header, hir::Mutability::Mut) = *owner.kind() else {
            return None;
        };
        let ty::Ref(_, key, hir::Mutability::Not) = *query.kind() else {
            return None;
        };
        if sig.safety().is_unsafe() || !sig.output().is_unit() || !types.default_node_allocator() {
            return None;
        }
        let view = Self::table(types, header)?;
        (key == view.rows.key).then_some(view)
    }

    fn live_rows(&self, owner: &str, row: &str) -> String {
        let nodes = format!("{owner}.0.1");
        let live = format!("{owner}.1");
        let root = format!("{owner}.0.0.{}", self.root);
        let mut guards = Vec::new();
        for field in &self.rows.links {
            let link = format!("{nodes}[{row}].{field}");
            guards.push(format!("assert {link} <= {nodes}.len()"));
            let checks = block(&[
                format!("assert {live}[{row}]"),
                format!("assert {live}[{link} - 1u64]"),
            ]);
            guards.push(format!("if {link} != 0u64 {checks}"));
        }
        [
            format!("assert {live}.len() == {nodes}.len()"),
            format!("assert {root} <= {nodes}.len()"),
            format!("if {root} != 0u64 {{ assert {live}[{root} - 1u64] }}"),
            format!("for {row} in 0u64..{nodes}.len() {}", block(&guards)),
        ]
        .join("\n")
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn tree_delete_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &TreeLookup<'tcx>,
    ) -> Option<String> {
        let [first, second] = body.params else {
            return None;
        };
        let owner = binding(first.pat)?;
        let query = binding(second.pat)?;
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let ([], tail) = last(outer)? else {
            return None;
        };
        if let E::MethodCall(_, arg, [k], _) | E::Call(_, [arg, k]) = tail.kind {
            if matches!(tail.kind,E::Call(fun,_) if !matches!(fun.kind,E::Path(_)))
                || self.expr_local(arg)? != owner
                || self.expr_local(k)? != query
                || ![arg, k]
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
            return (target.tree_delete.as_ref()?.layout == view.layout).then(|| block(&[code]));
        }
        let E::Block(inner, None) = tail.kind else {
            return None;
        };
        let ([init, start, scan, miss, left, right, tag, splice, release], repair) = last(inner)?
        else {
            return None;
        };
        let (parent, null) = local(init)?;
        let (cursor, root) = local(start)?;
        let name = &self.program.functions[&self.key].params[0].0;
        let table = format!("{name}.0");
        let edit = Update {
            view,
            table: &table,
            owner,
            loop_id: None,
        };
        if !self.direct_null_mut(null) || self.check.expr_ty(null) != view.rows.pointer {
            return None;
        }
        let entry = self.tree_link_place(&edit, root)?;
        let row = self.unique_local("baIndex".into());
        let at = self.local_name(cursor);
        let saved = self.local_name(parent);
        self.bindings.insert(cursor, at.clone());
        self.bindings.insert(parent, saved.clone());
        let walk = self.pointer_loop(statement(scan)?, cursor, view.rows.pointer)?;
        let ([], step) = last(walk)? else {
            return None;
        };
        let next = self.delete_step(&edit, cursor, query, parent, step, statement(scan)?.hir_id)?;
        let E::If(test, ret, None) = statement(miss)?.kind else {
            return None;
        };
        self.raw_null_test(strip(test), cursor, view.rows.pointer)?;
        let E::Block(exit, None) = ret.kind else {
            return None;
        };
        let ([], ret) = last(exit)? else {
            return None;
        };
        if !matches!(ret.kind, E::Ret(None)) {
            return None;
        }
        let guards = view.live_rows(name, &row);
        let mut lines = vec![
            guards.clone(),
            format!("let {saved} = 0u64"),
            format!("let {at} = {entry}"),
            format!("while {at} != 0u64 {}", block(&[format!("{at} = {next}")])),
            format!("if {at} == 0u64 {{ return }}"),
        ];
        for stmt in [left, right, tag, splice] {
            self.tree_write_statement(&edit, stmt, &mut lines)?;
        }
        self.prove_tree_release(view, statement(release)?, cursor)?;
        lines.push(format!("assert {name}.1[{at} - 1u64]"));
        lines.push(format!("{name}.1[{at} - 1u64] = false"));
        for field in &view.rows.links {
            lines.push(format!("{table}.1[{at} - 1u64].{field} = 0u64"));
        }
        lines.push(guards);
        // After release only a tag test and a direct fixup on a live
        // pointer may follow. No saved pointer can read the freed row.
        let E::If(condition, yes, None) = repair.kind else {
            return None;
        };
        let E::Match(subject, _, _) = strip(condition).kind else {
            return None;
        };
        self.expr_local(subject)?;
        let cond = self.tree_link_test(&edit, strip(condition))?;
        let E::Block(branch, None) = yes.kind else {
            return None;
        };
        let ([], call) = last(branch)? else {
            return None;
        };
        let E::Call(_, [_, arg]) = call.kind else {
            return None;
        };
        if self.expr_local(arg)? != parent {
            return None;
        }
        let idx = self.tree_pointer(&edit, arg)?;
        let fixup = self.delete_helper(&edit, call)?;
        lines.push(format!(
            "if {cond} {}",
            block(&[
                format!("if {idx} != 0u64 {{ assert {name}.1[{idx} - 1u64] }}"),
                fixup
            ])
        ));
        Some(block(&lines))
    }

    fn prove_tree_release(
        &self,
        view: &TreeLookup<'tcx>,
        release: &Expr<'tcx>,
        cursor: hir::HirId,
    ) -> Option<()> {
        let E::Call(drop, [allocation]) = release.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(drop).kind() else {
            return None;
        };
        let E::Call(fun, [raw]) = allocation.kind else {
            return None;
        };
        let ty::Adt(def, args) = *self.check.expr_ty(allocation).kind() else {
            return None;
        };
        self.box_operation(fun, def, "from_raw")?;
        (matches!(drop.kind, E::Path(_))
            && !id.is_local()
            && self.tcx.is_diagnostic_item(sym::mem_drop, id)
            && self.program.types.global_allocator(args)
            && Ty::new_mut_ptr(self.tcx, args.type_at(0)) == view.rows.pointer
            && self.expr_local(raw)? == cursor
            && self.check.expr_adjustments(raw).is_empty()
            && self.check.expr_adjustments(allocation).is_empty())
        .then_some(())
    }

    pub(super) fn delete_helper(
        &mut self,
        edit: &Update<'_, 'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let E::Call(fun, [owner, pointers @ ..]) = expr.kind else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || self.expr_local(owner)? != edit.owner
            || !builtin_reborrow(self.check.expr_adjustments(owner))
        {
            return None;
        }
        for pointer in pointers {
            self.tree_pointer(edit, pointer)?;
        }
        self.expr_substitutions
            .insert(owner.hir_id, edit.table.to_string());
        let count = self.calls.len();
        let call = self.expr(expr).ok()?;
        let [edge] = &self.calls[count..] else {
            return None;
        };
        let target = self.program.functions.get(&edge.target)?;
        (target.tree_write.as_ref()?.layout == edit.view.layout).then_some(call)
    }

    fn delete_step(
        &mut self,
        edit: &Update<'_, 'tcx>,
        cursor: hir::HirId,
        query: hir::HirId,
        parent: hir::HirId,
        step: &'tcx Expr<'tcx>,
        loop_id: hir::HirId,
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
        let method = self.check.type_dependent_def_id(compare.hir_id)?;
        if self.expr_local(place)? != cursor
            || self.expr_local(arg)? != query
            || !builtin_reborrow(self.check.expr_adjustments(arg))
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
            let branch = match arm.body.kind {
                E::Break(dest, None) if dest.target_id.ok()? == loop_id => "break".into(),
                E::Block(body, None) => {
                    let ([save], next) = last(body)? else {
                        return None;
                    };
                    let E::Assign(dst, src, _) = statement(save)?.kind else {
                        return None;
                    };
                    if self.expr_local(dst)? != parent || self.expr_local(src)? != cursor {
                        return None;
                    }
                    block(&[
                        self.tree_write_expr(edit, statement(save)?)?,
                        self.tree_link_place(edit, next)?,
                    ])
                }
                _ => return None,
            };
            self.expr_substitutions.insert(arm.body.hir_id, branch);
        }
        self.expr(switch).ok()
    }
}
