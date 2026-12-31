//! A mutable Option loan followed by a tail match on a second Option.
//! Detach each payload exactly once and use nested defers to put them
//! back, including on early return. A reset of the outer slot wins.
use super::*;
use hir::intravisit::Visitor;

struct SlotUses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    owner: hir::HirId,
    outer: rustc_span::Symbol,
    record: hir::HirId,
    inner: rustc_span::Symbol,
    vacant: bool,
    invalid: bool,
    resets: Vec<hir::HirId>,
    init: Option<(hir::HirId, &'tcx Expr<'tcx>)>,
}

impl<'tcx> Visitor<'tcx> for SlotUses<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        match e.kind {
            E::Assign(place, rhs, _)
                if let E::Field(base, field) = place.kind
                    && lower.expr_local(base) == Some(self.owner)
                    && field.name == self.outer
                    && let E::Path(ref qpath) = rhs.kind
                    && let Res::Def(DefKind::Ctor(..), ctor) =
                        lower.check.qpath_res(qpath, rhs.hir_id)
                    && lower
                        .tcx
                        .is_lang_item(lower.tcx.parent(ctor), crate::LangItem::OptionNone) =>
            {
                self.resets.push(e.hir_id);
                return;
            }
            // In the vacant arm, clone_from on None is exactly a clone.
            // No other access to the slot is permitted while it is detached.
            E::MethodCall(_, place, [source], _)
                if self.vacant
                    && self.init.is_none()
                    && let E::Field(base, field) = place.kind
                    && lower.expr_local(base) == Some(self.record)
                    && field.name == self.inner
                    && let Some(method) = lower.check.type_dependent_def_id(e.hir_id)
                    && lower.clone_from_method() == Some(method)
                    && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, value) =
                        source.kind
                    && lower.expr_local(value).is_some()
                    && lower.check.expr_ty(value) == lower.check.expr_ty(place) =>
            {
                self.init = Some((e.hir_id, value));
                self.visit_expr(value);
                return;
            }
            E::Field(base, field)
                if lower.expr_local(base) == Some(self.record) && field.name != self.inner =>
            {
                return;
            }
            E::Path(_)
                if lower
                    .expr_local(e)
                    .is_some_and(|id| id == self.owner || id == self.record) =>
            {
                self.invalid = true;
            }
            E::Closure(closure) => {
                self.invalid |=
                    lower
                        .tcx
                        .upvars_mentioned(closure.def_id)
                        .is_some_and(|captures| {
                            captures.contains_key(&self.owner)
                                || captures.contains_key(&self.record)
                        });
            }
            E::Loop(..) if self.vacant => self.invalid = true,
            _ => {}
        }
        intravisit::walk_expr(self, e);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn nested_option_tail(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let [stmt] = b.stmts else { return Ok(None) };
        let StmtKind::Let(local) = stmt.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(None);
        };
        let Some(init) = local.init else {
            return Ok(None);
        };
        let E::Match(branch, _, MatchSource::TryDesugar(_)) = init.kind else {
            return Ok(None);
        };
        let E::Call(_, [as_mut]) = branch.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, slot, [], _) = as_mut.kind else {
            return Ok(None);
        };
        let E::Field(root, outer) = slot.kind else {
            return Ok(None);
        };
        let Some(owner) = self.expr_local(root) else {
            return Ok(None);
        };
        let Some(tail) = b.expr else { return Ok(None) };
        let E::Match(subject, [some, none], MatchSource::Normal) = tail.kind else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, nested) = subject.kind else {
            return Ok(None);
        };
        let E::Field(base, inner) = nested.kind else {
            return Ok(None);
        };
        let Some(payload) = self.some_binding(some.pat) else {
            return Ok(None);
        };
        let Some(item) = self
            .program
            .types
            .option_payload(self.check.expr_ty(nested))
        else {
            return Ok(None);
        };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if local.els.is_some()
            || !matches!(body.value.kind, E::Block(root, _) if root.hir_id == b.hir_id)
            || !body.params.iter().any(|p| p.pat.hir_id == owner)
            || !matches!(
                self.check.expr_ty(root).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
            || !self.builtin_projection(slot)
            || !self.builtin_projection(nested)
            || !self
                .check
                .type_dependent_def_id(as_mut.hir_id)
                .is_some_and(|id| self.real_option_method(id, "as_mut"))
            || !matches!(self.check.expr_ty(init).kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                if self.program.types.option_payload(self.check.expr_ty(slot)) == Some(*inner))
            || self.check.expr_ty_adjusted(init) != self.check.expr_ty(init)
            || self.expr_local(base) != Some(key)
            || self.check.pat_binding_modes().get(payload) != Some(&hir::BindingMode::REF_MUT)
            || !self.none_pattern(none.pat)
            || some.guard.is_some()
            || none.guard.is_some()
            || self.program.types.vec_element(item).is_none()
            || self
                .program
                .types
                .option_payload(self.check.expr_ty(tail))
                .is_none()
            || self.program.types.borrowed(self.check.expr_ty(tail))
        {
            return Ok(None);
        }
        let mut uses = SlotUses {
            lower: self,
            owner,
            record: key,
            outer: outer.name,
            inner: inner.name,
            vacant: false,
            invalid: false,
            resets: Vec::new(),
            init: None,
        };
        uses.visit_expr(some.body);
        uses.vacant = true;
        uses.visit_expr(none.body);
        if uses.invalid {
            return Err("untracked nested Option access".into());
        }
        let (resets, init) = (uses.resets, uses.init);
        let place = self.expr(slot)?;
        let record = self.local_name(key);
        self.bindings.insert(key, record.clone());
        let child = self.expr(nested)?;
        let values = self.local_name(payload);
        self.bindings.insert(payload, values.clone());
        let cleared = self.unique_local("baCleared".into());
        for site in resets {
            self.expr_substitutions
                .insert(site, format!("{cleared} = true"));
        }
        if let Some((site, value)) = init {
            let input = self.expr(value)?;
            let cloned = self.structural_witness_clone(input, self.check.expr_ty(nested), 0)?;
            self.expr_substitutions
                .insert(site, format!("{child} = {cloned}"));
        }
        let yes = self.expr(some.body)?;
        let no = self.expr(none.body)?;
        Ok(Some(block(&[
            format!(
                "let {record} = match move std.mem.replace(mut {place}, .None) {{ .Some(v) => v, .None => return .None }}"
            ),
            format!("let {cleared}: bool = false"),
            format!("defer {{ if !{cleared} {{ {place} = .Some({record}) }} }}"),
            format!(
                "match move std.mem.replace(mut {child}, .None) {{ .Some({values}) => {{ defer {{ {child} = .Some({values}) }}\n{yes} }}, .None => {no} }}"
            ),
        ])))
    }
}
