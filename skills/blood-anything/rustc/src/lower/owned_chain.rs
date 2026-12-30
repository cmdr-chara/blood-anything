//! Fold construction and consumption of private, iteratively drained links.
//! Owners and shared cursors use flat storage. Never materialize a fake Box or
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
        let root = types.chain_field(self.check.raw, field, chain.head)?;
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
                    || local_path_binding(self.check.raw, value)? != binding(local.pat)?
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
            || self.program.types.taken_field(self.check.raw, link.expr, chain.head)? != root
            // No code may observe the interval where the old head is detached.
            || !matches!(data.expr.kind, E::Path(_))
            || local_path_binding(self.check.raw, data.expr).is_none()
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
        if types.taken_field(self.check.raw, subject, chain.head)? != root {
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
        if types.chain_field(self.check.raw, dest, chain.head)? != root
            || types.chain_field(self.check.raw, next, chain.next)? != node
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
        if types.chain_field(self.check.raw, payload, chain.payload)? != node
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
            || !crate::program::loan_option_none(self.tcx, self.check.raw, none.body)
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
                .chain_field(self.check.raw, field, chain.payload)?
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
                    && crate::program::loan_option_none(self.tcx, self.check.raw, field.expr) =>
            {
                self.chain_uses.insert(e.hir_id);
                Some(
                    self.constructor_name(e)
                        .map(|name| format!("{name} {{ {}: [] }}", ident(field.ident.name))),
                )
            }
            // Iterator construction over the shared chain: the only field is
            // the head link observed through as_deref. The erased machine is
            // an owned copy of the flat payload buffer, exact because the
            // shared borrow forbids any mutation during the cursor lifetime.
            // Pop order is iteration order since the head sits at the back.
            E::Struct(_, [field], hir::StructTailExpr::None) => {
                let iter_ty = self.check.expr_ty(e);
                let ty::Adt(iter_adt, iter_args) = *iter_ty.kind() else {
                    return None;
                };
                let E::MethodCall(_, place, [], _) = field.expr.kind else {
                    return None;
                };
                let method = self.check.type_dependent_def_id(field.expr.hir_id)?;
                if !self.program.types.is_option_method(method)
                    || self.tcx.item_name(method).as_str() != "as_deref"
                {
                    return None;
                }
                let (chain, _, owner) = self.chain_place(place)?;
                let iter = types.chain_iters.get(&iter_adt.did())?;
                if iter.mode.is_mut() || iter.chain.head != chain.head {
                    return None;
                }
                let element = iter
                    .element
                    .instantiate(self.tcx, iter_args)
                    .skip_normalization();
                // A generic snapshot requires Copy and Freeze at each use.
                // A structural Copy alone could hide an alias of a Cell.
                if matches!(element.kind(), ty::Param(_)) {
                    if let Err(reason) = self.require_cursor_payload(element, true) {
                        return Some(Err(reason));
                    }
                } else if !(element.is_numeric() || element.is_bool() || element.is_char()) {
                    return None;
                }
                self.chain_uses.extend([e.hir_id, place.hir_id]);
                Some(Ok(format!("{owner}.clone()")))
            }
            _ => None,
        }
    }

    pub(crate) fn mutable_cursor_body(&mut self, body: &'tcx hir::Body<'tcx>) -> Code {
        if let Some(start) = self.mutable_chain_start(body) {
            return Ok(start);
        }
        // Direct forwarding preserves the cursor's lender. Each call to
        // next borrows the cursor, so a second step with a live slot is
        // deliberately outside this representation.
        let reason = "unproven mutable chain cursor";
        let tail = crate::program::direct_tail(body.value).ok_or(reason)?;
        let E::MethodCall(_, arg, [], _) = tail.kind else {
            return Err(reason.into());
        };
        let root = binding(body.params[0].pat).ok_or(reason)?;
        if self.expr_local(arg) != Some(root)
            || !self.chain_reborrow(arg, hir::Mutability::Mut)
            || !self.check.expr_adjustments(tail).is_empty()
        {
            return Err(reason.into());
        }
        let code = self.expr(tail)?;
        if !matches!(self.calls.as_slice(), [call]
            if self.program.functions.get(&call.target).is_some_and(|f| f.chain_cursor))
        {
            return Err(reason.into());
        }
        Ok(block(&[code]))
    }

    fn mutable_chain_start(&mut self, body: &'tcx hir::Body<'tcx>) -> Option<String> {
        let [param] = body.params else { return None };
        let tail = crate::program::direct_tail(body.value)?;
        let E::Struct(_, [field], hir::StructTailExpr::None) = tail.kind else {
            return None;
        };
        let id = self.check.expr_ty(tail).ty_adt_def()?.did();
        let types = &self.program.types;
        let iter = types.chain_iters.get(&id)?;
        let E::MethodCall(_, place, [], _) = field.expr.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(field.expr.hir_id)?;
        let (chain, root, owner) = self.chain_place(place)?;
        if !iter.mode.is_mut()
            || chain.head != iter.chain.head
            || root != binding(param.pat)?
            || !types.is_option_method(method)
            || self.tcx.item_name(method).as_str() != "as_deref_mut"
            || !self.check.expr_adjustments(field.expr).is_empty()
        {
            return None;
        }
        self.chain_uses.extend([tail.hir_id, place.hir_id]);
        let size = self.unique_local("baRemaining".into());
        Some(block(&[
            format!("let {size} = {owner}.len()"),
            format!("({owner}.slice_mut(0, {size}), {size})"),
        ]))
    }

    // Shared cursors pop a payload from their snapshot. Mutable cursors
    // take the node reference and lend its payload in the original storage.
    // Both require the same advance to the immediate successor.
    pub(crate) fn chain_iter_next_body(&mut self, body: &'tcx hir::Body<'tcx>) -> Option<String> {
        let owner_impl = self.tcx.impl_of_assoc(self.id)?;
        let self_ty = self
            .tcx
            .type_of(owner_impl)
            .instantiate_identity()
            .skip_normalization();
        let iter_adt = self_ty.ty_adt_def()?;
        let types = &self.program.types;
        let iter = types.chain_iters.get(&iter_adt.did())?;
        if self.tcx.item_name(self.id).as_str() != "next" {
            return None;
        }
        // The impl reference is the witness rustc used for this body: a
        // chain iterator body only exists inside its Iterator impl.
        if !matches!(
            self.tcx.def_kind(owner_impl),
            DefKind::Impl { of_trait: true }
        ) {
            return None;
        }
        let tr = self
            .tcx
            .impl_trait_ref(owner_impl)
            .instantiate_identity()
            .skip_normalization()
            .def_id;
        if !self.tcx.is_lang_item(tr, crate::LangItem::Iterator) {
            return None;
        }
        // Shape proof: the tail expression is a map over the cursor field
        // whose closure reseats the cursor to the node link and yields the
        // payload reference. Only the exact order of the canonical loop is
        // proven. A plain body
        // block around the expression carries no meaning of its own.
        let mut value = body.value;
        while let E::Block(inner, None) = value.kind {
            let Some(([], tail)) = last(inner) else {
                break;
            };
            value = tail;
        }
        let E::MethodCall(_, receiver, [closure], _) = value.kind else {
            return None;
        };
        let map_id = self.check.type_dependent_def_id(value.hir_id)?;
        if !self.program.types.is_option_method(map_id)
            || self.tcx.item_name(map_id).as_str() != "map"
        {
            return None;
        }
        // Every binding is verified by HirId, never by shape alone: the
        // receiver base must be exactly the self parameter of this body,
        // and every node mention must be the closure's own parameter, so no
        // interposed call or side effect can hide inside the machine step.
        let [self_param] = body.params else {
            return None;
        };
        let self_hir = binding(self_param.pat)?;
        let cursor = if iter.mode.is_mut() {
            if !self.program.functions[&self.key].chain_cursor
                || types.taken_field(self.check.raw, receiver, iter.field)? != self_hir
            {
                return None;
            }
            let E::MethodCall(_, cursor, [], _) = receiver.kind else {
                return None;
            };
            cursor
        } else {
            if types.chain_field(self.check.raw, receiver, iter.field)? != self_hir {
                return None;
            }
            receiver
        };
        let E::Closure(closure) = closure.kind else {
            return None;
        };
        let closure_body = self.tcx.hir_body(closure.body);
        let [node_param] = closure_body.params else {
            return None;
        };
        let node_hir = binding(node_param.pat)?;
        let E::Block(closure_block, None) = closure_body.value.kind else {
            return None;
        };
        let [reseat] = closure_block.stmts else {
            return None;
        };
        let yield_expr = closure_block.expr?;
        let (StmtKind::Semi(assign) | StmtKind::Expr(assign)) = reseat.kind else {
            return None;
        };
        let E::Assign(dest, source, _) = assign.kind else {
            return None;
        };
        // The destination is the cursor field on self again; the source is
        // the node link observed through as_deref, and the yield is the
        // payload behind the corresponding reference. Rebinding details are proven
        // by the types: payload and link fields come from the chain proof.
        if types.chain_field(self.check.raw, dest, iter.field)? != self_hir {
            return None;
        }
        let E::MethodCall(_, link_place, [], _) = source.kind else {
            return None;
        };
        let as_deref = self.check.type_dependent_def_id(source.hir_id)?;
        let borrow = if iter.mode.is_mut() {
            "as_deref_mut"
        } else {
            "as_deref"
        };
        if !self.program.types.is_option_method(as_deref)
            || self.tcx.item_name(as_deref).as_str() != borrow
        {
            return None;
        }
        // A field behind an overloaded dereference can invoke user code.
        // Require both paths to refer directly to the node binding.
        let E::AddrOf(hir::BorrowKind::Ref, mode, payload) = yield_expr.kind else {
            return None;
        };
        if mode != iter.mode
            || types.chain_field(self.check.raw, link_place, iter.chain.next)? != node_hir
            || types.chain_field(self.check.raw, payload, iter.chain.payload)? != node_hir
            || !self.check.expr_adjustments(payload).is_empty()
            || !self.check.expr_adjustments(yield_expr).is_empty()
        {
            return None;
        }
        self.chain_uses.extend([cursor.hir_id, dest.hir_id]);
        let name = &self.program.functions[&self.key].params[0].0;
        if iter.mode.is_mut() {
            // The head is last. Advance before lending that slot. Never
            // remove it from the owner's storage or copy the payload.
            return Some(block(&[
                format!("if {name}.1 == 0 {{ return .None }}"),
                format!("{name}.1 -= 1"),
                if self.check.expr_ty(body.value).has_non_region_param() {
                    format!(".Some(({name}.0, {name}.1))")
                } else {
                    format!(".Some({name}.0[{name}.1..{name}.1 + 1])")
                },
            ]));
        }
        Some(block(&[format!("(try {name}.pop()).ok()")]))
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
            && (self
                .lower
                .program
                .types
                .owned_chains
                .contains_key(&def.did())
                || self
                    .lower
                    .program
                    .types
                    .chain_iters
                    .contains_key(&def.did()))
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
            && (self
                .lower
                .program
                .types
                .owned_chains
                .contains_key(&def.did())
                || self
                    .lower
                    .program
                    .types
                    .chain_iters
                    .contains_key(&def.did()))
        {
            self.valid = false;
        }
        intravisit::walk_pat(self, pat);
    }
}
