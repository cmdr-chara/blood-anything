//! In-place rewiring within a caller-owned node table. Address equality
//! becomes index equality, including aliases. A pointer local is a saved
//! index, never a borrowed row, so later writes cannot change its value.
//! Rewiring changes only raw links and fieldless Copy tags. The insertion
//! proof separately handles a fresh allocation and duplicate replacement.
use super::*;
mod delete;
mod insert;
use crate::lower::pointer_cursor::statement;

impl<'tcx> TreeLookup<'tcx> {
    pub(crate) fn write_input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [tree, pointers @ ..] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, header, hir::Mutability::Mut) = *tree.kind() else {
            return None;
        };
        if !sig.safety().is_unsafe() || !sig.output().is_unit() || pointers.is_empty() {
            return None;
        }
        let view = Self::table(types, header)?;
        pointers
            .iter()
            .all(|p| *p == view.rows.pointer)
            .then_some(view)
    }
}

struct Update<'a, 'tcx> {
    view: &'a TreeLookup<'tcx>,
    owner: hir::HirId,
    table: &'a str,
    loop_id: Option<hir::HirId>,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn tree_write_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &TreeLookup<'tcx>,
    ) -> Option<String> {
        let function = &self.program.functions[&self.key];
        let table = &function.params[0].0;
        let edit = Update {
            view,
            owner: binding(body.params[0].pat)?,
            table,
            loop_id: None,
        };
        let E::Block(steps, None) = body.value.kind else {
            return None;
        };
        if let Some(([], tail)) = last(steps)
            && let E::Call(fun, args) = tail.kind
            && matches!(fun.kind, E::Path(_))
            && args.len() == body.params.len()
            && args.iter().zip(body.params).all(|(arg, param)| {
                self.expr_local(arg) == binding(param.pat)
                    && builtin_reborrow(self.check.expr_adjustments(arg))
            })
        {
            let code = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let callee = self.program.functions.get(&call.target)?;
            return (callee.tree_write.as_ref()?.layout == view.layout).then(|| block(&[code]));
        }
        let nodes = format!("{table}.1");
        let row = self.unique_local("baIndex".into());
        let mut lines = vec![
            format!("assert {table}.0.{} <= {nodes}.len()", view.root),
            view.rows.validate(&nodes, &row),
        ];
        for (name, _) in &function.params[1..] {
            lines.push(format!("assert {name} <= {nodes}.len()"));
        }
        // Rebinding a by-value raw pointer must not change its caller.
        for (param, (name, _)) in body.params.iter().zip(&function.params).skip(1) {
            if let PatKind::Binding(hir::BindingMode::MUT, id, _, None) = param.pat.kind {
                let local = self.local_name(id);
                lines.push(format!("let {local} = {name}"));
                self.bindings.insert(id, local);
            }
        }
        self.tree_write_steps(&edit, steps, &mut lines)?;
        Some(block(&lines))
    }

    fn tree_write_steps(
        &mut self,
        edit: &Update<'_, 'tcx>,
        steps: &'tcx hir::Block<'tcx>,
        lines: &mut Vec<String>,
    ) -> Option<()> {
        for stmt in steps.stmts {
            self.tree_write_statement(edit, stmt, lines)?;
        }
        if let Some(tail) = steps.expr {
            lines.push(self.tree_write_expr(edit, tail)?);
        }
        Some(())
    }

    fn tree_write_statement(
        &mut self,
        edit: &Update<'_, 'tcx>,
        stmt: &'tcx hir::Stmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Option<()> {
        if let StmtKind::Let(var) = stmt.kind {
            let id = binding(var.pat)?;
            if var.els.is_some() {
                return None;
            }
            if self.check.pat_ty(var.pat) != edit.view.rows.pointer {
                if self.program.functions[&self.key].tree_delete.is_none() || var.init.is_some() {
                    return None;
                }
                // Rust requires a write before the first read of this tag.
                let ty = self.check.pat_ty(var.pat);
                let def = self.tree_tag_type(ty)?;
                let first = def.variants().iter().next()?;
                let name = self.local_name(id);
                lines.push(format!(
                    "let {name} = {}.{}",
                    self.ty(ty).ok()?,
                    ident(first.name)
                ));
                self.bindings.insert(id, name);
                return Some(());
            }
            // Rust checks definite initialization on every path. Blood
            // requires an initializer even for a write-before-read slot.
            let value = match var.init {
                None => "0u64".into(),
                Some(load) if self.direct_null_mut(load) => "0u64".into(),
                Some(load) => self.tree_link_place(edit, load)?,
            };
            let name = self.local_name(id);
            lines.push(format!("let {name} = {value}"));
            self.bindings.insert(id, name);
        } else {
            lines.push(self.tree_write_expr(edit, statement(stmt)?)?);
        }
        Some(())
    }

    fn tree_write_expr(
        &mut self,
        edit: &Update<'_, 'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        match expr.kind {
            E::Block(steps, None) => {
                let mut lines = Vec::new();
                self.tree_write_steps(edit, steps, &mut lines)?;
                Some(block(&lines))
            }
            E::Loop(body, None, LoopSource::While, _)
                if edit.loop_id.is_none()
                    && self.program.functions[&self.key].tree_delete.is_some() =>
            {
                let ([], test) = last(body)? else {
                    return None;
                };
                let E::If(condition, yes, _) = test.kind else {
                    return None;
                };
                let condition = self.tree_link_test(edit, strip(condition))?;
                Some(format!(
                    "while {condition} {}",
                    self.tree_write_expr(edit, yes)?
                ))
            }
            E::Call(_, _) if self.program.functions[&self.key].tree_delete.is_some() => {
                self.delete_helper(edit, expr)
            }
            E::Loop(body, None, LoopSource::Loop, _) if edit.loop_id.is_none() => {
                let nested = Update {
                    loop_id: Some(expr.hir_id),
                    ..*edit
                };
                let mut lines = Vec::new();
                self.tree_write_steps(&nested, body, &mut lines)?;
                Some(format!("loop {}", block(&lines)))
            }
            E::Break(dest, None) if dest.target_id.ok()? == edit.loop_id? => Some("break".into()),
            E::Continue(dest) if dest.target_id.ok()? == edit.loop_id? => Some("continue".into()),
            E::Call(fun, [owner, pointer])
                if (edit.loop_id.is_some()
                    || self.program.functions[&self.key].tree_insert.is_some())
                    && matches!(fun.kind, E::Path(_))
                    && self.expr_local(owner)? == edit.owner
                    && builtin_reborrow(self.check.expr_adjustments(owner)) =>
            {
                self.tree_pointer(edit, pointer)?;
                let count = self.calls.len();
                let call = self.expr(expr).ok()?;
                let [edge] = &self.calls[count..] else {
                    return None;
                };
                let target = self.program.functions.get(&edge.target)?;
                (target.tree_write.as_ref()?.layout == edit.view.layout).then_some(call)
            }
            E::Assign(place, value, _) => {
                if let Some(target) = self.tree_pointer(edit, place) {
                    let source = self
                        .tree_pointer(edit, value)
                        .or_else(|| self.tree_link_place(edit, value))?;
                    return Some(format!("{target} = {source}"));
                }
                if let Some((target, def)) = self.tree_tag(edit, place) {
                    let source = self.tree_tag_value(edit, def, value)?;
                    return Some(format!("{target} = {source}"));
                }
                let pointer = self.tree_pointer(edit, value)?;
                let target = self.tree_link_place(edit, place)?;
                Some(format!("{target} = {pointer}"))
            }
            E::If(test, yes, no) => {
                let condition = self
                    .tree_link_test(edit, strip(test))
                    .or_else(|| self.tree_key_less(edit, strip(test)))?;
                let branch = self.tree_write_expr(edit, yes)?;
                let mut code = format!("if {condition} {branch}");
                if let Some(no) = no {
                    code.push_str(&format!(" else {}", self.tree_write_expr(edit, no)?));
                }
                Some(code)
            }
            _ => None,
        }
    }

    fn tree_pointer(&self, edit: &Update<'_, 'tcx>, expr: &Expr<'tcx>) -> Option<String> {
        let id = self.expr_local(expr)?;
        (self.check.expr_ty(expr) == edit.view.rows.pointer
            && builtin_reborrow(self.check.expr_adjustments(expr)))
        .then_some(())?;
        self.bindings.get(&id).cloned()
    }

    fn tree_link_place(&self, edit: &Update<'_, 'tcx>, expr: &'tcx Expr<'tcx>) -> Option<String> {
        let E::Field(base, field) = expr.kind else {
            return None;
        };
        let table = edit.table;
        let name = ident(field.name);
        if self.expr_local(base) == Some(edit.owner)
            && name == edit.view.root
            && builtin_reborrow(self.check.expr_adjustments(base))
        {
            return Some(format!("{table}.0.{name}"));
        }
        let E::Unary(UnOp::Deref, pointer) = base.kind else {
            return None;
        };
        let index = self.tree_pointer(edit, pointer)?;
        let field = self.tree_field(expr, self.expr_local(pointer)?, edit.view.rows.pointer)?;
        // A null dereference traps on the checked subtraction. Entry
        // validation and the restricted assignments maintain upper bounds.
        edit.view
            .rows
            .links
            .contains(&field)
            .then(|| format!("{table}.1[{index} - 1u64].{field}"))
    }

    // Only C-like Copy enums can be read or overwritten without moving
    // payloads, running destructors or calling user comparison code.
    fn tree_tag(
        &self,
        edit: &Update<'_, 'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(String, ty::AdtDef<'tcx>)> {
        let tag = self.check.expr_ty(expr);
        let def = self.tree_tag_type(tag)?;
        if self.program.functions[&self.key].tree_delete.is_some()
            && let Some(id) = self.expr_local(expr)
        {
            return Some((self.bindings.get(&id)?.clone(), def));
        }
        Some((self.tree_data(edit, expr, tag)?, def))
    }

    fn tree_tag_type(&self, tag: Ty<'tcx>) -> Option<ty::AdtDef<'tcx>> {
        let ty::Adt(def, args) = *tag.kind() else {
            return None;
        };
        if !def.is_enum()
            || !def.did().is_local()
            || !args.is_empty()
            || !def.variants().iter().all(|v| v.fields.is_empty())
            || !self.program.types.is_copy(tag)
        {
            return None;
        }
        Some(def)
    }

    fn tree_data(
        &self,
        edit: &Update<'_, 'tcx>,
        value: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
    ) -> Option<String> {
        let E::Field(base, _) = value.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, pointer) = base.kind else {
            return None;
        };
        if self.program.functions[&self.key].tree_delete.is_some()
            && matches!(pointer.kind, E::Field(..))
        {
            let index = self.tree_link_place(edit, pointer)?;
            let E::Field(_, field) = value.kind else {
                return None;
            };
            if self.check.expr_ty(value) != ty || !self.check.expr_adjustments(base).is_empty() {
                return None;
            }
            return Some(format!(
                "{}.1[{index} - 1u64].{}",
                edit.table,
                ident(field.name)
            ));
        }
        let index = self.tree_pointer(edit, pointer)?;
        let field = self.tree_field(value, self.expr_local(pointer)?, ty)?;
        Some(format!("{}.1[{index} - 1u64].{field}", edit.table))
    }

    fn tree_tag_value(
        &self,
        edit: &Update<'_, 'tcx>,
        def: ty::AdtDef<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        if let Some((row, other)) = self.tree_tag(edit, value) {
            return (def == other).then_some(row);
        }
        let E::Path(ref path) = value.kind else {
            return None;
        };
        let id = self.check.qpath_res(path, value.hir_id).opt_def_id()?;
        let variant = def
            .variants()
            .iter()
            .find(|v| v.ctor.is_some_and(|(_, ctor)| ctor == id))?;
        Some(format!(
            "{}.{}",
            self.ty(self.check.expr_ty(value)).ok()?,
            ident(variant.name)
        ))
    }

    fn tree_link_test(&self, edit: &Update<'_, 'tcx>, test: &'tcx Expr<'tcx>) -> Option<String> {
        if let E::Match(subject, [yes, no], hir::MatchSource::Normal) = test.kind {
            let (place, def) = self.tree_tag(edit, subject)?;
            let (index, true) = self.enum_pattern_variant(yes.pat, def)? else {
                return None;
            };
            if yes.guard.is_some()
                || no.guard.is_some()
                || !matches!(no.pat.kind, PatKind::Wild)
                || literal_condition(yes.body) != Some(true)
                || literal_condition(no.body) != Some(false)
            {
                return None;
            }
            return Some(format!("{place} is .{}", ident(def.variant(index).name)));
        }
        if let E::Binary(op, left, right) = test.kind {
            if op.node == hir::BinOpKind::And {
                let lhs = self.tree_link_test(edit, left)?;
                let rhs = self.tree_link_test(edit, right)?;
                return Some(format!("({lhs}) && ({rhs})"));
            }
            if op.node != hir::BinOpKind::Eq {
                return None;
            }
            let lhs = self
                .tree_pointer(edit, left)
                .or_else(|| self.tree_link_place(edit, left))?;
            let rhs = self.tree_pointer(edit, right).or_else(|| {
                self.program.functions[&self.key].tree_delete.as_ref()?;
                self.tree_link_place(edit, right)
            })?;
            return Some(format!("{lhs} == {rhs}"));
        }
        let (null, op) = match test.kind {
            E::Unary(UnOp::Not, arg) => (arg, "!="),
            _ => (test, "=="),
        };
        let base = self.raw_null_receiver(null, edit.view.rows.pointer)?;
        let index = self.tree_pointer(edit, base).or_else(|| {
            self.program.functions[&self.key].tree_delete.as_ref()?;
            self.tree_link_place(edit, base)
        })?;
        Some(format!("{index} {op} 0u64"))
    }
}
