//! Shared traversal of a node whose only field is a recursive HashMap.
//! Descending rebinds a view of the root. Enumeration borrows each box
//! in the observed Rust order for the current recursive invocation.
use super::*;
use crate::program::strip_trivial_hir;

impl<'tcx> Lower<'_, 'tcx> {
    fn owned_strings(&self, ty: Ty<'tcx>) -> bool {
        self.program.types.vec_element(ty).is_some_and(|element| {
            element
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))
        })
    }

    pub(super) fn shared_map_cursor(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        cursor: hir::HirId,
        init: &'tcx Expr<'tcx>,
        node: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some((map, key, _)) = self.boxed_map_field(node) else {
            return Ok(false);
        };
        let [_, walk] = scope.stmts else {
            return Ok(false);
        };
        let StmtKind::Expr(loop_expr) = walk.kind else {
            return Ok(false);
        };
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) =
            strip_trivial_hir(loop_expr).kind
        else {
            return Ok(false);
        };
        let E::Call(_, [source]) = head.kind else {
            return Ok(false);
        };
        let E::Loop(block, None, LoopSource::ForLoop, _) = outer.body.kind else {
            return Ok(false);
        };
        let (_, some) = Self::for_loop_step(block)?;
        let PatKind::Struct(_, [pattern], _) = some.pat.kind else {
            return Ok(false);
        };
        let E::Block(body, None) = some.body.kind else {
            return Ok(false);
        };
        let [read] = body.stmts else { return Ok(false) };
        let StmtKind::Let(local) = read.kind else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, slot, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let Some(get) = local.init else {
            return Ok(false);
        };
        let E::MethodCall(_, field, [borrow], _) = get.kind else {
            return Ok(false);
        };
        let E::Field(base, _) = field.kind else {
            return Ok(false);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, label) = borrow.kind else {
            return Ok(false);
        };
        let Some(test) = body.expr else {
            return Ok(false);
        };
        let E::If(cond, hit, Some(miss)) = test.kind else {
            return Ok(false);
        };
        let E::Let(binding) = cond.kind else {
            return Ok(false);
        };
        let E::Block(success, None) = hit.kind else {
            return Ok(false);
        };
        let [assign] = success.stmts else {
            return Ok(false);
        };
        let StmtKind::Semi(assignment) = assign.kind else {
            return Ok(false);
        };
        let E::Assign(lhs, rhs, _) = assignment.kind else {
            return Ok(false);
        };
        // Account for every use of the view. Its last use must be a shared
        // argument of a local function that produces owned data.
        let Some(mut tail) = scope.expr else {
            return Ok(false);
        };
        while let E::MethodCall(_, receiver, ..) = tail.kind {
            tail = receiver;
        }
        let E::Call(fun, [arg]) = tail.kind else {
            return Ok(false);
        };
        let check = &self.check;
        if !self.fixed_local(init)
            || !matches!(*check.expr_ty(init).kind(), ty::Ref(_, owner, hir::Mutability::Not) if owner == node)
            || !self
                .expr_local(init)
                .is_some_and(|id| self.origins.contains_key(&id))
            || self.expr_local(arg) != Some(cursor)
            || check.expr_ty_adjusted(arg) != check.expr_ty(init)
            || !matches!(*check.expr_ty(fun).kind(), ty::FnDef(id, _) if id.is_local())
            || !self.owned_strings(check.expr_ty(tail))
            || self.local_use_count(scope, cursor) != 3
            || local.els.is_some()
            || !self.single_local_use(body, slot)
            || !self.inherent_std_call(get, "get")
            || self.expr_local(base) != Some(cursor)
            || check.expr_ty_adjusted(base) != node
            || check.expr_ty(field) != map
            || !self.fixed_local(label)
            || self.expr_local(label) != Some(pattern.pat.hir_id)
            || check.expr_ty(label) != key
            || check.node_args(get.hir_id).types().last() != Some(key)
            || self.expr_local(binding.init) != Some(slot)
            || success.expr.is_some()
            || self.expr_local(lhs) != Some(cursor)
            || self.expr_local(rhs).is_none()
            || self.expr_local(rhs) != self.some_binding(binding.pat)
            || check.expr_ty_adjusted(rhs) != check.expr_ty(lhs)
            || !self.box_copy_adjustment(rhs)
            || !definite_divergence(miss)
            || !check
                .expr_ty(source)
                .ty_adt_def()
                .is_some_and(|d| Some(d.did()) == crate::types::str_chars_def(self.tcx))
        {
            return Ok(false);
        }
        let view = self.local_name(cursor);
        lines.push(format!(
            "let {view}: view {} = {}",
            self.ty(node)?,
            self.expr(init)?
        ));
        self.bindings.insert(cursor, view.clone());
        let binder = self.unique_local("baLabel".into());
        let mut item = binder.clone();
        let mut steps = Vec::new();
        let mut setup = Vec::new();
        let (source, _) = self.pipeline(source, false, &mut setup, &mut steps, &mut item)?;
        self.seal_positions(&source, &mut steps);
        self.bind_pattern(pattern.pat, &item, &mut steps)?;
        let child = self.unique_local("baChild".into());
        let table = self.expr(field)?;
        let miss = self.expr(miss)?;
        steps.push(format!("match {table}.get_view({item}) {{ .Some({child}) => {{ {view} = {child}.get() }}, .None => {miss} }}"));
        setup.push(format!("for {binder} in {source} {}", super::block(&steps)));
        self.expr_substitutions
            .insert(loop_expr.hir_id, super::block(&setup));
        Ok(true)
    }

    pub(super) fn boxed_map_iteration(
        &mut self,
        source: &'tcx Expr<'tcx>,
        head: hir::HirId,
        pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, field, [], _) = source.kind else {
            return Ok(None);
        };
        let E::Field(root, _) = field.kind else {
            return Ok(None);
        };
        let ty::Ref(_, node, hir::Mutability::Not) = *self.check.expr_ty(root).kind() else {
            return Ok(None);
        };
        let Some((map, key, _)) = self.boxed_map_field(node) else {
            return Ok(None);
        };
        let PatKind::Tuple([k, v], dots) = pat.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, k, _, None) = k.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, v, _, None) = v.kind else {
            return Ok(None);
        };
        let owner = self.tcx.hir_body_owned_by(self.id.expect_local());
        if !self.inherent_std_call(source, "iter")
            || !self.fixed_local(root)
            || self.check.expr_ty_adjusted(root) != node
            || self.check.expr_ty(field) != map
            || dots.as_opt_usize().is_some()
            || owner.params.len() != 1
            || !self.owned_strings(self.check.expr_ty(owner.value))
        {
            return Ok(None);
        }
        let Some(order) = self.parameter_hash_order(root, field, key, "BaMapOrder", "keys_view")?
        else {
            return Ok(None);
        };
        let table = self.expr(field)?;
        let item = self.unique_local("baKey".into());
        let child = self.unique_local("baBox".into());
        self.bindings.insert(k, item.clone());
        self.bindings.insert(v, child.clone());
        let body = self.loop_body(head, false, body)?;
        Ok(Some(format!(
            "for {item} in {order} {{\n    match {table}.get_view({item}) {{ .Some({child}) => {body}, .None => {{ assert false }} }}\n}}"
        )))
    }
}
