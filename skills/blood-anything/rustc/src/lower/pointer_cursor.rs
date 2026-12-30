//! Shared boundary for snapshot-backed iterators over raw pointer structures.
use super::tree_lookup::TreeCursor;
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::{Types, owned_chain::binding};
mod levels;
pub(super) use levels::LevelSearch;
use levels::Levels;

pub(crate) enum PointerCursor<'tcx> {
    Tree(TreeCursor<'tcx>),
    Levels(Levels<'tcx>),
}

impl<'tcx> PointerCursor<'tcx> {
    pub(crate) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        TreeCursor::input(types, sig)
            .map(Self::Tree)
            .or_else(|| Levels::input(types, sig).map(Self::Levels))
    }

    pub(crate) fn payloads(&self) -> [Ty<'tcx>; 2] {
        match self {
            Self::Tree(tree) => tree.payloads(),
            Self::Levels(levels) => levels.rows.payloads,
        }
    }

    pub(crate) fn signature(&self) -> (String, String) {
        match self {
            Self::Tree(tree) => tree.signature(),
            Self::Levels(levels) => (levels.layout.clone(), levels.output.clone()),
        }
    }

    pub(crate) fn advances(&self) -> bool {
        match self {
            Self::Tree(tree) => tree.advances(),
            Self::Levels(levels) => levels.header.is_none(),
        }
    }
}

pub(super) fn local<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<(hir::HirId, &'tcx Expr<'tcx>)> {
    let StmtKind::Let(var) = stmt.kind else {
        return None;
    };
    if var.els.is_some() {
        return None;
    }
    Some((binding(var.pat)?, var.init?))
}

pub(super) fn statement<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    match stmt.kind {
        StmtKind::Expr(expr) | StmtKind::Semi(expr) => Some(expr),
        _ => None,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn raw_null_test(
        &self,
        null: &Expr<'tcx>,
        cursor: hir::HirId,
        pointer: Ty<'tcx>,
    ) -> Option<()> {
        let link = self.raw_null_receiver(null, pointer)?;
        (self.expr_local(link)? == cursor).then_some(())
    }

    pub(super) fn raw_null_receiver(
        &self,
        null: &Expr<'tcx>,
        pointer: Ty<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, link, [], _) = null.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(null.hir_id)?;
        if self.check.expr_ty(link) != pointer
            || method.is_local()
            || self.tcx.crate_name(method.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(method).is_some()
            || self.tcx.item_name(method).as_str() != "is_null"
        {
            return None;
        }
        Some(link)
    }

    pub(crate) fn pointer_cursor_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        cursor: &PointerCursor<'tcx>,
    ) -> Option<String> {
        let owner = binding(body.params[0].pat)?;
        let name = &self.program.functions[&self.key].params[0].0;
        if let Some(tail) = direct_tail(body.value)
            && let E::MethodCall(_, arg, [], _) | E::Call(_, [arg]) = tail.kind
            && self.expr_local(arg) == Some(owner)
            && builtin_reborrow(self.check.expr_adjustments(arg))
            && !matches!(tail.kind, E::Call(fun, _) if !matches!(fun.kind, E::Path(_)))
        {
            let code = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let callee = self.program.functions.get(&call.target)?;
            return (callee.pointer_cursor.as_ref()?.signature() == cursor.signature())
                .then(|| block(&[code]));
        }
        match cursor {
            PointerCursor::Tree(tree) => self.tree_cursor_body(body, tree),
            PointerCursor::Levels(levels) => self.levels_body(body, owner, name, levels),
        }
    }
}
