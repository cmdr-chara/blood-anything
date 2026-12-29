//! A mutable borrow chosen by a condition is a scoped slot. Keep the
//! discriminant until the slot is repacked, even if a call changes a value
//! read by the condition. Neither arm can observe the detached parent.
use super::*;
use hir::intravisit::Visitor;

pub(super) struct Selected<'tcx> {
    pub fields: [hir::HirId; 2],
    names: [String; 2],
    base: &'tcx Expr<'tcx>,
    condition: &'tcx Expr<'tcx>,
    slot: hir::HirId,
    choice: hir::HirId,
    child: hir::HirId,
    some: &'tcx Expr<'tcx>,
    none: &'tcx Expr<'tcx>,
}

struct ArmUses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    node: Ty<'tcx>,
    child: hir::HirId,
    store: Option<hir::HirId>,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for ArmUses<'_, '_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        let check = &lower.check;
        match expr.kind {
            E::MethodCall(_, receiver, args, _)
                if lower.expr_local(receiver) == Some(self.child) =>
            {
                let ty = check.expr_ty(expr);
                let shared = matches!(
                    check.expr_ty_adjusted(receiver).kind(),
                    ty::Ref(_, _, hir::Mutability::Not)
                );
                // Only a recursive read can forward the enclosing
                // function's copied Option<&T> result from a snapshot.
                let copied = shared
                    && check.type_dependent_def_id(expr.hir_id) == Some(lower.id)
                    && lower.program.types.option_payload(ty).is_some_and(|t| {
                        matches!(*t.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                        if matches!(self.node.kind(), ty::Adt(_, args) if args.type_at(0) == inner))
                    });
                self.invalid |= !matches!(check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, inner, _) if *inner == self.node)
                    || !check
                        .type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| id.is_local())
                    || !(ty.is_unit() || ty.is_primitive() || copied);
                for arg in args {
                    self.visit_expr(arg);
                }
                return;
            }
            E::Assign(place, value, _)
                if let Some(slot) = self.store
                    && let E::Unary(UnOp::Deref, target) = place.kind
                    && lower.expr_local(target) == Some(slot) =>
            {
                self.visit_expr(value);
                return;
            }
            E::Path(_) if let Some(id) = lower.expr_local(expr) => {
                self.invalid |= id == self.child || Some(id) == self.store;
            }
            E::Closure(c) if let Some(captures) = lower.tcx.upvars_mentioned(c.def_id) => {
                self.invalid |= captures.contains_key(&self.child)
                    || self.store.is_some_and(|key| captures.contains_key(&key));
            }
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn branch_arms(
        &self,
        arms: &'tcx [hir::Arm<'tcx>],
        node: Ty<'tcx>,
        slot: Option<hir::HirId>,
    ) -> Option<(hir::HirId, &'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let [a, b] = arms else { return None };
        let (some, none) = if self.none_pattern(a.pat) {
            (b, a)
        } else {
            (a, b)
        };
        if some.guard.is_some() || none.guard.is_some() || !self.none_pattern(none.pat) {
            return None;
        }
        let pat = self.some_payload(some.pat)?;
        let PatKind::Binding(_, child, _, None) = pat.kind else {
            return None;
        };
        let mut uses = ArmUses {
            lower: self,
            node,
            child,
            store: None,
            invalid: false,
        };
        uses.visit_expr(some.body);
        if let Some(key) = slot {
            let mut scan = KeyUseScan {
                check: &self.check,
                key,
                found: false,
            };
            scan.visit_expr(some.body);
            if scan.found {
                return None;
            }
            uses.store = slot;
            uses.visit_expr(none.body);
        }
        (!uses.invalid).then_some((child, some.body, none.body))
    }

    pub(super) fn shared_branch_match(&self, choice: &'tcx Expr<'tcx>, base: &Expr<'tcx>) -> bool {
        let E::Match(_, arms, MatchSource::Normal) = choice.kind else {
            return false;
        };
        let ty::Ref(_, node, hir::Mutability::Not) = *self.check.expr_ty(base).kind() else {
            return false;
        };
        let ty::Adt(_, args) = *node.kind() else {
            return false;
        };
        let item = args.type_at(0);
        self.fixed_local(base)
            && (matches!(item.kind(), ty::Param(_))
                || scalar_default(item).is_some() && !wide_int(item))
            && self.check.expr_ty_adjusted(base) == node
            && self.branch_arms(arms, node, None).is_some()
    }

    pub(super) fn selected_slot(&self, block: &'tcx hir::Block<'tcx>) -> Option<Selected<'tcx>> {
        let StmtKind::Let(local) = block.stmts.last()?.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, slot, _, None) = local.pat.kind else {
            return None;
        };
        let E::If(condition, yes, Some(no)) = local.init?.kind else {
            return None;
        };
        let choice = block.expr?;
        let E::Match(head, arms, MatchSource::Normal) = choice.kind else {
            return None;
        };
        if local.els.is_some()
            || self.expr_local(head)? != slot
            || !self.check.expr_ty(choice).is_unit()
        {
            return None;
        }
        let field = |arm: &'tcx Expr<'tcx>| {
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, edge) =
                crate::program::direct_tail(arm)?.kind
            else {
                return None;
            };
            let E::Field(base, name) = edge.kind else {
                return None;
            };
            let ty::Ref(_, node, hir::Mutability::Mut) = *self.check.expr_ty(base).kind() else {
                return None;
            };
            self.program.types.binary_edge(node, name.name)?;
            let key = self.expr_local(base)?;
            (self.origins.contains_key(&key)
                && self.fixed_local(base)
                && self.check.expr_ty_adjusted(base) == node)
                .then_some((edge.hir_id, ident(name), base, key, node))
        };
        let (first, left, base, key, node) = field(yes)?;
        let (second, right, _, other, _) = field(no)?;
        if key != other
            || left == right
            || self.branch_node(self.check.expr_ty(head).peel_refs())? != node
        {
            return None;
        }
        let mut scan = KeyUseScan {
            check: &self.check,
            key,
            found: false,
        };
        scan.visit_expr(choice);
        if scan.found {
            return None;
        }
        let (child, some, none) = self.branch_arms(arms, node, Some(slot))?;
        Some(Selected {
            fields: [first, second],
            names: [left, right],
            base,
            condition,
            slot,
            choice: choice.hir_id,
            child,
            some,
            none,
        })
    }

    pub(super) fn emit_selected_slot(&mut self, selected: Selected<'tcx>) -> Code {
        let Selected {
            names: [left, right],
            base,
            condition,
            slot,
            choice,
            child,
            some,
            none,
            ..
        } = selected;
        let node = self.check.expr_ty_adjusted(base);
        let ty::Adt(def, args) = *node.kind() else {
            return Err("branch owner".into());
        };
        if matches!(args.type_at(0).kind(), ty::Param(_)) {
            let storage = self.tcx.mk_args(&[args.type_at(0).into()]);
            self.method_witnesses
                .push((rustc_span::Symbol::intern("std.Storable"), storage));
        }
        let tree = &self.program.types.binary_trees[&def.did()];
        let item = self.tree_item(node)?;
        let open = &tree.open;
        let pack = &tree.pack;
        let owner = self.expr(base)?;
        let name = self.local_name(slot);
        let child_name = self.local_name(child);
        let serial = slot.local_id.as_u32();
        let selector = self.unique_local(format!("baSelect{serial}"));
        let boxed = self.unique_local(format!("baBoxed{serial}"));
        let test = self.expr(condition)?;
        self.erased_boxes.insert(child);
        let yes = self.expr(some)?;
        let no = self.expr(none)?;
        let update = block(&[
            format!("let {child_name} = {boxed}.take()"),
            format!("defer {name} = .Some(std.Box.new({child_name}))"),
            yes,
        ]);
        self.expr_substitutions.insert(choice, format!(
            "match move std.mem.replace(mut {name}, .None) {{ .Some({boxed}) => {update}, .None => {no} }}"
        ));
        let open = |field: &str| format!("{open}<{item}>(mut {owner}.{field})");
        let restore = |field: &str| format!("{owner}.{field} = {pack}<{item}>(move {name})");
        Ok([
            format!("let {selector} = {test}"),
            format!(
                "let {name} = if {selector} {{ {} }} else {{ {} }}",
                open(&left),
                open(&right)
            ),
            format!(
                "defer {{ if {selector} {{ {} }} else {{ {} }} }}",
                restore(&left),
                restore(&right)
            ),
        ]
        .join("\n"))
    }
}
