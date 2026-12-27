use super::*;
use hir::intravisit::Visitor;

pub(super) enum Operation<'tcx> {
    Take,
    Assign(&'tcx Expr<'tcx>),
    Borrow(hir::HirId, &'tcx [hir::Stmt<'tcx>]),
}

impl<'tcx> Lower<'_, 'tcx> {
    // The temporary box must return to the selected field before the
    // next access to its owner. End the scope after the last use and
    // reject transfers to the block result or a captured environment.
    pub(super) fn selected_box_scope(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
    ) -> Result<Option<(usize, Vec<String>)>, String> {
        let E::MethodCall(_, option, [], _) = init.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, loan, [], _) = option.kind else {
            return Ok(None);
        };
        if !matches!(loan.kind, E::MethodCall(..))
            || !self
                .check
                .type_dependent_def_id(init.hir_id)
                .is_some_and(|id| self.is_option_unwrap(id))
            || !self
                .check
                .type_dependent_def_id(option.hir_id)
                .is_some_and(|id| {
                    self.is_option_method(id) && self.tcx.item_name(id).as_str() == "as_mut"
                })
            || self.check.expr_ty(init) != self.check.expr_ty_adjusted(init)
        {
            return Ok(None);
        }
        let mut uses = KeyUseScan {
            check: &self.check,
            key,
            found: false,
        };
        if let Some(tail) = b.expr {
            uses.visit_expr(tail);
            if uses.found {
                return Ok(None);
            }
        }
        for end in (index + 1..b.stmts.len()).rev() {
            uses.visit_stmt(&b.stmts[end]);
            if uses.found {
                let scope = Operation::Borrow(key, &b.stmts[index + 1..=end]);
                return Ok(self
                    .selected_box_field(loan, scope)?
                    .map(|body| (end + 1, body)));
            }
        }
        Ok(None)
    }

    // Consume a field loan in place. Rust evaluates the RHS first, then
    // the receiver and selector. A selector can read the reserved box, so
    // its value must be captured before taking out the pointee.
    pub(super) fn selected_box_field(
        &mut self,
        loan: &'tcx Expr<'tcx>,
        operation: Operation<'tcx>,
    ) -> Result<Option<Vec<String>>, String> {
        let E::MethodCall(_, owner, [arg], _) = loan.kind else {
            return Ok(None);
        };
        let ty::Ref(_, option, hir::Mutability::Mut) = *self.check.expr_ty(loan).kind() else {
            return Ok(None);
        };
        let types = &self.program.types;
        if types
            .option_payload(option)
            .and_then(|item| types.boxed_value(item))
            .is_none()
            || types.borrowed(option)
            || !matches!(owner.kind, E::Path(_))
            || !self.local_field_place(owner)
            || !types.is_copy(self.check.expr_ty(arg))
            || !self.check.expr_adjustments(arg).is_empty()
        {
            return Ok(None);
        }
        let Some(method) = self.check.type_dependent_def_id(loan.hir_id) else {
            return Ok(None);
        };
        let Some(fields) = crate::program::selected_loan_fields(self.tcx, method) else {
            return Ok(None);
        };
        let receiver = self.check.expr_ty(owner);
        let boxed = types.boxed_value(receiver);
        let inner = boxed.unwrap_or_else(|| receiver.peel_refs());
        if !matches!(self.check.expr_ty_adjusted(owner).kind(), ty::Ref(_, target, hir::Mutability::Mut) if *target == inner)
            || !inner
                .ty_adt_def()
                .is_some_and(|d| d.did().is_local() && d.is_struct())
            || !types.cloneable_data(inner)
            || types.borrowed(inner)
            || types.is_partial_view(inner)
        {
            return Ok(None);
        }
        let n = loan.hir_id.local_id.as_u32();
        let mut lines = Vec::new();
        let option_ty = self.ty(option)?;
        let value = self.unique_local(format!("baAssigned{n}"));
        if let Operation::Assign(rhs) = operation {
            lines.push(format!("let {value}: {option_ty} = {}", self.value(rhs)?));
        } else {
            self.require_storable(option)?;
        }
        let choice = self.unique_local(format!("baChoice{n}"));
        lines.push(format!(
            "let {choice}: {} = {}",
            self.ty(self.check.expr_ty(arg))?,
            self.expr(arg)?
        ));
        let base = if boxed.is_some() {
            self.open_box(owner, inner, loan.hir_id, &mut lines)?
        } else {
            self.exclusive_place(owner, &mut lines)?
                .ok_or("field owner")?
        };
        let access = |replacement: Option<&str>| {
            let mut arms = Vec::new();
            for (variant, field) in &fields {
                let place = format!("{base}.{field}");
                let body = match replacement {
                    Some(new) => format!("{{ {place} = {new} }}"),
                    None => format!("std.mem.replace(mut {place}, {option_ty}.None)"),
                };
                arms.push(format!(".{variant} => {body}"));
            }
            format!("match {choice} {{ {} }}", arms.join(", "))
        };
        match operation {
            Operation::Assign(_) => lines.push(access(Some(&format!("move {value}")))),
            Operation::Take => lines.push(access(None)),
            Operation::Borrow(key, statements) => {
                let root = self.place_root(owner).ok_or("field owner")?;
                let mut scan = OptionAsMutScan {
                    check: &self.check,
                    key,
                    root,
                    allowed: HashSet::new(),
                    methods: Vec::new(),
                    defer_writeback: true,
                    violation: false,
                };
                for stmt in statements {
                    // A declaration could be used after this narrower scope.
                    let (StmtKind::Semi(expr) | StmtKind::Expr(expr)) = stmt.kind else {
                        return Err("binding inside selected loan".into());
                    };
                    if !self.check.expr_ty(expr).is_unit() {
                        return Err("non-unit selected loan statement".into());
                    }
                    scan.visit_stmt(stmt);
                }
                if scan.violation || !scan.allowed.iter().all(|id| self.pointee_method(*id)) {
                    return Err("escaping selected box loan".into());
                }
                let local = self.local_name(key);
                let taken = access(None);
                let restore = access(Some(&format!("{option_ty}.Some(move {local})")));
                lines.push(format!(
                    "let {local} = match move {taken} {{ .Some(v) => v, .None => {{ assert false }} }}"
                ));
                lines.push(format!("defer {{ {restore} }}"));
                self.bindings.insert(key, local);
            }
        }
        Ok(Some(lines))
    }

    fn pointee_method(&self, id: hir::HirId) -> bool {
        let hir::Node::Expr(call) = self.tcx.parent_hir_node(id) else {
            return false;
        };
        let E::MethodCall(_, receiver, ..) = call.kind else {
            return false;
        };
        let output = self.check.expr_ty(call);
        let target = self.check.expr_ty_adjusted(receiver);
        receiver.hir_id == id
            && (output.is_unit() || output.is_primitive())
            && target.is_ref()
            && self
                .program
                .types
                .boxed_value(self.check.expr_ty(receiver).peel_refs())
                == Some(target.peel_refs())
    }
}
