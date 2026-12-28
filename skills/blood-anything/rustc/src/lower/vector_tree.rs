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
    unsupported: bool,
}

struct Scan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    uses: FieldUses<'tcx>,
}

impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        if let PatKind::Struct(_, fields, _) = pat.kind
            && let Some(tree) = self
                .lower
                .program
                .types
                .tree(self.lower.check.pat_ty(pat).peel_refs())
            && fields.iter().any(|field| field.ident.name == tree.children)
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
                }
                self.visit_body(lower.tcx.hir_body(closure.body));
            }
            E::Path(ref path) if let Res::Local(key) = lower.check.qpath_res(path, expr.hir_id) => {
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
                    .is_some() =>
            {
                self.uses.unsupported = true;
            }
            E::Field(..) if lower.packed_field(expr).is_some() => self.uses.fields.push(expr),
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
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
        if self.program.types.vector_trees.is_empty() {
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
            } else if let Some(call) = self.tree_call(field) {
                self.tree_call_fields.insert(call, field);
            } else if !self.supported_tree_use(field, false) || !self.local_field_place(field) {
                return Err("unsupported recursive vector projection".into());
            }
        }
        Ok(())
    }
}
