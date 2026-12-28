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
                if lower.reads_rebindable_ref(expr)
                    && lower
                        .program
                        .types
                        .tree(lower.check.expr_ty(expr).peel_refs())
                        .is_some()
                {
                    self.uses.cursors.entry(key).or_default().push(expr);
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
        self.require_tree_snapshot(self.check.expr_ty_adjusted(expr).peel_refs())?;
        let child = self.expr(edge)?;
        Ok(Some(format!(
            "(match move {child} {{ .Some(boxed) => boxed, .None => {{ assert false }} }})"
        )))
    }

    // Only a Box update or a shared snapshot consumed by a direct call
    // can pass through the private representation. A mutable projection
    // into a temporary would discard the caller's write.
    fn binary_edge_use(&self, edge: &Expr<'tcx>, base: &Expr<'tcx>) -> bool {
        if self.expr_local(base).is_none() {
            return false;
        }
        let mut parents = self.tcx.hir_parent_iter(edge.hir_id);
        let Some((_, hir::Node::Expr(parent))) = parents.next() else {
            return false;
        };
        match parent.kind {
            E::Assign(lhs, ..) if lhs.hir_id == edge.hir_id => self.box_copy_adjustment(base),
            E::MethodCall(_, receiver, [], _) if receiver.hir_id == edge.hir_id => {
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
                let Some((_, hir::Node::Expr(call))) = parents.next() else {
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
        match parent.kind {
            E::Assign(x, ..) => x.hir_id == expr.hir_id,
            E::MethodCall(_, receiver, [], _) => {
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

    pub(super) fn start_tree_cursor(
        &mut self,
        key: hir::HirId,
        node: Ty<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = init.kind else {
            return Err("recursive cursor origin".into());
        };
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
        self.require_tree_snapshot(node)?;
        let value = self.expr(place)?;
        lines.push(format!(
            "let {}: {} = ({value}).clone()",
            self.local_name(key),
            self.ty(node)?
        ));
        Ok(())
    }

    fn require_tree_snapshot(&mut self, node: Ty<'tcx>) -> Result<(), String> {
        let ty::Adt(_, args) = node.kind() else {
            return Err("recursive cursor type".into());
        };
        let item = args.type_at(0);
        if !self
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

    pub(super) fn advance_tree_cursor(&mut self, key: hir::HirId, next: &'tcx Expr<'tcx>) -> Code {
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
        if uses.fields.is_empty() {
            return Ok(());
        }
        let mut opened = HashMap::new();
        for (key, reads) in uses.cursors {
            if !uses.captured.contains(&key)
                && matches!(self.tcx.hir_parent_iter(key).next(), Some((_, hir::Node::LetStmt(local))) if local.init.is_some())
                && reads.iter().all(|expr| self.tree_cursor_use(expr))
            {
                self.tree_cursors.insert(key);
            }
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
