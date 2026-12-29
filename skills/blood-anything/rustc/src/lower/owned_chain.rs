//! Fold construction and consumption of private, iteratively drained links.
//! Only the owner changes representation. Never materialize a fake Box or
//! expose the backing storage as an Option place.
use super::*;
use crate::LangItem;
use crate::program::local_path_binding;
use crate::types::owned_chain::{Chain, binding, last};
use hir::intravisit::Visitor;

impl<'tcx> Lower<'_, 'tcx> {
    fn chain_place(&self, field: &Expr<'tcx>) -> Option<(Chain<'tcx>, hir::HirId, String)> {
        let E::Field(base, name) = field.kind else {
            return None;
        };
        let types = &self.program.types;
        let owner = self.check.expr_ty_adjusted(base).ty_adt_def()?;
        let chain = *types.owned_chains.get(&owner.did())?;
        // Only references are erased on the Blood side. A Box around the
        // owner, unlike the internal link, would need a separate projection.
        if self.check.expr_ty(base).peel_refs().ty_adt_def() != Some(owner) {
            return None;
        }
        let root = types.chain_field(self.check.hir(), field, chain.head)?;
        let place = format!("{}.{}", self.bindings.get(&root)?, ident(name.name));
        Some((chain, root, place))
    }

    fn chain_insert(
        &mut self,
        stmts: &[hir::Stmt<'tcx>],
        assign: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::Assign(dest, rhs, _) = assign.kind else {
            return None;
        };
        let (chain, root, place) = self.chain_place(dest)?;
        let E::Call(some, [value]) = rhs.kind else {
            return None;
        };
        let ty::FnDef(ctor, _) = *self.check.expr_ty(some).kind() else {
            return None;
        };
        if !matches!(some.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(ctor), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(ctor), LangItem::OptionSome)
        {
            return None;
        }
        // Follow the single ownership edge, with or without a temporary.
        let boxed = match stmts {
            [] => value,
            [stmt] => {
                let StmtKind::Let(local) = stmt.kind else {
                    return None;
                };
                if local.els.is_some()
                    || local_path_binding(self.check.hir(), value)? != binding(local.pat)?
                {
                    return None;
                }
                local.init?
            }
            _ => return None,
        };
        let E::Call(fun, [record]) = boxed.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_)) || !self.tcx.is_diagnostic_item(sym::box_new, id) {
            return None;
        }
        let E::Struct(_, [left, right], hir::StructTailExpr::None) = record.kind else {
            return None;
        };
        let node = self.check.expr_ty(record).ty_adt_def()?;
        let field = |f: &hir::ExprField<'_>| {
            node.non_enum_variant().fields[self.check.field_index(f.hir_id)].did
        };
        let (link, data) = if field(left) == chain.next {
            (left, right)
        } else {
            (right, left)
        };
        if field(link) != chain.next || field(data) != chain.payload
            || self.program.types.taken_field(self.check.hir(), link.expr, chain.head)? != root
            // No code may observe the interval where the old head is detached.
            || !matches!(data.expr.kind, E::Path(_))
            || local_path_binding(self.check.hir(), data.expr).is_none()
            || !self.check.expr_adjustments(data.expr).is_empty()
        {
            return None;
        }
        let E::MethodCall(_, source, _, _) = link.expr.kind else {
            return None;
        };
        self.chain_uses.extend([source.hir_id, dest.hir_id]);
        Some(
            self.value(data.expr)
                .map(|value| format!("{place}.push({value})")),
        )
    }

    fn chain_remove(
        &mut self,
        subject: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Option<Code> {
        let E::MethodCall(_, source, [], _) = subject.kind else {
            return None;
        };
        let (chain, root, place) = self.chain_place(source)?;
        let types = &self.program.types;
        if types.taken_field(self.check.hir(), subject, chain.head)? != root {
            return None;
        }
        let [a, b] = arms else { return None };
        let (some, none) = if self.none_pattern(a.pat) {
            (b, a)
        } else {
            (a, b)
        };
        if !self.none_pattern(none.pat) || none.guard.is_some() || some.guard.is_some() {
            return None;
        }
        let node = self.some_binding(some.pat)?;
        let E::Block(success, None) = some.body.kind else {
            return None;
        };
        let [restore] = success.stmts else {
            return None;
        };
        let StmtKind::Semi(assignment) = restore.kind else {
            return None;
        };
        let E::Assign(dest, next, _) = assignment.kind else {
            return None;
        };
        if types.chain_field(self.check.hir(), dest, chain.head)? != root
            || types.chain_field(self.check.hir(), next, chain.next)? != node
        {
            return None;
        }
        let tail = success.expr?;
        let payload = match tail.kind {
            E::Call(fun, [arg]) if matches!(fun.kind, E::Path(_)) => {
                let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
                    return None;
                };
                if !matches!(self.tcx.def_kind(id), DefKind::Ctor(..)) {
                    return None;
                }
                arg
            }
            _ => tail,
        };
        if types.chain_field(self.check.hir(), payload, chain.payload)? != node
            || !self.check.expr_adjustments(payload).is_empty()
        {
            return None;
        }
        self.chain_uses.extend([source.hir_id, dest.hir_id]);
        // Lower both arms through the normal Result/error and effects paths.
        let value = self.unique_local("baPayload".into());
        self.expr_substitutions
            .insert(payload.hir_id, value.clone());
        let present = self.expr(tail);
        self.expr_substitutions.remove(&payload.hir_id);
        Some(present.and_then(|present| {
            let empty = self.expr(none.body)?;
            Ok(format!(
                "match (try {place}.pop()) {{ .Ok({value}) => {present}, .Err(_) => {empty} }}"
            ))
        }))
    }

    // rustc may reborrow the reference when passing it to Some.
    // A coercion or user-defined dereference could select another place.
    fn chain_reborrow(&self, expr: &Expr<'tcx>, mode: hir::Mutability) -> bool {
        matches!((self.check.expr_ty(expr).kind(), self.check.expr_ty_adjusted(expr).kind()),
            (ty::Ref(_, a, m), ty::Ref(_, b, n)) if a == b && *m == mode && *n == mode)
            && self.check.expr_adjustments(expr).iter().all(|adjustment| {
                matches!(
                    adjustment.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
    }

    pub(crate) fn chain_view_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        mode: hir::Mutability,
    ) -> Code {
        let reason = "unproven chain view";
        let [param] = body.params else {
            return Err(reason.into());
        };
        let root = binding(param.pat).ok_or(reason)?;
        let tail = crate::program::direct_tail(body.value).ok_or(reason)?;
        if let E::Match(subject, arms, MatchSource::Normal) = tail.kind {
            let place = self
                .chain_head_view(root, subject, arms, mode)
                .ok_or(reason)?;
            let len = self.unique_local("baLength".into());
            let view = match mode {
                hir::Mutability::Not => format!("{place}[{len} - 1..{len}]"),
                hir::Mutability::Mut => format!("{place}.slice_mut({len} - 1, {len})"),
            };
            return Ok(block(&[
                format!("let {len} = {place}.len()"),
                format!("if {len} == 0 {{ return .None }}"),
                format!(".Some({view})"),
            ]));
        }

        // Only a direct reborrow can forward the original owner's lifetime.
        let arg = match tail.kind {
            E::MethodCall(_, arg, [], _) => arg,
            E::Call(fun, [arg])
                if matches!(fun.kind, E::Path(_))
                    && matches!(self.check.expr_ty(fun).kind(), ty::FnDef(..)) =>
            {
                arg
            }
            _ => return Err(reason.into()),
        };
        if self.expr_local(arg) != Some(root) || !self.chain_reborrow(arg, mode) {
            return Err(reason.into());
        }
        self.loan_claimed = mode == hir::Mutability::Mut;
        let code = self.expr(tail)?;
        if self.loan_claimed
            || !matches!(self.calls.as_slice(), [call]
            if self.program.functions.get(&call.target).is_some_and(|f| f.chain_view == Some(mode)))
        {
            return Err("unproven chain view callee".into());
        }
        Ok(block(&[code]))
    }

    fn chain_head_view(
        &mut self,
        root: hir::HirId,
        subject: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
        mode: hir::Mutability,
    ) -> Option<String> {
        let E::MethodCall(_, source, [], _) = subject.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(subject.hir_id)?;
        let (chain, owner, place) = self.chain_place(source)?;
        let expected = match mode {
            hir::Mutability::Not => "as_ref",
            hir::Mutability::Mut => "as_mut",
        };
        if owner != root
            || !self.is_option_method(method)
            || self.tcx.item_name(method).as_str() != expected
        {
            return None;
        }
        let [a, b] = arms else { return None };
        let (some, none) = if self.none_pattern(a.pat) {
            (b, a)
        } else {
            (a, b)
        };
        if some.guard.is_some()
            || none.guard.is_some()
            || !self.none_pattern(none.pat)
            || !crate::program::loan_option_none(self.tcx, self.check.hir(), none.body)
        {
            return None;
        }
        let node = self.some_binding(some.pat)?;
        let E::Call(fun, [borrow]) = some.body.kind else {
            return None;
        };
        let ty::FnDef(ctor, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, access, field) = borrow.kind else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(ctor), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(ctor), LangItem::OptionSome)
            || access != mode
            || !self.chain_reborrow(borrow, mode)
            || self
                .program
                .types
                .chain_field(self.check.hir(), field, chain.payload)?
                != node
        {
            return None;
        }
        self.chain_uses.insert(source.hir_id);
        Some(place)
    }

    pub(super) fn chain_expr(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let types = &self.program.types;
        match e.kind {
            E::Block(b, None) => {
                let (prefix, tail) = last(b)?;
                let code = self.chain_insert(prefix, tail)?;
                Some(code.map(|line| block(&[line])))
            }
            E::Assign(..) => self.chain_insert(&[], e),
            E::Match(subject, arms, MatchSource::Normal) => self.chain_remove(subject, arms),
            E::MethodCall(_, field, [], _) => {
                let (_, _, place) = self.chain_place(field)?;
                let id = self.check.type_dependent_def_id(e.hir_id)?;
                if !types.is_option_method(id) {
                    return None;
                }
                let code = match self.tcx.item_name(id).as_str() {
                    "is_none" => format!("{place}.is_empty()"),
                    "is_some" => format!("!{place}.is_empty()"),
                    _ => return None,
                };
                self.chain_uses.insert(field.hir_id);
                Some(Ok(code))
            }
            E::Struct(_, [field], hir::StructTailExpr::None)
                if types
                    .owned_chains
                    .contains_key(&self.check.expr_ty(e).ty_adt_def()?.did())
                    && crate::program::loan_option_none(self.tcx, self.check.hir(), field.expr) =>
            {
                self.chain_uses.insert(e.hir_id);
                Some(
                    self.constructor_name(e)
                        .map(|name| format!("{name} {{ {}: [] }}", ident(field.ident.name))),
                )
            }
            _ => None,
        }
    }

    pub(crate) fn drain_body(&self) -> Option<String> {
        let chain = self
            .program
            .types
            .owned_chains
            .values()
            .find(|c| c.destructor == self.id)?;
        let name = &self.program.functions[&self.key].params[0].0;
        let place = format!("{name}.{}", ident(self.tcx.item_name(chain.head)));
        Some(block(&[format!(
            "while !{place}.is_empty() {{ let _ = (try {place}.pop()).ok() }}"
        )]))
    }

    // Alternate place, pattern and closure lowerings can bypass expr().
    // Account for every use of the private representation before emission.
    pub(crate) fn valid_chain_uses(&self, body: &'tcx hir::Body<'tcx>) -> bool {
        let types = &self.program.types;
        if types.owned_chains.is_empty()
            || types.owned_chains.values().any(|c| c.destructor == self.id)
        {
            return true;
        }
        let mut scan = CheckUses {
            lower: self,
            valid: true,
        };
        scan.visit_body(body);
        scan.valid
    }
}

struct CheckUses<'a, 'tcx> {
    lower: &'a Lower<'a, 'tcx>,
    valid: bool,
}

impl<'tcx> Visitor<'tcx> for CheckUses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        let owner = match expr.kind {
            E::Field(base, _) => self.lower.check.expr_ty_adjusted_opt(base),
            E::Struct(..) => self.lower.check.node_type_opt(expr.hir_id),
            E::Closure(c) => {
                self.visit_body(self.lower.tcx.hir_body(c.body));
                return;
            }
            _ => None,
        };
        if let Some(def) = owner.and_then(|ty| ty.ty_adt_def())
            && self
                .lower
                .program
                .types
                .owned_chains
                .contains_key(&def.did())
            && !self.lower.chain_uses.contains(&expr.hir_id)
        {
            self.valid = false;
        }
        intravisit::walk_expr(self, expr);
    }

    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        if matches!(pat.kind, PatKind::Struct(..))
            && let Some(ty) = self.lower.check.node_type_opt(pat.hir_id)
            && let Some(def) = ty.peel_refs().ty_adt_def()
            && self
                .lower
                .program
                .types
                .owned_chains
                .contains_key(&def.did())
        {
            self.valid = false;
        }
        intravisit::walk_pat(self, pat);
    }
}
