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
    unsupported: bool,
}

struct Scan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    uses: FieldUses<'tcx>,
}

impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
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
    fn branch_node(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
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
        (self.binary_node(node) && self.program.types.private_tree_node(def)).then_some(node)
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

    // Require the standard Box-to-inner AsRef coercion and the actual
    // Vec::push receiver. A custom conversion may run arbitrary code.
    pub(super) fn branch_push_source(&self, push: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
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

    // The popped snapshot may start a new traversal or be passed on as
    // an Option. No other borrow, address observation or capture is valid.
    fn popped_branch_use(&self, base: &Expr<'tcx>) -> bool {
        let hir::Node::Expr(parent) = self.tcx.parent_hir_node(base.hir_id) else {
            return false;
        };
        match parent.kind {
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
            E::Call(callee, [arg]) if arg.hir_id == base.hir_id => {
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

    // Only a Box update or a shared snapshot consumed by a direct call
    // can pass through the private representation. A mutable projection
    // into a temporary would discard the caller's write.
    // A `?` inside an argument evaluation leaves the enclosing block early.
    // The boundary conversion cannot span such an exit because the place
    // would stay emptied while the caller still observes it.
    // A never-typed expression anywhere in an argument diverges: panic!,
    // unreachable! or a call to a diverging function. After divergence the
    // writeback never runs, and whether the emptied state is observable
    // depends on the host intercepting the panic — unproven, so the
    // conversion is rejected. Detection is by rustc's never type, not by
    // any macro or function name.
    pub(super) fn has_never_expr(&self, expr: &Expr<'tcx>) -> bool {
        struct NeverScan<'r, 't> {
            check: &'r rustc_middle::ty::TypeckResults<'t>,
            found: bool,
        }
        impl<'v, 'r, 't> intravisit::Visitor<'v> for NeverScan<'r, 't> {
            fn visit_expr(&mut self, expr: &'v Expr<'v>) {
                if self.check.expr_ty_adjusted(expr).is_never() {
                    self.found = true;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = NeverScan {
            check: self.check.raw,
            found: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, expr);
        scan.found
    }

    pub(super) fn has_try_desugar(&self, expr: &Expr<'tcx>) -> bool {
        struct TryScan {
            found: bool,
        }
        impl<'v> intravisit::Visitor<'v> for TryScan {
            fn visit_expr(&mut self, expr: &'v Expr<'v>) {
                // `?` desugars to a match; explicit return/break/continue in
                // an argument would escape with the place emptied exactly the
                // same way. Closures cannot escape their own body, so their
                // interiors are skipped.
                if matches!(expr.kind, E::Closure(_)) {
                    return;
                }
                if let E::Match(_, _, hir::MatchSource::TryDesugar(_)) = expr.kind {
                    self.found = true;
                }
                if matches!(expr.kind, E::Ret(..) | E::Break(..) | E::Continue(..)) {
                    self.found = true;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = TryScan { found: false };
        // visit_expr on the expression itself: walk_expr alone would only
        // descend into the children, missing a top-level `?` match.
        intravisit::Visitor::visit_expr(&mut scan, expr);
        scan.found
    }

    // The place behind a mutable branch borrow already stores packed rows
    // when its final projection is a binary edge field: node children are
    // rows in the struct representation, while wrapper roots and plain
    // locals keep the materialized option.
    pub(super) fn rows_represented_place(&self, arg: &Expr<'tcx>) -> bool {
        let place = if let E::AddrOf(_, _, inner) = arg.kind {
            inner
        } else {
            arg
        };
        // A forward of the caller's own rows parameter reaches the callee in
        // the same representation: the place is a reference or dereference
        // chain rooting at a parameter binding whose declared Rust type is a
        // mutable branch borrow. Converting again would misunderstand the
        // rows as a materialized option.
        let mut cursor = place;
        loop {
            match cursor.kind {
                E::Unary(UnOp::Deref, inner) | E::DropTemps(inner) | E::Use(inner, _) => {
                    cursor = inner
                }
                _ => break,
            }
        }
        if let E::Path(ref path) = cursor.kind
            && let Res::Local(key) = self.check.qpath_res(path, cursor.hir_id)
        {
            let body = self.tcx.hir_body_owned_by(self.id.expect_local());
            for param in body.params {
                if let hir::PatKind::Binding(_, binding, _, _) = param.pat.kind
                    && binding == key
                {
                    let param_ty = self.check.pat_ty(param.pat);
                    if self.program.types.branch_rows_mut(param_ty).is_some() {
                        return true;
                    }
                }
            }
        }
        let E::Field(base, field) = place.kind else {
            return false;
        };
        // The base may still type as the Box when the field access is
        // reached through a builtin autoderef: the erased representation is
        // the payload struct, so peel the box as well as the references.
        let mut node = self.check.expr_ty_adjusted(base).peel_refs();
        if let ty::Adt(def, args) = node.kind()
            && def.is_box()
        {
            node = args.type_at(0);
        }
        self.program.types.binary_edge(node, field.name).is_some()
    }

    // The edge field is the direct target of a mutable borrow passed as a
    // call argument whose parameter is representationally the packed rows:
    // the rows place must reach the callee untouched, since the writeback
    // discipline of mutable parameters is the propagation channel.
    pub(super) fn rows_param_borrow(&self, edge: &Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(edge.hir_id);
        let Some((_, hir::Node::Expr(parent))) = parents.next() else {
            return false;
        };
        if !matches!(parent.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, target)
            if target.hir_id == edge.hir_id)
        {
            return false;
        }
        let Some((_, hir::Node::Expr(call))) = parents.next() else {
            return false;
        };
        let E::Call(fun, cargs) = call.kind else {
            return false;
        };
        let Some(position) = cargs.iter().position(|arg| arg.hir_id == parent.hir_id) else {
            return false;
        };
        let ty::FnDef(id, fn_args) = self.check.expr_ty(fun).kind() else {
            return false;
        };
        // The callee parameter must be an exact mutable branch borrow in the
        // caller's own instantiation: a shared reference cannot propagate
        // the rows writeback and is not the same representation.
        let sig = self.tcx.fn_sig(*id).instantiate(self.tcx, fn_args.skip_binder());
        let sig = sig.skip_binder();
        let Some(input) = sig.inputs().get(position) else {
            return false;
        };
        self.program.types.branch_rows_mut(*input).is_some()
    }

    // Whether the base types as a Box of a recognized binary tree node.
    // The rows representation erases exactly this box into the plain struct,
    // so field writes through it are direct data movement with no box
    // indirection — unlike a real Box, which blood cannot project into.
    fn binary_tree_box_base(&self, base: &Expr<'tcx>) -> bool {
        let mut node = self.check.expr_ty_adjusted(base).peel_refs();
        if let ty::Adt(def, args) = node.kind()
            && def.is_box()
        {
            node = args.type_at(0);
        }
        if let ty::Adt(def, _) = node.kind() {
            self.program.types.binary_trees.contains_key(&def.did())
        } else {
            false
        }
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
            E::Assign(lhs, ..) if lhs.hir_id == edge.hir_id => {
                self.box_copy_adjustment(base) || self.binary_tree_box_base(base)
            }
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
                self.check
                    .type_dependent_def_id(parent.hir_id)
                    .is_some_and(|id| {
                        self.is_option_method(id) && self.tcx.item_name(id).as_str() == "take"
                    })
                    && (self.box_copy_adjustment(base)
                        || self.rows_represented_place(edge))
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, _)
                if matches!(parent.kind, E::AddrOf(_, _, target) if target.hir_id == edge.hir_id) =>
            {
                self.rows_param_borrow(edge)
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

    pub(crate) fn prepare_tree_fields(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
    ) -> Result<(), String> {
        if self.program.types.vector_trees.is_empty() && self.program.types.binary_trees.is_empty()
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
