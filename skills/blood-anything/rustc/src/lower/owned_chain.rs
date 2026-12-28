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
            E::Struct(_, [field], hir::StructTailExpr::None)
                if self.program.types.chain_iter(self.check.expr_ty(e).ty_adt_def()?.did()).is_some() =>
            {
                let chain = self.program.types.chain_iter(self.check.expr_ty(e).ty_adt_def()?.did())?;
                let E::MethodCall(_, place, [], _) = field.expr.kind else {
                    return None;
                };
                let method = self.check.type_dependent_def_id(field.expr.hir_id)?;
                if !self.program.types.is_option_method(method)
                    || self.tcx.item_name(method).as_str() != "as_deref"
                {
                    return None;
                }
                let root = types.chain_field(self.check.raw, place, chain.head)?;
                // The snapshot copies the flat payload buffer while the
                // shared borrow makes mutation impossible. That copy is only
                // exact for payloads rustc proves bitwise-copyable (scalars
                // here): anything else could carry interior sharing the flat
                // copy would duplicate, so the machine stays unsupported.
                let element = self.check.instantiate(chain.element);
                // Only scalar payloads are admissible: their clone is the
                // bitwise copy rustc guarantees, with no user-observable
                // behavior. Any other Copy type may carry a manual or
                // derived Clone whose proof would require field-by-field
                // body analysis; refuse them conservatively.
                let copyable =
                    element.is_numeric() || element.is_bool() || element.is_char();
                if !copyable {
                    return None;
                }
                let owner = self.bindings.get(&root)?.clone();
                let name = ident(self.tcx.item_name(chain.head));
                self.chain_uses.insert(place.hir_id);
                Some(Ok(format!("{owner}.{name}.clone()")))
            }
            _ => None,
        }
    }

    // The Iterator::next body of a chain iterator advances the shared
    // cursor and copies the payload out of the node. The erased machine is
    // the owned snapshot copy itself, so advancing is a pop from the back
    // (the head end) and the payload comes with it: one exact operation.
    // Only the canonical `self.next.map(|node| { self.next = ...; &node.elem })`
    // shape proves the order; anything else keeps the body unsupported.
    pub(crate) fn chain_iter_next_body(&self, body: &'tcx hir::Body<'tcx>) -> Option<String> {
        let owner_impl = self.tcx.impl_of_assoc(self.id)?;
        let self_ty = self.tcx.type_of(owner_impl).instantiate_identity().skip_normalization();
        let iter_adt = self_ty.ty_adt_def()?;
        let chain = self.program.types.chain_iter(iter_adt.did())?;
        if self.tcx.item_name(self.id).as_str() != "next" {
            return None;
        }
        // The impl reference is the witness rustc used for this body: a
        // chain iterator body only exists inside its Iterator impl.
        if !matches!(self.tcx.def_kind(owner_impl), DefKind::Impl { of_trait: true }) {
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
        // proven; the payload copy is inert data either way. A plain body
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
        let [self_param] = body.params else { return None };
        let self_hir = binding(self_param.pat)?;
        let E::Field(self_base, _) = receiver.kind else {
            return None;
        };
        if local_path_binding(self.check.raw, self_base) != Some(self_hir) {
            return None;
        }
        let E::Closure(closure) = closure.kind else {
            return None;
        };
        let closure_body = self.tcx.hir_body(closure.body);
        let [node_param] = closure_body.params else { return None };
        let node_hir = binding(node_param.pat)?;
        let E::Block(closure_block, None) = closure_body.value.kind else {
            return None;
        };
        let [reseat] = closure_block.stmts else { return None };
        let yield_expr = closure_block.expr?;
        let (StmtKind::Semi(assign) | StmtKind::Expr(assign)) = reseat.kind else {
            return None;
        };
        let E::Assign(dest, source, _) = assign.kind else {
            return None;
        };
        // The destination is the cursor field on self again; the source is
        // the node link observed through as_deref, and the yield is the
        // payload behind a shared reference. Rebinding details are proven
        // by the types: payload and link fields come from the chain proof.
        let E::Field(dest_base, _) = dest.kind else {
            return None;
        };
        if local_path_binding(self.check.raw, dest_base) != Some(self_hir) {
            return None;
        }
        // Both cursor field accesses must be the iterator's only field,
        // proven by the single-field struct shape in chain_iter.
        if self.check.field_index(receiver.hir_id) != self.check.field_index(dest.hir_id) {
            return None;
        }
        let E::MethodCall(_, link_place, [], _) = source.kind else {
            return None;
        };
        let as_deref = self.check.type_dependent_def_id(source.hir_id)?;
        if !self.program.types.is_option_method(as_deref)
            || self.tcx.item_name(as_deref).as_str() != "as_deref"
        {
            return None;
        }
        // The link source must be exactly the chain's next field read off
        // the closure parameter: field DefId and binding HirId together,
        // so a different field or an interposed compute cannot pass.
        let E::Field(link_base, _) = link_place.kind else {
            return None;
        };
        {
            let owner = self.check.expr_ty_adjusted(link_base).ty_adt_def()?;
            let index = self.check.field_index(link_place.hir_id);
            // Receiver autoref adjustments are part of the proven as_deref
            // call itself, not an interposed effect; the interposition that
            // matters is excluded by the direct field-on-binding shape.
            if owner.non_enum_variant().fields[index].did != chain.next
                || local_path_binding(self.check.raw, link_base) != Some(node_hir)
            {
                return None;
            }
        }
        // The yield is the shared reference to the payload: after erasure
        // the copy of inert scalar data is the same observation.
        let E::AddrOf(_, _, payload_inner) = yield_expr.kind else {
            return None;
        };
        let E::Field(payload_base, _) = payload_inner.kind else {
            return None;
        };
        {
            let owner = self.check.expr_ty_adjusted(payload_base).ty_adt_def()?;
            let index = self.check.field_index(payload_inner.hir_id);
            // Only builtin derefs may carry the path to the field: an
            // overloaded Deref runs user code with arbitrary effects, and
            // only the reference-to-node autoderef is inert by construction.
            let overloaded = self
                .check
                .expr_adjustments(payload_base)
                .iter()
                .any(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))));
            if owner.non_enum_variant().fields[index].did != chain.payload
                || local_path_binding(self.check.raw, payload_base) != Some(node_hir)
                || !self.check.expr_adjustments(payload_inner).is_empty()
                || overloaded
            {
                return None;
            }
        }
        let name = &self.program.functions[&self.key].params[0].0;
        Some(block(&[format!("(try {name}.pop()).ok()")]))
    }

    // A read-only peek observes the head payload without mutation: in the
    // owned vector representation the head is the last element, so the
    // exact observation is the copy of the inert scalar at the end. The
    // proof mirrors the next machine: as_ref on the chain head field of the
    // self parameter, the node binding is the Some arm pattern itself, and
    // the payload field is the chain's own payload by DefId.
    pub(crate) fn chain_peek_body(&mut self, body: &'tcx hir::Body<'tcx>) -> Option<String> {
        // The method must be inherent on the chain owner itself, resolved
        // by rustc through the impl type — never by name or module.
        let owner_impl = self.tcx.impl_of_assoc(self.id)?;
        let self_ty = self.tcx.type_of(owner_impl).instantiate_identity().skip_normalization();
        let owner_adt = self_ty.ty_adt_def()?;
        let chain = self
            .program
            .types
            .owned_chains
            .values()
            .find(|c| self.tcx.parent(c.head) == owner_adt.did())
            .copied()?;
        let element = self.check.instantiate(chain.element);
        if !(element.is_numeric() || element.is_bool() || element.is_char()) {
            return None;
        }
        // The signature must preserve the borrow exactly as rustc resolved
        // it: a shared self receiver — a mutable one would expose mutation
        // of the chain interior — and a return of Option behind a shared
        // reference to the payload element. Any other shape is a different
        // observation entirely.
        let sig = self.tcx.fn_sig(self.id).instantiate_identity().skip_binder();
        let [self_ty, ..] = sig.inputs() else { return None };
        if !matches!(self_ty.kind(), ty::Ref(_, _, hir::Mutability::Not)) {
            return None;
        }
        let ty::Adt(ret_option, ret_args) = *sig.output().kind() else {
            return None;
        };
        if !self.tcx.is_lang_item(ret_option.did(), crate::LangItem::Option) {
            return None;
        }
        let ty::Ref(_, ret_element, hir::Mutability::Not) = *ret_args.type_at(0).kind() else {
            return None;
        };
        if self.check.instantiate(ret_element) != element {
            return None;
        }
        let [self_param] = body.params else { return None };
        let self_hir = binding(self_param.pat)?;
        // A plain body block around the match carries no meaning of its own.
        let mut value = body.value;
        while let E::Block(inner, None) = value.kind {
            let Some(([], tail)) = last(inner) else {
                break;
            };
            value = tail;
        }
        let E::Match(scrutinee, arms, hir::MatchSource::Normal) = value.kind else {
            return None;
        };
        let E::MethodCall(_, head_place, [], _) = scrutinee.kind else {
            return None;
        };
        let as_ref = self.check.type_dependent_def_id(scrutinee.hir_id)?;
        if !self.program.types.is_option_method(as_ref)
            || self.tcx.item_name(as_ref).as_str() != "as_ref"
        {
            return None;
        }
        let E::Field(self_base, _) = head_place.kind else {
            return None;
        };
        if local_path_binding(self.check.raw, self_base) != Some(self_hir) {
            return None;
        }
        {
            let owner = self.check.expr_ty_adjusted(self_base).ty_adt_def()?;
            let index = self.check.field_index(head_place.hir_id);
            if owner.non_enum_variant().fields[index].did != chain.head {
                return None;
            }
        }
        // Arm order is fixed by the source shape: the empty case yields the
        // None constructor path exactly, the occupied case binds the node.
        let [none_arm, some_arm] = arms else { return None };
        // A guard can run arbitrary effects before either arm, so even one
        // that looks inert is unproven.
        if none_arm.guard.is_some() || some_arm.guard.is_some() {
            return None;
        }
        // The empty arm pattern itself must be the None constructor,
        // resolved by rustc to the variant: a wildcard or plain binding
        // also matches the occupied case and would answer empty on a full
        // chain, which rustc accepts but is never the peek observation.
        let PatKind::Expr(none_pat_expr) = none_arm.pat.kind else {
            return None;
        };
        let PatExprKind::Path(ref none_pat_path) = none_pat_expr.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), none_pat_ctor) =
            self.check.qpath_res(none_pat_path, none_pat_expr.hir_id)
        else {
            return None;
        };
        if !self.tcx.is_lang_item(self.tcx.parent(none_pat_ctor), crate::LangItem::OptionNone) {
            return None;
        }
        // The empty arm body must be the None variant constructor itself,
        // resolved by rustc — a user constant or function merely returning
        // Option is not the empty observation.
        let E::Path(ref none_path) = none_arm.body.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), none_ctor) =
            self.check.qpath_res(none_path, none_arm.body.hir_id)
        else {
            return None;
        };
        if !self.tcx.is_lang_item(self.tcx.parent(none_ctor), crate::LangItem::OptionNone) {
            return None;
        }
        // The occupied arm pattern is the Some variant itself carrying
        // exactly one plain binding, resolved by rustc as the variant ctor.
        let PatKind::TupleStruct(some_qpath, [node_pat], _) = some_arm.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), some_pat_ctor) =
            self.check.qpath_res(&some_qpath, some_arm.pat.hir_id)
        else {
            return None;
        };
        if !self.tcx.is_lang_item(self.tcx.parent(some_pat_ctor), crate::LangItem::OptionSome) {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::NONE, node_hir, _, None) = node_pat.kind else {
            return None;
        };
        let E::Call(callee, [payload_ref]) = some_arm.body.kind else {
            return None;
        };
        // The constructor must be Option's Some itself, resolved by rustc —
        // never a same-named local function.
        let E::Path(ref some_path) = callee.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), some_out_ctor) =
            self.check.qpath_res(some_path, callee.hir_id)
        else {
            return None;
        };
        if !self.tcx.is_lang_item(self.tcx.parent(some_out_ctor), crate::LangItem::OptionSome) {
            return None;
        }
        // The borrow must be shared: a mutable reborrow would expose
        // mutation of the chain interior, never a read-only observation.
        let E::AddrOf(_, hir::Mutability::Not, payload_inner) = payload_ref.kind else {
            return None;
        };
        let E::Field(payload_base, _) = payload_inner.kind else {
            return None;
        };
        {
            let owner = self.check.expr_ty_adjusted(payload_base).ty_adt_def()?;
            let index = self.check.field_index(payload_inner.hir_id);
            if owner.non_enum_variant().fields[index].did != chain.payload
                || local_path_binding(self.check.raw, payload_base) != Some(node_hir)
                || !self.check.expr_adjustments(payload_inner).is_empty()
            {
                return None;
            }
        }
        // Every proof is concluded: only now does the head access register
        // as a proven use, so a body that fails any later gate keeps the
        // scan conservative.
        self.chain_uses.insert(head_place.hir_id);
        let name = &self.program.functions[&self.key].params[0].0;
        let place = format!("{name}.{}", ident(self.tcx.item_name(chain.head)));
        Some(block(&[format!(
            "match {place}.is_empty() {{ true => .None, false => .Some({place}[{place}.len() - 1]) }}"
        )]))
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
