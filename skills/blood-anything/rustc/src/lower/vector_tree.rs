use super::*;
use hir::intravisit::Visitor;
use std::collections::hash_map::Entry;

// Rust's exclusive input is the sole path to its storage. Open the recursive
// field once if all uses project fields directly. All its aliases (including
// indexed reborrows) then use the same Vec, while siblings stay in place.
// A whole-owner use could observe an empty field before deferred writeback.
#[derive(Default)]
struct FieldUses<'tcx> {
    fields: Vec<&'tcx Expr<'tcx>>,
    whole: HashSet<hir::HirId>,
    cursors: HashMap<hir::HirId, Vec<&'tcx Expr<'tcx>>>,
    captured: HashSet<hir::HirId>,
    selected: HashSet<hir::HirId>,
    unsupported: bool,
}

struct Scan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    uses: FieldUses<'tcx>,
}

impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
    fn visit_block(&mut self, block: &'tcx hir::Block<'tcx>) {
        if let Some(selected) = self.lower.selected_slot(block) {
            self.uses.selected.extend(selected.fields);
        }
        intravisit::walk_block(self, block);
    }

    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        let types = &self.lower.program.types;
        if let PatKind::Struct(_, fields, _) = pat.kind
            && fields.iter().any(|field| {
                let node = self.lower.check.pat_ty(pat).peel_refs();
                types
                    .tree(node)
                    .is_some_and(|tree| field.ident.name == tree.children)
                    || types.binary_edge(node, field.ident.name).is_some()
            })
        {
            self.uses.unsupported = true;
        }
        intravisit::walk_pat(self, pat);
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        match expr.kind {
            E::Closure(closure) => {
                if let Some(captures) = lower.tcx.upvars_mentioned(closure.def_id) {
                    self.uses.whole.extend(captures.keys().copied());
                    self.uses.captured.extend(captures.keys().copied());
                }
                self.visit_body(lower.tcx.hir_body(closure.body));
            }
            E::Path(ref path) if let Res::Local(key) = lower.check.qpath_res(path, expr.hir_id) => {
                let node = lower.check.expr_ty(expr).peel_refs();
                if lower.reads_rebindable_ref(expr)
                    && (lower.program.types.tree(node).is_some()
                        || lower.binary_node(node)
                        || lower.branch_node(node).is_some())
                {
                    self.uses.cursors.entry(key).or_default().push(expr);
                }
                if node.is_box()
                    && lower.stack_child(key).is_some()
                    && (self.uses.captured.contains(&key) || !lower.stack_push_use(expr))
                {
                    self.uses.unsupported = true;
                }
                if node.is_box()
                    && lower.branch_cursor(key).is_some()
                    && !lower.branch_payload_use(expr)
                {
                    self.uses.unsupported = true;
                }
                if lower.binary_node(node)
                    && lower.popped_branch(expr).is_some()
                    && (self.uses.captured.contains(&key) || !lower.popped_branch_use(expr))
                {
                    self.uses.unsupported = true;
                }
                if !matches!(lower.tcx.hir_parent_iter(expr.hir_id).next(),
                    Some((_, hir::Node::Expr(parent))) if matches!(parent.kind, E::Field(..)))
                {
                    self.uses.whole.insert(key);
                }
            }
            E::Struct(_, _, hir::StructTailExpr::Base(_))
                if lower
                    .program
                    .types
                    .tree(lower.check.expr_ty(expr))
                    .is_some()
                    || lower.check.expr_ty(expr).ty_adt_def().is_some_and(|def| {
                        lower.program.types.binary_trees.contains_key(&def.did())
                    }) =>
            {
                self.uses.unsupported = true;
            }
            E::Field(..) if lower.packed_field(expr).is_some() => self.uses.fields.push(expr),
            E::Field(base, field)
                if lower
                    .program
                    .types
                    .binary_edge(lower.check.expr_ty_adjusted(base).peel_refs(), field.name)
                    .is_some()
                    && lower.stack_edge(expr).is_none()
                    && !self.uses.selected.contains(&expr.hir_id)
                    && !lower.binary_edge_use(expr, base) =>
            {
                self.uses.unsupported = true;
            }
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn branch_node(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let boxed = self.program.types.option_payload(ty)?;
        let ty::Adt(_, args) = boxed.kind() else {
            return None;
        };
        let node = boxed.boxed_ty()?;
        // The cursor's snapshot proof checks the item after generic bounds
        // are known. Checking cloneable_data here would lose generic cursors.
        (self.binary_node(node) && self.program.types.global_allocator(args)).then_some(node)
    }

    // A payload bound by Some on a rebindable shared branch belongs to
    // that cursor. Its address and any references into it must stay private.
    fn branch_cursor(&self, payload: hir::HirId) -> Option<hir::HirId> {
        let mut parents = self.tcx.hir_parent_iter(payload);
        let (_, hir::Node::Pat(_)) = parents.next()? else {
            return None;
        };
        let (_, hir::Node::Expr(condition)) = parents.next()? else {
            return None;
        };
        let E::Let(binding) = condition.kind else {
            return None;
        };
        if self.some_binding(binding.pat) != Some(payload)
            || !self.reads_rebindable_ref(binding.init)
        {
            return None;
        }
        self.branch_node(self.check.expr_ty(binding.init).peel_refs())?;
        self.expr_local(binding.init)
    }

    fn shared_branch_node(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Ref(_, node, hir::Mutability::Not) = *ty.kind() else {
            return None;
        };
        let def = node.ty_adt_def()?;
        (self.binary_node(node)
            && def
                .all_fields()
                .all(|field| !self.tcx.visibility(field.did).is_public()))
        .then_some(node)
    }

    // Vec<&Node<T>> stores detached snapshots. Only a private stack field
    // can use this representation, since references into it have no stable
    // Rust address. Require the same proof at creation, push and pop.
    pub(super) fn branch_stack(&self, stack: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let (owner, name) = match stack.kind {
            E::Field(base, name) if self.local_field_place(stack) => {
                (self.check.expr_ty_adjusted(base), name.name)
            }
            E::Call(..) => {
                let hir::Node::ExprField(field) = self.tcx.parent_hir_node(stack.hir_id) else {
                    return None;
                };
                let hir::Node::Expr(record) = self.tcx.parent_hir_node(field.hir_id) else {
                    return None;
                };
                (self.check.expr_ty(record), field.ident.name)
            }
            _ => return None,
        };
        let owner = owner.ty_adt_def()?;
        if !owner.is_struct()
            || !owner.did().is_local()
            || owner.has_dtor(self.tcx)
            || self.tcx.visibility(owner.did()).is_public()
        {
            return None;
        }
        let field = owner
            .non_enum_variant()
            .fields
            .iter()
            .find(|field| field.name == name)?;
        let ty::Adt(def, args) = *self.check.expr_ty(stack).kind() else {
            return None;
        };
        if self.tcx.visibility(field.did).is_public()
            || !self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
            || !self.program.types.global_allocator(args)
        {
            return None;
        }
        self.shared_branch_node(args.type_at(0))
    }

    // A private stack of shared nodes contains owned snapshots. Only
    // unwrap a pop directly into a fixed local, or read the last node
    // immediately before projecting a packed field.
    fn stack_read(&self, expr: &Expr<'tcx>, pop: bool) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, source, [], _) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, stack, [], _) = source.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(source.hir_id)?;
        if !self.real_option_method(self.check.type_dependent_def_id(expr.hir_id)?, "unwrap")
            || self.check.expr_ty(expr).peel_refs() != self.branch_stack(stack)?
        {
            return None;
        }
        if pop {
            let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(expr.hir_id) else {
                return None;
            };
            if !self.inherent_vec_method(method, &["pop"])
                || !matches!(
                    local.pat.kind,
                    PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                )
                || local.els.is_some()
            {
                return None;
            }
        } else if !self.inherent_slice_method(method, &["last"]) {
            return None;
        }
        Some(stack)
    }

    pub(super) fn pop_snapshot(&mut self, expr: &Expr<'tcx>) -> Option<Code> {
        let stack = self.stack_read(expr, true)?;
        let node = self.branch_stack(stack)?;
        Some((|| {
            self.require_tree_snapshot(node, true)?;
            let mut lines = Vec::new();
            let place = self
                .exclusive_place(stack, &mut lines)?
                .ok_or("branch stack place")?;
            lines.push(format!(
                "match (try {place}.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}"
            ));
            Ok(block(&lines))
        })())
    }

    fn stack_edge(&self, edge: &Expr<'tcx>) -> Option<hir::HirId> {
        let E::Field(base, name) = edge.kind else {
            return None;
        };
        let node = self.check.expr_ty_adjusted(base);
        self.program.types.binary_edge(node, name.name)?;
        if self.stack_read(base, false).is_none() && self.popped_branch(base)? != node {
            return None;
        }
        let hir::Node::Expr(borrow) = self.tcx.parent_hir_node(edge.hir_id) else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) = borrow.kind else {
            return None;
        };
        let hir::Node::Expr(cond) = self.tcx.parent_hir_node(borrow.hir_id) else {
            return None;
        };
        let E::Let(binding) = cond.kind else {
            return None;
        };
        self.some_binding(binding.pat)
    }

    fn stack_child(&self, id: hir::HirId) -> Option<Ty<'tcx>> {
        let hir::Node::Expr(cond) = self.tcx.hir_parent_iter(id).nth(1)?.1 else {
            return None;
        };
        let E::Let(binding) = cond.kind else {
            return None;
        };
        let E::AddrOf(_, _, edge) = binding.init.kind else {
            return None;
        };
        if self.stack_edge(edge)? != id {
            return None;
        }
        self.branch_node(self.check.expr_ty(edge))
    }

    // Check both the target Vec and the Box dereference before erasing
    // a reborrow. A user-supplied Deref could observe or replace the node.
    fn stack_push(&self, push: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, stack, [item], _) = push.kind else {
            return None;
        };
        if !self.inherent_vec_method(self.check.type_dependent_def_id(push.hir_id)?, &["push"]) {
            return None;
        }
        let node = self.branch_stack(stack)?;
        let source = match item.kind {
            E::Path(_) => item,
            E::MethodCall(_, receiver, [], _)
                if self
                    .tcx
                    .trait_of_assoc(self.check.type_dependent_def_id(item.hir_id)?)?
                    == self.tcx.lang_items().deref_trait()?
                    && self.check.node_args(item.hir_id).type_at(0).boxed_ty()? == node =>
            {
                receiver
            }
            _ => return None,
        };
        (self.stack_child(self.expr_local(source)?)? == node
            && self.shared_branch_node(self.check.expr_ty_adjusted(item))? == node
            && self.check.expr_ty(source).peel_refs().boxed_ty()? == node)
            .then_some(source)
    }

    fn stack_push_use(&self, expr: &Expr<'tcx>) -> bool {
        self.tcx.hir_parent_iter(expr.hir_id).take(2).any(|(_,parent)|
            matches!(parent, hir::Node::Expr(push) if self.stack_push(push).is_some_and(|source| source.hir_id == expr.hir_id)))
    }

    pub(super) fn stack_top_field(&mut self, edge: &Expr<'tcx>, base: &Expr<'tcx>) -> Option<Code> {
        self.stack_edge(edge)?;
        let stack = self.stack_read(base, false)?;
        let node = self.branch_stack(stack)?;
        Some((|| {
            self.require_tree_snapshot(node, true)?;
            let stack = self.expr(stack)?;
            let index = self.unique_local(format!("baLast{}", edge.hir_id.local_id.as_u32()));
            Ok(block(&[
                format!("assert !{stack}.is_empty()"),
                format!("let {index} = {stack}.len() - 1u64"),
                format!("{stack}[{index}].clone()"),
            ]))
        })())
    }

    // Require the standard Box-to-inner AsRef coercion and the actual
    // Vec::push receiver. A custom conversion may run arbitrary code.
    pub(super) fn branch_push_source(&self, push: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if let Some(source) = self.stack_push(push) {
            return Some(source);
        }
        let E::MethodCall(_, stack, [item], _) = push.kind else {
            return None;
        };
        let E::MethodCall(_, source, [], _) = item.kind else {
            return None;
        };
        self.branch_cursor(self.expr_local(source)?)?;
        let node = self.branch_stack(stack)?;
        let method = self.check.type_dependent_def_id(item.hir_id)?;
        let tr = self.tcx.trait_of_assoc(method)?;
        let site = self.check.node_args(item.hir_id);
        if !self.inherent_vec_method(self.check.type_dependent_def_id(push.hir_id)?, &["push"])
            || !self.tcx.is_diagnostic_item(rustc_span::sym::AsRef, tr)
            || self.tcx.item_name(method).as_str() != "as_ref"
            || site.type_at(0).boxed_ty()? != node
            || self.shared_branch_node(self.check.expr_ty(item))? != node
            || self.check.expr_ty(source).peel_refs() != site.type_at(0)
        {
            return None;
        }
        Some(source)
    }

    pub(super) fn branch_pop(&self, pop: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let E::MethodCall(_, receiver, [], _) = pop.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(pop.hir_id)?;
        if !self.inherent_vec_method(method, &["pop"]) {
            return None;
        }
        let hir::Node::Expr(condition) = self.tcx.parent_hir_node(pop.hir_id) else {
            return None;
        };
        let E::Let(binding) = condition.kind else {
            return None;
        };
        self.some_binding(binding.pat)?;
        self.branch_stack(receiver)
    }

    // The only borrowed field result admitted for a popped snapshot
    // is its optional payload at a function exit. The stack witness
    // already required the payload to be a frozen Copy value.
    fn copied_branch_value(&self, base: &Expr<'tcx>, field: &Expr<'tcx>) -> bool {
        let ty::Adt(_, args) = *self.check.expr_ty_adjusted(base).kind() else {
            return false;
        };
        if self.program.types.option_payload(self.check.expr_ty(field)) != Some(args.type_at(0)) {
            return false;
        }
        let hir::Node::Expr(call) = self.tcx.parent_hir_node(field.hir_id) else {
            return false;
        };
        if !matches!(call.kind, E::MethodCall(_, _, [], _))
            || !self
                .check
                .type_dependent_def_id(call.hir_id)
                .is_some_and(|id| self.real_option_method(id, "as_ref"))
        {
            return false;
        }
        let mut tail = call;
        while !self.is_body_tail(tail) {
            let hir::Node::Block(block) = self.tcx.parent_hir_node(tail.hir_id) else {
                return false;
            };
            if block.expr.is_none_or(|e| e.hir_id != tail.hir_id) {
                return false;
            }
            let hir::Node::Expr(arm) = self.tcx.parent_hir_node(block.hir_id) else {
                return false;
            };
            let hir::Node::Expr(choice) = self.tcx.parent_hir_node(arm.hir_id) else {
                return false;
            };
            if !matches!(choice.kind,E::If(_,yes,Some(no)) if arm.hir_id == yes.hir_id || arm.hir_id == no.hir_id)
            {
                return false;
            }
            tail = choice;
        }
        true
    }

    // A popped snapshot may start a traversal or yield a copied value.
    // Only the existing if-let cursor path may also yield the whole node.
    fn popped_branch_use(&self, base: &Expr<'tcx>) -> bool {
        let hir::Node::Expr(parent) = self.tcx.parent_hir_node(base.hir_id) else {
            return false;
        };
        match parent.kind {
            E::Field(_, _) if self.stack_edge(parent).is_some() => true,
            E::Field(_, _) if self.copied_branch_value(base, parent) => true,
            E::Field(_, name) => {
                let hir::Node::Expr(borrow) = self.tcx.parent_hir_node(parent.hir_id) else {
                    return false;
                };
                let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(borrow.hir_id) else {
                    return false;
                };
                matches!(
                    local.pat.kind,
                    PatKind::Binding(hir::BindingMode::MUT, _, _, None)
                ) && matches!(
                    borrow.kind,
                    E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _)
                ) && self
                    .program
                    .types
                    .binary_edge(self.check.expr_ty_adjusted(base), name.name)
                    .is_some()
            }
            E::Call(callee, [arg])
                if arg.hir_id == base.hir_id
                    && self.expr_local(base).is_some_and(|key| {
                        !matches!(self.tcx.parent_hir_node(key), hir::Node::LetStmt(_))
                    }) =>
            {
                matches!(self.check.expr_ty(callee).kind(), ty::FnDef(ctor, _)
                    if self.tcx.is_lang_item(self.tcx.parent(*ctor), crate::LangItem::OptionSome))
                    && matches!(self.tcx.parent_hir_node(parent.hir_id), hir::Node::Block(block)
                        if block.expr.is_some_and(|tail| tail.hir_id == parent.hir_id))
            }
            _ => false,
        }
    }

    fn popped_branch(&self, base: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let key = self.expr_local(base)?;
        if let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(key) {
            return self.branch_stack(self.stack_read(local.init?, true)?);
        }
        let mut parents = self.tcx.hir_parent_iter(key);
        let (_, hir::Node::Pat(_)) = parents.next()? else {
            return None;
        };
        let (_, hir::Node::Expr(condition)) = parents.next()? else {
            return None;
        };
        let E::Let(binding) = condition.kind else {
            return None;
        };
        if self.some_binding(binding.pat) != Some(key) {
            return None;
        }
        self.branch_pop(binding.init)
    }

    fn branch_payload_use(&self, expr: &Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(expr.hir_id);
        let Some((_, hir::Node::Expr(field))) = parents.next() else {
            return false;
        };
        if matches!(field.kind, E::MethodCall(..)) {
            let Some((_, hir::Node::Expr(push))) = parents.next() else {
                return false;
            };
            return self
                .branch_push_source(push)
                .is_some_and(|source| source.hir_id == expr.hir_id);
        }
        let E::Field(_, name) = field.kind else {
            return false;
        };
        let Some((_, hir::Node::Expr(borrow))) = parents.next() else {
            return false;
        };
        if !matches!(
            borrow.kind,
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _)
        ) {
            return false;
        }
        if self
            .program
            .types
            .binary_edge(self.check.expr_ty_adjusted(expr), name.name)
            .is_some()
        {
            // The edge visitor checks the borrow and its destination.
            return true;
        }
        // The snapshot proof limits generic items to scalar witnesses.
        let Some((_, hir::Node::Expr(call))) = parents.next() else {
            return false;
        };
        matches!(call.kind, E::MethodCall(_, _, [arg], _) if arg.hir_id == borrow.hir_id)
            && self
                .check
                .type_dependent_def_id(call.hir_id)
                .is_some_and(|method| {
                    self.tcx.item_name(method).as_str() == "cmp"
                        && self
                            .tcx
                            .trait_of_assoc(method)
                            .is_some_and(|id| self.tcx.is_diagnostic_item(rustc_span::sym::Ord, id))
                })
    }

    fn branch_cursor_edge(
        &self,
        base: &Expr<'tcx>,
        field: rustc_span::Symbol,
    ) -> Option<hir::HirId> {
        self.program
            .types
            .binary_edge(self.check.expr_ty_adjusted(base), field)?;
        self.branch_cursor(self.expr_local(base)?)
    }

    fn branch_destination(&self, borrow: &Expr<'tcx>) -> Option<hir::HirId> {
        let mut parents = self.tcx.hir_parent_iter(borrow.hir_id);
        let (_, context) = parents.next()?;
        if let hir::Node::Expr(assign) = context
            && let E::Assign(place, rhs, _) = assign.kind
            && rhs.hir_id == borrow.hir_id
        {
            return self.expr_local(place);
        }
        let hir::Node::Arm(arm) = context else {
            return None;
        };
        let (_, hir::Node::Expr(choice)) = parents.next()? else {
            return None;
        };
        let (_, hir::Node::Expr(assign)) = parents.next()? else {
            return None;
        };
        if arm.body.hir_id == borrow.hir_id
            && let E::Assign(place, rhs, _) = assign.kind
            && rhs.hir_id == choice.hir_id
        {
            return self.expr_local(place);
        }
        None
    }

    fn binary_node(&self, node: Ty<'tcx>) -> bool {
        node.ty_adt_def()
            .is_some_and(|def| self.program.types.binary_trees.contains_key(&def.did()))
    }

    // The shared child can only become the next snapshot of the same cursor.
    // Follow tail expressions through conditional branches, never through a
    // binding, call or return that could keep a reference to the old snapshot.
    fn cursor_child(&self, edge: &Expr<'tcx>, base: &Expr<'tcx>) -> bool {
        if !self.reads_rebindable_ref(base) {
            return false;
        }
        let mut parents = self.tcx.hir_parent_iter(edge.hir_id);
        let Some((_, hir::Node::Expr(borrow))) = parents.next() else {
            return false;
        };
        let Some((_, hir::Node::Expr(branch))) = parents.next() else {
            return false;
        };
        let Some((_, hir::Node::Expr(step))) = parents.next() else {
            return false;
        };
        if !matches!(borrow.kind, E::MethodCall(_, receiver, [], _) if receiver.hir_id == edge.hir_id)
            || !self
                .check
                .type_dependent_def_id(borrow.hir_id)
                .is_some_and(|id| {
                    self.is_option_method(id) && self.tcx.item_name(id).as_str() == "as_ref"
                })
            || !matches!(step.kind, E::Match(head, _, MatchSource::TryDesugar(_)) if head.hir_id == branch.hir_id)
            || self.check.expr_ty_adjusted(step).peel_refs() != self.check.expr_ty(base).peel_refs()
        {
            return false;
        }
        let mut tail = step.hir_id;
        for (id, parent) in parents {
            match parent {
                hir::Node::Block(block) if block.expr.is_some_and(|e| e.hir_id == tail) => (),
                hir::Node::Expr(expr) => match expr.kind {
                    E::Block(block, _) if block.hir_id == tail => (),
                    E::If(_, yes, Some(no)) if yes.hir_id == tail || no.hir_id == tail => (),
                    E::Assign(lhs, rhs, _) => {
                        return rhs.hir_id == tail && self.expr_local(lhs) == self.expr_local(base);
                    }
                    _ => return false,
                },
                _ => return false,
            }
            tail = id;
        }
        false
    }

    // A shared child may be passed to a local function after its Option
    // has been checked. The loan ends at the call and cannot escape.
    fn unwrapped_child(&self, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, borrow, [], _) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, edge, [], _) = borrow.kind else {
            return None;
        };
        let E::Field(base, name) = edge.kind else {
            return None;
        };
        let node = self.check.expr_ty_adjusted(base).peel_refs();
        self.program.types.binary_edge(node, name.name)?;
        let method = self.check.type_dependent_def_id(borrow.hir_id)?;
        let unwrap = self.check.type_dependent_def_id(expr.hir_id)?;
        let hir::Node::Expr(call) = self.tcx.hir_node(self.tcx.parent_hir_id(expr.hir_id)) else {
            return None;
        };
        (self.is_option_method(method)
            && self.tcx.item_name(method).as_str() == "as_ref"
            && self.is_option_unwrap(unwrap)
            && self.box_copy_adjustment(expr)
            && matches!(self.check.expr_ty_adjusted(expr).kind(),
                ty::Ref(_, target, hir::Mutability::Not) if *target == node)
            && matches!(call.kind, E::Call(fun, _) if matches!(self.check.expr_ty(fun).kind(),
                ty::FnDef(id, _) if id.is_local()))
            && !self.program.types.borrowed(self.check.expr_ty(call)))
        .then_some(edge)
    }

    pub(super) fn open_child_argument(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(edge) = self.unwrapped_child(expr) else {
            return Ok(None);
        };
        self.require_tree_snapshot(self.check.expr_ty_adjusted(expr).peel_refs(), false)?;
        let child = self.expr(edge)?;
        Ok(Some(format!(
            "(match move {child} {{ .Some(boxed) => boxed, .None => {{ assert false }} }})"
        )))
    }

    // conditional_writeback moves the Some payload into a local Box,
    // checks every use of the pattern binding and restores it on exit.
    // Other &mut Box paths might still refer to a borrowed snapshot.
    pub(super) fn branch_box(&self, base: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let ty = self.check.expr_ty(base);
        let ty::Ref(_, boxed, hir::Mutability::Mut) = *ty.kind() else {
            return Some(ty);
        };
        let key = self.expr_local(base)?;
        let mut ancestors = self.tcx.hir_parent_iter(key).filter_map(|(_, node)| {
            if let hir::Node::Expr(expr) = node {
                Some(expr)
            } else {
                None
            }
        });
        let cond = ancestors.next()?;
        let E::Let(local) = cond.kind else {
            return None;
        };
        let E::If(test, ..) = ancestors.next()?.kind else {
            return None;
        };
        if test.hir_id != cond.hir_id || self.some_binding(local.pat)? != key {
            return None;
        }
        let ty::Ref(_, option, hir::Mutability::Mut) = *self.check.expr_ty(local.init).kind()
        else {
            return None;
        };
        (self.program.types.option_payload(option)? == boxed).then_some(boxed)
    }

    // An explicit first-argument borrow starts before the remaining operands.
    // Only open a real owned Box at a direct call, never a borrowed snapshot,
    // a coerced argument, or an erased node from a branch projection.
    pub(super) fn branch_argument(&self, site: &Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::Call(fun, [arg, rest @ ..]) = site.kind else {
            return None;
        };
        let (base, edge) = match arg.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, edge) => {
                let E::Field(base, field) = edge.kind else {
                    return None;
                };
                self.program.types.binary_edge(self.check.expr_ty_adjusted(base), field.name)?;
                (base, edge)
            }
            E::MethodCall(..) => {
                let (base, selector, _) = self.branch_choice_projection(arg)?;
                // A two-phase receiver borrow can overlap reads in the
                // selector. Keep the receiver inert until selection ends.
                if !self.fixed_local(base) || !self.box_copy_adjustment(base)
                    || self.check.expr_ty(selector) != self.check.expr_ty_adjusted(selector)
                {
                    return None;
                }
                (base, arg)
            }
            _ => return None,
        };
        let node = self.check.expr_ty_adjusted(base).peel_refs();
        let ty::Ref(_, slot, hir::Mutability::Mut) = *self.check.expr_ty(arg).kind() else {
            return None;
        };
        if self.branch_node(slot)? != node {
            return None;
        }
        let root = self.expr_local(base)?;
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        if !id.is_local()
            || self.erased_box_local(base)
            || self.program.types.boxed_value(self.branch_box(base)?) != Some(node)
            || self.check.expr_ty(arg) != self.check.expr_ty_adjusted(arg)
            || !self.owns_call_result(site)
        {
            return None;
        }
        // A generic by-value parameter could retain the reference. Require
        // an actual mutable Option parameter before substituting a local.
        let sig = normalized_signature(self.tcx, Key::original(id)).ok()?;
        let ty::Ref(_, option, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
            return None;
        };
        self.program.types.option_payload(option)?;
        let mut scan = KeyUseScan {
            check: &self.check,
            key: root,
            found: false,
        };
        for other in rest {
            // Reject all references to the owner, even disjoint sibling reads.
            // Permit scalars and direct data arguments of the node's item
            // type. Do not allow nested references or mutable generic sinks.
            let actual = self.check.expr_ty_adjusted(other);
            let ty = match *actual.kind() {
                ty::Ref(_, inner, _) => inner,
                _ => actual,
            };
            let item = matches!(node.kind(), ty::Adt(_, args) if args.type_at(0) == ty)
                && !self.borrowed_ty(ty)
                && !matches!(actual.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                && self.expr_local(other).is_some();
            if !ty.is_primitive() && !item {
                return None;
            }
            scan.visit_expr(other);
        }
        (!scan.found).then_some(edge)
    }

    fn binary_edge_use(&self, edge: &Expr<'tcx>, base: &Expr<'tcx>) -> bool {
        if self.expr_local(base).is_none() {
            return false;
        }
        let mut parents = self.tcx.hir_parent_iter(edge.hir_id);
        let Some((_, hir::Node::Expr(parent))) = parents.next() else {
            return false;
        };
        match parent.kind {
            E::AddrOf(_, hir::Mutability::Mut, _) => {
                matches!(parents.next(), Some((_, hir::Node::Expr(site)))
                    if self.branch_argument(site).is_some_and(|arg| arg.hir_id == edge.hir_id))
            }
            E::Assign(lhs, ..) if lhs.hir_id == edge.hir_id => self.box_copy_adjustment(base),
            E::MethodCall(_, receiver, [], _) if receiver.hir_id == edge.hir_id => {
                if self.cursor_child(edge, base) {
                    return true;
                }
                if let Some((_, hir::Node::Expr(unwrap))) = parents.next()
                    && self
                        .unwrapped_child(unwrap)
                        .is_some_and(|child| child.hir_id == edge.hir_id)
                {
                    return true;
                }
                self.box_copy_adjustment(base)
                    && self
                        .check
                        .type_dependent_def_id(parent.hir_id)
                        .is_some_and(|id| {
                            self.is_option_method(id) && self.tcx.item_name(id).as_str() == "take"
                        })
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) => {
                if let Some(cursor) = self.branch_destination(parent) {
                    return matches!(edge.kind, E::Field(_, name) if self.branch_cursor_edge(base, name.name) == Some(cursor));
                }
                let context = parents.next();
                if let Some((_, hir::Node::LetStmt(local))) = context
                    && local.init.is_some_and(|init| init.hir_id == parent.hir_id)
                    && self.popped_branch(base).is_some()
                {
                    return true;
                }
                if let Some((_, hir::Node::Expr(choice))) = context
                    && matches!(choice.kind, E::Match(arg, _, hir::MatchSource::Normal) if arg.hir_id == parent.hir_id)
                    && self.shared_branch_match(choice, base)
                {
                    return true;
                }
                // An accessor returning a shared edge selected from an immutable
                // parameter uses the same owned snapshot as a single field read.
                if let Some((_, hir::Node::Arm(arm))) = context {
                    let Some((_, hir::Node::Expr(choice))) = parents.next() else {
                        return false;
                    };
                    let Some(local) = self.id.as_local() else {
                        return false;
                    };
                    let body = self.tcx.hir_body_owned_by(local);
                    return arm.body.hir_id == parent.hir_id
                        && self.fixed_local(base)
                        && self.check.expr_ty(base).peel_refs()
                            == self.check.expr_ty_adjusted(base)
                        && matches!(body.value.kind, E::Block(block, _) if block.expr.is_some_and(|e| e.hir_id == choice.hir_id))
                        && matches!(
                            self.check.expr_ty(base).kind(),
                            ty::Ref(_, _, hir::Mutability::Not)
                        )
                        && self
                            .expr_local(base)
                            .is_some_and(|id| self.origins.contains_key(&id));
                }
                let Some((_, hir::Node::Expr(call))) = context else {
                    return false;
                };
                matches!(call.kind, E::Call(fun, _) if matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _) if id.is_local()))
                    && !self.program.types.borrowed(self.check.expr_ty(call))
            }
            _ => false,
        }
    }

    // The cursor owns a snapshot. Only allow observations that cannot expose
    // its address, retain a loan into the old snapshot or modify its payload.
    fn tree_cursor_use(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(expr.hir_id);
        let Some((_, hir::Node::Expr(parent))) = parents.next() else {
            return false;
        };
        if self
            .branch_node(self.check.expr_ty(expr).peel_refs())
            .is_some()
        {
            return match parent.kind {
                E::Let(local) => self.some_binding(local.pat).is_some(),
                E::Assign(lhs, ..) => lhs.hir_id == expr.hir_id,
                _ => false,
            };
        }
        match parent.kind {
            E::Assign(x, ..) => x.hir_id == expr.hir_id,
            E::MethodCall(_, receiver, [], _)
                if !self.binary_node(self.check.expr_ty(expr).peel_refs()) =>
            {
                receiver.hir_id == expr.hir_id
                    && self
                        .check
                        .type_dependent_def_id(parent.hir_id)
                        .is_some_and(|id| id.is_local() && self.tcx.trait_of_assoc(id).is_none())
                    && !self.check.expr_adjustments(receiver).iter().any(|adj| {
                        matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                    })
                    && self.check.expr_ty(parent).is_bool()
            }
            E::Field(_, name) if self.binary_node(self.check.expr_ty(expr).peel_refs()) => {
                let node = self.check.expr_ty(expr).peel_refs();
                if self.program.types.binary_edge(node, name.name).is_some() {
                    return self.cursor_child(parent, expr);
                }
                if !self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    self.check.expr_ty(parent),
                ) {
                    return false;
                }
                let Some((_, hir::Node::Expr(use_expr))) = parents.next() else {
                    return false;
                };
                match use_expr.kind {
                    E::Let(binding) => self.some_binding(binding.pat).is_some(),
                    E::Match(_, arms, _) => arms.iter().all(|arm| {
                        arm.guard.is_none()
                            && (self.some_binding(arm.pat).is_some() || self.none_pattern(arm.pat))
                    }),
                    E::Call(_, [value]) if value.hir_id == parent.hir_id => matches!(
                        parents.next(), Some((_, hir::Node::Expr(step)))
                            if matches!(step.kind, E::Match(_, _, MatchSource::TryDesugar(_)))
                    ),
                    _ => false,
                }
            }
            E::Field(..) if self.packed_field(parent).is_some() => {
                let Some((_, hir::Node::Expr(index))) = parents.next() else {
                    return false;
                };
                if matches!(index.kind, E::MethodCall(_, receiver, [], _) if receiver.hir_id == parent.hir_id)
                {
                    return self.supported_tree_use(parent, false);
                }
                let Some((_, hir::Node::Expr(borrow))) = parents.next() else {
                    return false;
                };
                let Some((_, hir::Node::Expr(assign))) = parents.next() else {
                    return false;
                };
                matches!(index.kind, E::Index(..))
                    && matches!(borrow.kind, E::AddrOf(..))
                    && matches!(assign.kind, E::Assign(lhs, _, _) if self.expr_local(lhs) == self.expr_local(expr))
            }
            E::Field(..) => {
                let Some((_, hir::Node::Expr(call))) = parents.next() else {
                    return false;
                };
                matches!(call.kind, E::MethodCall(_, receiver, _, _) if receiver.hir_id == parent.hir_id)
                    && self
                        .check
                        .type_dependent_def_id(call.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["binary_search"]))
            }
            _ => false,
        }
    }

    fn tree_snapshot(&mut self, node: Ty<'tcx>, init: &'tcx Expr<'tcx>) -> Code {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = init.kind else {
            return Err("recursive cursor origin".into());
        };
        if let E::Field(base, name) = place.kind
            && let Some(inner) = self.popped_branch(base)
            && self.program.types.binary_edge(inner, name.name).is_some()
            && self.branch_node(node) == Some(inner)
        {
            self.require_tree_snapshot(inner, true)?;
            return self.expr(place);
        }
        let root = self
            .place_root(place)
            .and_then(|id| self.origins.get(&id))
            .ok_or("recursive cursor owner")?;
        let signature = normalized_signature(self.tcx, self.key)?;
        if !matches!(
            signature.inputs().get(*root).map(|ty| ty.kind()),
            Some(ty::Ref(_, _, hir::Mutability::Not))
        ) || !self.local_field_place(place)
            || self.check.expr_ty(place) != node
        {
            return Err("recursive cursor lender".into());
        }
        let branch = self.branch_node(node);
        self.require_tree_snapshot(branch.unwrap_or(node), branch.is_some())?;
        let value = self.expr(place)?;
        Ok(format!("({value}).clone()"))
    }

    pub(super) fn start_tree_cursor(
        &mut self,
        key: hir::HirId,
        node: Ty<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let value = self.tree_snapshot(node, init)?;
        lines.push(format!(
            "let {}: {} = {value}",
            self.local_name(key),
            self.ty(node)?
        ));
        Ok(())
    }

    pub(super) fn require_tree_snapshot(
        &mut self,
        node: Ty<'tcx>,
        branch: bool,
    ) -> Result<(), String> {
        let ty::Adt(_, args) = node.kind() else {
            return Err("recursive cursor type".into());
        };
        self.require_cursor_payload(args.type_at(0), branch)
    }

    pub(super) fn require_cursor_payload(
        &mut self,
        item: Ty<'tcx>,
        allow_copy_witness: bool,
    ) -> Result<(), String> {
        if allow_copy_witness && matches!(item.kind(), ty::Param(_)) {
            self.copy_witness(item)?;
        } else if !self
            .tcx
            .type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), item)
        {
            return Err("recursive cursor needs Copy".into());
        }
        if matches!(item.kind(), ty::Param(_)) {
            // Limit callers to the same scalar witnesses as rebindable
            // shared references. Copy alone permits references to a Cell.
            let freeze = self.tcx.lang_items().freeze_trait().ok_or("Freeze trait")?;
            self.propagated_refs
                .borrow_mut()
                .push(ty::TraitRef::new(self.tcx, freeze, [item]));
            let storage = self.tcx.mk_args(&[item.into()]);
            self.method_witnesses
                .push((rustc_span::Symbol::intern("std.Storable"), storage));
        } else if scalar_default(item).is_none() || wide_int(item) {
            return Err("recursive cursor element".into());
        }
        Ok(())
    }

    fn binary_step(&mut self, key: hir::HirId, next: &'tcx Expr<'tcx>) -> Code {
        match next.kind {
            E::AddrOf(..) => {
                self.tree_snapshot(self.check.expr_ty_adjusted(next).peel_refs(), next)
            }
            E::Block(block, None) if block.stmts.is_empty() => {
                self.binary_step(key, block.expr.ok_or("missing cursor step")?)
            }
            E::If(condition, yes, Some(no)) => {
                let test = self.expr(condition)?;
                let yes = self.binary_step(key, yes)?;
                let no = self.binary_step(key, no)?;
                Ok(format!("if {test} {{ {yes} }} else {{ {no} }}"))
            }
            E::Match(head, _, MatchSource::TryDesugar(_))
                if let E::Call(_, [borrow]) = head.kind
                    && let E::MethodCall(_, edge, [], _) = borrow.kind
                    && let E::Field(base, name) = edge.kind
                    && self.expr_local(base) == Some(key)
                    && self
                        .program
                        .types
                        .binary_edge(self.check.expr_ty(base).peel_refs(), name.name)
                        .is_some()
                    && self.cursor_child(edge, base)
                    && self.writebacks.is_empty()
                    && normalized_signature(self.tcx, self.key)?
                        .output()
                        .ty_adt_def()
                        .is_some_and(|def| {
                            self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                        })
                    && !self.in_closure =>
            {
                let child = self.expr(edge)?;
                Ok(format!(
                    "match move {child} {{ .Some(boxed) => boxed.get().clone(), .None => return .None }}"
                ))
            }
            _ => Err("unsupported binary cursor step".into()),
        }
    }

    pub(super) fn advance_tree_cursor(&mut self, key: hir::HirId, next: &'tcx Expr<'tcx>) -> Code {
        if self
            .branch_node(self.check.expr_ty_adjusted(next).peel_refs())
            .is_some()
        {
            if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, edge) = next.kind
                && let E::Field(base, name) = edge.kind
                && self.branch_cursor_edge(base, name.name) == Some(key)
            {
                let rhs = self.expr(edge)?;
                return Ok(format!("{} = {rhs}", self.local_name(key)));
            }
            let E::Match(_, arms, MatchSource::Normal) = next.kind else {
                return Err("recursive branch choice".into());
            };
            for arm in arms {
                if self.check.expr_ty(arm.body).is_never() {
                    continue;
                }
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, edge) = arm.body.kind
                else {
                    return Err("recursive branch source".into());
                };
                let E::Field(base, name) = edge.kind else {
                    return Err("recursive branch field".into());
                };
                if self.branch_cursor_edge(base, name.name) != Some(key) {
                    return Err("recursive branch origin".into());
                }
            }
            let rhs = self.expr(next)?;
            return Ok(format!("{} = {rhs}", self.local_name(key)));
        }
        if self.binary_node(self.check.expr_ty_adjusted(next).peel_refs()) {
            let value = self.binary_step(key, next)?;
            return Ok(format!("{} = {value}", self.local_name(key)));
        }
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, indexed) = next.kind else {
            return Err("unsupported recursive cursor borrow".into());
        };
        let E::Index(field, at, _) = indexed.kind else {
            return Err("unsupported recursive cursor index".into());
        };
        let node = self.packed_field(field).ok_or("recursive cursor field")?;
        if !matches!(field.kind,E::Field(base, _) if self.expr_local(base) == Some(key))
            || !self.check.expr_ty(at).is_usize()
            || !(self.expr_local(at).is_some() || matches!(at.kind, E::Lit(_)))
        {
            return Err("unsupported recursive cursor step".into());
        }
        let tree = self
            .program
            .types
            .tree(node)
            .ok_or("recursive cursor type")?;
        let item = self.tree_item(node)?;
        let place = self.expr(field)?;
        let local = self.unique_local(format!("baChildren{}", field.hir_id.local_id.as_u32()));
        let index = self.expr(at)?;
        Ok(block(&[
            format!("let {local} = {}<{item}>(mut {place})", tree.open),
            format!("{} = {local}[{index}].clone()", self.local_name(key)),
            "()".into(),
        ]))
    }

    pub(super) fn tree_item(&self, node: Ty<'tcx>) -> Code {
        let ty::Adt(_, args) = node.kind() else {
            return Err("tree owner".into());
        };
        if self.program.types.borrowed(node) {
            return Err("borrowed recursive vector".into());
        }
        self.ty(args.type_at(0))
    }

    pub(super) fn packed_field(&self, expr: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let E::Field(base, field) = expr.kind else {
            return None;
        };
        let node = self.check.expr_ty_adjusted(base).peel_refs();
        let tree = self.program.types.tree(node)?;
        (tree.children == field.name).then_some(node)
    }

    // Length queries don't inspect a payload. split_off moves whole packed
    // subtrees and opens the suffix in vec_index_edit. Only an exclusive
    // argument with no whole-owner uses can also be indexed or extended.
    fn supported_tree_use(&self, field: &Expr<'tcx>, exclusive: bool) -> bool {
        let Some((_, hir::Node::Expr(parent))) = self.tcx.hir_parent_iter(field.hir_id).next()
        else {
            return false;
        };
        match parent.kind {
            E::Index(receiver, index, _) => {
                exclusive && receiver.hir_id == field.hir_id && self.check.expr_ty(index).is_usize()
            }
            E::MethodCall(_, receiver, _, _) if receiver.hir_id == field.hir_id => {
                let Some(id) = self.check.type_dependent_def_id(parent.hir_id) else {
                    return false;
                };
                self.inherent_vec_method(id, &["len", "is_empty", "split_off"])
                    || (exclusive && self.inherent_vec_method(id, &["insert", "push"]))
            }
            _ => false,
        }
    }

    // If the owner itself is used between calls, opening its child vector
    // for the whole body would expose an empty forest. Limit the loan to
    // a single call whose other operands cannot observe the owner.
    fn tree_call(&self, field: &'tcx Expr<'tcx>) -> Option<hir::HirId> {
        let root = self.place_root(field)?;
        let index = *self.origins.get(&root)?;
        let signature = normalized_signature(self.tcx, self.key).ok()?;
        if !matches!(
            signature.inputs().get(index)?.kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) || !self.local_field_place(field)
        {
            return None;
        }
        let simple = |arg: &Expr<'tcx>| {
            matches!(arg.kind, E::Lit(_))
                || self.expr_local(arg).is_some_and(|key| key != root)
                    && self.check.expr_adjustments(arg).is_empty()
        };
        let mut parents = self.tcx.hir_parent_iter(field.hir_id);
        let (_, hir::Node::Expr(parent)) = parents.next()? else {
            return None;
        };
        match parent.kind {
            E::MethodCall(_, receiver, args, _)
                if receiver.hir_id == field.hir_id
                    && self.inherent_vec_method(
                        self.check.type_dependent_def_id(parent.hir_id)?,
                        &["insert"],
                    )
                    && args.iter().all(simple) =>
            {
                Some(parent.hir_id)
            }
            E::Index(base, at, _)
                if base.hir_id == field.hir_id
                    && self.check.expr_ty(at).is_usize()
                    && simple(at) =>
            {
                let (_, hir::Node::Expr(borrow)) = parents.next()? else {
                    return None;
                };
                let E::AddrOf(hir::BorrowKind::Ref, _, _) = borrow.kind else {
                    return None;
                };
                let (_, hir::Node::Expr(call)) = parents.next()? else {
                    return None;
                };
                let E::MethodCall(_, receiver, args, _) = call.kind else {
                    return None;
                };
                let key = self.expr_local(receiver)?;
                if self
                    .check
                    .expr_adjustments(receiver)
                    .iter()
                    .any(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
                {
                    return None;
                }
                (key != root
                    && self.origins.contains_key(&key)
                    && self.fixed_local(receiver)
                    && self.check.type_dependent_def_id(call.hir_id)?.is_local()
                    && !self.program.types.borrowed(self.check.expr_ty(call))
                    && args.iter().any(|arg| arg.hir_id == borrow.hir_id)
                    && args
                        .iter()
                        .all(|arg| arg.hir_id == borrow.hir_id || simple(arg)))
                .then_some(call.hir_id)
            }
            _ => None,
        }
    }

    pub(super) fn scoped_tree_call(
        &mut self,
        call: &'tcx Expr<'tcx>,
        field: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let node = self.packed_field(field).ok_or("recursive vector field")?;
        let tree = self
            .program
            .types
            .tree(node)
            .ok_or("recursive vector field")?;
        let item = self.tree_item(node)?;
        let place = self.expr(field)?;
        let local = self.unique_local(format!("baSubtrees{}", field.hir_id.local_id.as_u32()));
        let open = format!("let {local} = {}<{item}>(mut {place})", tree.open);
        let restore = format!("defer {{ {place} = {}<{item}>(move {local}) }}", tree.pack);
        if self.loan_receivers.contains_key(&field.hir_id) {
            return Err("overlapping recursive vector loan".into());
        }
        self.loan_receivers.insert(field.hir_id, local);
        let result = self.method(call, receiver, args);
        self.loan_receivers.remove(&field.hir_id);
        Ok(block(&[open, restore, result?]))
    }

    // Shared child projections can read an opened snapshot provided the
    // element admits a scalar witness and the borrow ends at a direct call.
    fn shared_tree_use(&self, field: &Expr<'tcx>) -> Option<(hir::HirId, bool)> {
        let mut parents = self.tcx.hir_parent_iter(field.hir_id);
        let (_, hir::Node::Expr(access)) = parents.next()? else {
            return None;
        };
        let (_, hir::Node::Expr(borrow)) = parents.next()? else {
            return None;
        };
        let last = match (access.kind, borrow.kind) {
            (E::Index(base, at, _), E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _))
                if base.hir_id == field.hir_id && self.check.expr_ty(at).is_usize() => false,
            (E::MethodCall(_, base, [], _), E::MethodCall(_, _, [], _))
                if base.hir_id == field.hir_id
                    && self.inherent_slice_method(self.check.type_dependent_def_id(access.hir_id)?, &["last"])
                    && self.real_option_method(self.check.type_dependent_def_id(borrow.hir_id)?, "unwrap") => true,
            _ => return None,
        };
        let (_, hir::Node::Expr(call)) = parents.next()? else {
            return None;
        };
        let E::Call(fun, args) = call.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let index = args.iter().position(|arg| arg.hir_id == borrow.hir_id)?;
        if !id.is_local() || !self.owns_call_result(call) {
            return None;
        }
        let sig = normalized_signature(self.tcx, Key::original(id)).ok()?;
        let ty::Ref(_, node, hir::Mutability::Not) = *self.check.expr_ty(borrow).kind() else {
            return None;
        };
        if !matches!(sig.inputs().get(index)?.kind(), ty::Ref(_, _, hir::Mutability::Not))
            || self.check.expr_ty_adjusted(borrow) != self.check.expr_ty(borrow)
            || node != self.packed_field(field)?
        {
            return None;
        }
        Some((borrow.hir_id, last))
    }

    pub(crate) fn prepare_tree_fields(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
    ) -> Result<(), String> {
        if self.program.functions[&self.key].branch_choice.is_some()
            || (self.program.types.vector_trees.is_empty() && self.program.types.binary_trees.is_empty())
        {
            return Ok(());
        }
        let mut scan = Scan {
            lower: self,
            uses: FieldUses::default(),
        };
        scan.visit_body(body);
        let uses = scan.uses;
        if uses.unsupported {
            return Err("recursive vector destructuring or update".into());
        }
        let mut opened = HashMap::new();
        for (key, reads) in uses.cursors {
            if !uses.captured.contains(&key)
                && matches!(self.tcx.hir_parent_iter(key).next(), Some((_, hir::Node::LetStmt(local))) if local.init.is_some())
                && reads.iter().all(|expr| {
                    if let hir::Node::Expr(parent) =
                        self.tcx.hir_node(self.tcx.parent_hir_id(expr.hir_id))
                        && let E::Let(local) = parent.kind
                        && self
                            .some_binding(local.pat)
                            .is_some_and(|id| uses.captured.contains(&id))
                    {
                        return false;
                    }
                    self.tree_cursor_use(expr)
                })
            {
                self.tree_cursors.insert(key);
            }
        }
        if uses.fields.is_empty() {
            return Ok(());
        }
        let output = normalized_signature(self.tcx, self.key)?.output();
        for field in uses.fields {
            let E::Field(base, name) = field.kind else {
                unreachable!()
            };
            if let E::Path(ref path) = base.kind
                && let Res::Local(key) = self.check.qpath_res(path, base.hir_id)
                && let Some(&index) = self.origins.get(&key)
                && let ty::Ref(_, node, hir::Mutability::Mut) = *self.check.expr_ty(base).kind()
                && let Some(tree) = self.program.types.tree(node)
                && self.fixed_local(base)
                && !uses.whole.contains(&key)
            {
                if self.program.types.borrowed(output) || !self.supported_tree_use(field, true) {
                    return Err("escaping or unsupported recursive vector loan".into());
                }
                let local = match opened.entry(key) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let local = self.unique_local(format!("baSubtrees{index}"));
                        let item = self.tree_item(node)?;
                        let source = &self.program.functions[&self.key].params[index].0;
                        let place = format!("{source}.{}", ident(name));
                        self.prologues
                            .push(format!("let {local} = {}<{item}>(mut {place})", tree.open));
                        self.prologues.push(format!(
                            "defer {{ {place} = {}<{item}>(move {local}) }}",
                            tree.pack
                        ));
                        entry.insert(local)
                    }
                };
                self.loan_receivers.insert(field.hir_id, local.clone());
            } else if let Some(key) = self.expr_local(base)
                && let Some(&index) = self.origins.get(&key)
                && let ty::Ref(_, node, hir::Mutability::Not) = *self.check.expr_ty(base).kind()
                && let Some(tree) = self.program.types.tree(node)
                && self.fixed_local(base)
                && let Some((borrow, last)) = self.shared_tree_use(field)
            {
                let local = match opened.entry(key) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        self.require_tree_snapshot(node, true)?;
                        let local = self.unique_local(format!("baSubtrees{index}"));
                        let rows = self.unique_local(format!("baRows{index}"));
                        let item = self.tree_item(node)?;
                        let source = &self.program.functions[&self.key].params[index].0;
                        self.prologues.push(format!("let {rows} = {source}.{}.clone()", ident(name)));
                        self.prologues.push(format!("let {local} = {}<{item}>(mut {rows})", tree.open));
                        entry.insert(local)
                    }
                };
                if last {
                    self.expr_substitutions.insert(borrow, block(&[
                        format!("assert !{local}.is_empty()"),
                        format!("{local}[{local}.len() - 1u64].clone()"),
                    ]));
                } else {
                    self.loan_receivers.insert(field.hir_id, local.clone());
                }
            } else if self
                .expr_local(base)
                .is_some_and(|key| self.tree_cursors.contains(&key))
            {
                continue;
            } else if let Some(call) = self.tree_call(field) {
                self.tree_call_fields.insert(call, field);
            } else if !self.supported_tree_use(field, false) || !self.local_field_place(field) {
                return Err("unsupported recursive vector projection".into());
            }
        }
        Ok(())
    }
}
