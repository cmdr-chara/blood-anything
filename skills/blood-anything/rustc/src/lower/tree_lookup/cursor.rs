//! A cursor owns a snapshot plus a stack of non-null row identities.
//! Only the stack changes on advance. A yielded identity still denotes
//! the same row after subsequent pops and pushes.
use super::*;
use crate::lower::pointer_cursor::{local, statement};

pub(crate) struct TreeCursor<'tcx> {
    stack: String,
    action: Action<'tcx>,
}

enum Action<'tcx> {
    Start(TreeLookup<'tcx>),
    Advance(NodeTable<'tcx>),
}

impl<'tcx> TreeCursor<'tcx> {
    pub(crate) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [input] = sig.inputs() else { return None };
        let ty::Ref(_, owner, mode) = *input.kind() else {
            return None;
        };
        let iter = if mode.is_mut() { owner } else { sig.output() };
        let ty::Adt(def, args) = *iter.kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || def.repr().packed()
            || def.has_dtor(types.tcx)
        {
            return None;
        }
        let [stack] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let storage = stack.ty(types.tcx, args).skip_normalization();
        let ty::Adt(_, params) = *storage.kind() else {
            return None;
        };
        if !types.global_allocator(params) {
            return None;
        }
        let element = types.vec_element(storage)?;
        let ty::Ref(_, node, hir::Mutability::Not) = *element.kind() else {
            return None;
        };
        let action = if mode.is_mut() {
            if types.option_payload(sig.output())? != element {
                return None;
            }
            Action::Advance(NodeTable::new(types, node)?)
        } else {
            let tree = TreeLookup::header(types, *input)?;
            if tree.rows.pointer != Ty::new_mut_ptr(types.tcx, node) {
                return None;
            }
            Action::Start(tree)
        };
        Some(Self {
            stack: ident(stack.name),
            action,
        })
    }

    fn rows(&self) -> &NodeTable<'tcx> {
        match &self.action {
            Action::Start(tree) => &tree.rows,
            Action::Advance(rows) => rows,
        }
    }

    pub(crate) fn payloads(&self) -> [Ty<'tcx>; 2] {
        [self.rows().key, self.rows().value]
    }

    pub(crate) fn signature(&self) -> (String, String) {
        let state = format!("({}, Vec<u64>)", self.rows().layout);
        match &self.action {
            Action::Start(tree) => (tree.layout.clone(), state),
            Action::Advance(_) => (state, "Option<u64>".into()),
        }
    }

    pub(crate) fn advances(&self) -> bool {
        matches!(self.action, Action::Advance(_))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn tree_cursor_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        cursor: &TreeCursor<'tcx>,
    ) -> Option<String> {
        let owner = binding(body.params[0].pat)?;
        let name = &self.program.functions[&self.key].params[0].0;
        match &cursor.action {
            Action::Start(tree) => self.tree_cursor_start(body, owner, name, cursor, tree),
            Action::Advance(rows) => self.tree_cursor_advance(body, owner, name, cursor, rows),
        }
    }

    fn stack_operation(
        &self,
        call: &'tcx Expr<'tcx>,
        iter: hir::HirId,
        cursor: &TreeCursor<'tcx>,
        op: &str,
    ) -> Option<&'tcx [Expr<'tcx>]> {
        let E::MethodCall(_, stack, args, _) = call.kind else {
            return None;
        };
        let E::Field(base, field) = stack.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        (self.expr_local(base)? == iter
            && ident(field.name) == cursor.stack
            && builtin_reborrow(self.check.expr_adjustments(base))
            && self.inherent_vec_method(method, &[op]))
        .then_some(args)
    }

    // Both loops must push the current pointer before following exactly
    // one raw link. Derive that link separately at each call site.
    fn push_chain(
        &self,
        walk: &'tcx Expr<'tcx>,
        cursor: &TreeCursor<'tcx>,
        iter: hir::HirId,
        at: hir::HirId,
    ) -> Option<String> {
        let pointer = cursor.rows().pointer;
        let branch = self.pointer_loop(strip(walk), at, pointer)?;
        let ([push], step) = last(branch)? else {
            return None;
        };
        let [item] = self.stack_operation(statement(push)?, iter, cursor, "push")? else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, node) = item.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, ptr) = node.kind else {
            return None;
        };
        let E::Assign(place, link, _) = step.kind else {
            return None;
        };
        if self.expr_local(ptr)? != at
            || self.expr_local(place)? != at
            || !builtin_reborrow(self.check.expr_adjustments(item))
        {
            return None;
        }
        self.tree_field(link, at, pointer)
    }

    fn tree_cursor_start(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        owner: hir::HirId,
        name: &str,
        cursor: &TreeCursor<'tcx>,
        tree: &TreeLookup<'tcx>,
    ) -> Option<String> {
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let ([init, root, walk], result) = last(outer)? else {
            return None;
        };
        let (iter, state) = local(init)?;
        let E::Struct(_, [field], hir::StructTailExpr::None) = state.kind else {
            return None;
        };
        let E::Call(ctor, []) = field.expr.kind else {
            return None;
        };
        let ty::FnDef(new, _) = *self.check.expr_ty(ctor).kind() else {
            return None;
        };
        let (at, first) = local(root)?;
        let E::Field(base, link) = first.kind else {
            return None;
        };
        if self.expr_local(result)? != iter
            || self.expr_local(base)? != owner
            || ident(link.name) != tree.root
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || !matches!(ctor.kind, E::Path(_))
            || !self.inherent_vec_method(new, &["new"])
        {
            return None;
        }
        let child = self.push_chain(statement(walk)?, cursor, iter, at)?;
        let nodes = format!("{name}.1");
        let stack = self.unique_local("baStack".into());
        let index = self.unique_local("baIndex".into());
        let row = self.unique_local("baRow".into());
        Some(block(&[
            format!("let {stack} = Vec.new<u64>()"),
            format!("let {index} = {name}.0.{}", tree.root),
            format!("assert {index} <= {nodes}.len()"),
            tree.rows.validate(&nodes, &row),
            descend(&index, &stack, &nodes, &child),
            format!("({nodes}.clone(), {stack})"),
        ]))
    }

    fn tree_cursor_advance(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        iter: hir::HirId,
        name: &str,
        cursor: &TreeCursor<'tcx>,
        rows: &NodeTable<'tcx>,
    ) -> Option<String> {
        let E::Match(pop, [some, none], MatchSource::Normal) = direct_tail(body.value)?.kind else {
            return None;
        };
        let [] = self.stack_operation(pop, iter, cursor, "pop")? else {
            return None;
        };
        let node = self.some_binding(some.pat)?;
        let E::Block(hit, None) = some.body.kind else {
            return None;
        };
        let ([start, walk], result) = last(hit)? else {
            return None;
        };
        let (at, first) = local(start)?;
        let E::Field(base, link) = first.kind else {
            return None;
        };
        let E::Call(ctor, [value]) = result.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(ctor).kind() else {
            return None;
        };
        if some.guard.is_some()
            || none.guard.is_some()
            || !self.none_pattern(none.pat)
            || !loan_option_none(self.tcx, self.check.raw, none.body)
            || self.expr_local(base)? != node
            || self.check.expr_ty(first) != rows.pointer
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || self.expr_local(value)? != node
            || !matches!(ctor.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionSome)
        {
            return None;
        }
        let child = self.push_chain(statement(walk)?, cursor, iter, at)?;
        let nodes = format!("{name}.0");
        let stack = format!("{name}.1");
        let row = self.unique_local("baRow".into());
        let index = self.unique_local("baIndex".into());
        let popped = self.unique_local("baPopped".into());
        let hit = block(&[
            format!(
                "let {index} = {nodes}[{popped} - 1u64].{}",
                ident(link.name)
            ),
            descend(&index, &stack, &nodes, &child),
            format!("Option<u64>.Some({popped})"),
        ]);
        Some(block(&[
            rows.validate(&nodes, &row),
            format!(
                "for {row} in 0u64..{stack}.len() {{ assert {stack}[{row}] > 0u64 && {stack}[{row}] <= {nodes}.len() }}"
            ),
            format!(
                "match (try {stack}.pop()).ok() {{ .Some({popped}) => {hit}, .None => Option<u64>.None }}"
            ),
        ]))
    }
}

fn descend(index: &str, stack: &str, nodes: &str, link: &str) -> String {
    let body = block(&[
        format!("{stack}.push({index})"),
        format!("{index} = {nodes}[{index} - 1u64].{link}"),
    ]);
    format!("while {index} != 0u64 {body}")
}
