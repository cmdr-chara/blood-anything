//! A private chain whose destructor only detaches successive links can
//! store its payloads in a flat buffer, with the head at the back. This
//! preserves iterative destruction even for chains deeper than the stack.
use super::Types;
use crate::LangItem;
use crate::program::local_path_binding;
use hir::{Expr, ExprKind as E, HirId, PatKind, StmtKind, def::DefKind, def::Res, def_id::DefId};
use rustc_middle::ty::{self, Ty, TypeckResults};

#[derive(Clone, Copy)]
pub(crate) struct Chain<'tcx> {
    pub element: Ty<'tcx>,
    pub head: DefId,
    pub next: DefId,
    pub payload: DefId,
    pub destructor: DefId,
}

#[derive(Clone, Copy)]
pub(crate) struct ChainIter<'tcx> {
    pub chain: Chain<'tcx>,
    pub field: DefId,
    pub mode: hir::Mutability,
    pub element: ty::EarlyBinder<'tcx, Ty<'tcx>>,
}

pub(crate) fn binding(pat: &hir::Pat<'_>) -> Option<HirId> {
    match pat.kind {
        PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, id, _, None) => Some(id),
        _ => None,
    }
}

// A trailing semicolon or a unit tail expression has the same effect.
pub(crate) fn last<'tcx>(
    block: &'tcx hir::Block<'tcx>,
) -> Option<(&'tcx [hir::Stmt<'tcx>], &'tcx Expr<'tcx>)> {
    if let Some(tail) = block.expr {
        return Some((block.stmts, tail));
    }
    let (last, rest) = block.stmts.split_last()?;
    match last.kind {
        StmtKind::Expr(expr) | StmtKind::Semi(expr) => Some((rest, expr)),
        _ => None,
    }
}

impl<'tcx> Types<'tcx> {
    pub(crate) fn mutable_chain_cursor(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        let iter = self.chain_iters.get(&def.did())?;
        if !iter.mode.is_mut() {
            return None;
        }
        let element = iter
            .element
            .instantiate(self.tcx, args)
            .skip_normalization();
        self.chain_loan_element(element)
    }

    // A caller can instantiate the generic body directly, without a separate
    // concrete signature. Check its actual element before erasing wrappers.
    pub(crate) fn chain_view_element(&self, owner: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        self.owned_chains.get(&def.did())?;
        self.chain_loan_element(args.type_at(0))
    }

    fn chain_loan_element(&self, element: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let env = self
            .typing_env
            .borrow()
            .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
        if !matches!(element.kind(), ty::Param(_))
            && (self.borrowed(element)
                || !element.is_freeze(self.tcx, env)
                || self.has_observable_drop(element, env))
        {
            return None;
        }
        Some(element)
    }

    // Only a direct local or its builtin reference/Box dereference. An
    // overloaded receiver could run arbitrary code or change the place.
    pub(crate) fn chain_field(
        &self,
        check: &TypeckResults<'tcx>,
        expr: &Expr<'tcx>,
        field: DefId,
    ) -> Option<HirId> {
        let E::Field(base, _) = expr.kind else {
            return None;
        };
        let ty = check.expr_ty(base).peel_refs();
        let owner = check.expr_ty_adjusted(base).ty_adt_def()?;
        if owner.did() != self.tcx.parent(field)
            || owner.non_enum_variant().fields[check.field_index(expr.hir_id)].did != field
            || !(ty.ty_adt_def() == Some(owner)
                || ty
                    .boxed_ty()
                    .is_some_and(|inner| inner.ty_adt_def() == Some(owner)))
            || !matches!(base.kind, E::Path(_))
        {
            return None;
        }
        local_path_binding(check, base)
    }

    pub(crate) fn taken_field(
        &self,
        check: &TypeckResults<'tcx>,
        expr: &Expr<'tcx>,
        field: DefId,
    ) -> Option<HirId> {
        let E::MethodCall(_, place, [], _) = expr.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(expr.hir_id)?;
        if !self.is_option_method(method) || self.tcx.item_name(method).as_str() != "take" {
            return None;
        }
        self.chain_field(check, place, field)
    }

    pub(crate) fn owned_chain(&self, id: DefId) -> Option<Chain<'tcx>> {
        let tcx = self.tcx;
        let owner = tcx.adt_def(id);
        let destructor = owner.destructor(tcx)?.did;
        if !owner.is_struct()
            || owner.non_enum_variant().ctor.is_some()
            || tcx.generics_of(id).count() != 1
        {
            return None;
        }
        let [head] = owner.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        if head.vis.is_public() {
            return None;
        }
        let link = tcx
            .type_of(head.did)
            .instantiate_identity()
            .skip_normalization();
        let ty::Adt(boxed, args) = *self.option_payload(link)?.kind() else {
            return None;
        };
        if !boxed.is_box() || !self.global_allocator(args) {
            return None;
        }
        let ty::Adt(node, params) = *args.type_at(0).kind() else {
            return None;
        };
        if !node.did().is_local() || !node.is_struct() || node.has_dtor(tcx) {
            return None;
        }
        let [a, b] = node.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let ty_of = |field| {
            tcx.type_of(field)
                .instantiate(tcx, params)
                .skip_normalization()
        };
        let (next, payload) = if ty_of(a.did) == link { (a, b) } else { (b, a) };
        let element = ty_of(payload.did);
        if ty_of(next.did) != link || !matches!(element.kind(), ty::Param(_)) {
            return None;
        }
        let chain = Chain {
            element,
            head: head.did,
            next: next.did,
            payload: payload.did,
            destructor,
        };
        self.prove_drain(chain)?;
        Some(chain)
    }

    // Prove a single cursor transfer: take the root, consume Some by
    // value, take the same link from that node back into the cursor. No
    // other statements, calls or pattern tests may run along either path.
    fn prove_drain(&self, chain: Chain<'tcx>) -> Option<()> {
        let tcx = self.tcx;
        let body = tcx.hir_body_owned_by(chain.destructor.as_local()?);
        let check = tcx.typeck_body(body.id());
        let [param] = body.params else { return None };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let ([first], drain) = last(block)? else {
            return None;
        };
        let StmtKind::Let(local) = first.kind else {
            return None;
        };
        let cursor = binding(local.pat)?;
        if local.els.is_some()
            || self.taken_field(check, local.init?, chain.head)? != binding(param.pat)?
        {
            return None;
        }
        let E::Loop(loop_body, _, hir::LoopSource::While, _) = drain.kind else {
            return None;
        };
        let ([], condition) = last(loop_body)? else {
            return None;
        };
        let E::If(test, step, _) = condition.kind else {
            return None;
        };
        let E::Let(test) = test.kind else { return None };
        let PatKind::TupleStruct(ref path, [node], _) = test.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, test.pat.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), LangItem::OptionSome)
            || local_path_binding(check, test.init)? != cursor
        {
            return None;
        }
        let E::Block(step, None) = step.kind else {
            return None;
        };
        let ([], assign) = last(step)? else {
            return None;
        };
        let E::Assign(dest, source, _) = assign.kind else {
            return None;
        };
        (local_path_binding(check, dest)? == cursor
            && self.taken_field(check, source, chain.next)? == binding(node)?)
        .then_some(())
    }
}

impl<'tcx> Types<'tcx> {
    // A chain iterator holds a single optional node reference. Mutable cursors
    // retain an exclusive slice and a count of the remaining nodes.
    // During the shared borrow the chain cannot change, so an owned copy of
    // the flat payload buffer observed at creation is the exact machine:
    // the head sits at the back, hence pop order is the iteration order.
    pub(crate) fn chain_iter(&self, id: DefId) -> Option<ChainIter<'tcx>> {
        let tcx = self.tcx;
        if !id.is_local() || !matches!(tcx.def_kind(id), DefKind::Struct) {
            return None;
        }
        let adt = tcx.adt_def(id);
        if adt.non_enum_variant().ctor.is_some() {
            return None;
        }
        let [field] = adt.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let field_ty = tcx
            .type_of(field.did)
            .instantiate_identity()
            .skip_normalization();
        let ty::Adt(option, option_args) = *field_ty.kind() else {
            return None;
        };
        if !tcx.is_lang_item(option.did(), LangItem::Option) {
            return None;
        }
        let ty::Ref(region, node_ty, mode) = *option_args.type_at(0).kind() else {
            return None;
        };
        let ty::Adt(node, node_args) = *node_ty.kind() else {
            return None;
        };
        // A destructor on the cursor could observe the shared chain or run
        // arbitrary code when the snapshot machine is dropped.
        if adt.has_dtor(tcx) {
            return None;
        }
        // The node type must be the link node of a proven owned chain.
        let chain = self
            .owned_chains
            .values()
            .find(|chain| tcx.parent(chain.next) == node.did())
            .copied()?;
        // Iterator identity comes from rustc: exactly one impl of the
        // lang-item Iterator trait whose self type is this struct with the
        // parameters in their declaration order. Disjoint concrete impls
        // could disagree on Item or the next body, and a reordered universal
        // impl breaks the payload correspondence, so both are refused.
        let iterator_trait = tcx.lang_items().iterator_trait()?;
        let mut matching = tcx.all_impls(iterator_trait).filter(|impl_id| {
            matches!(
                tcx.type_of(*impl_id)
                    .instantiate_identity()
                    .skip_normalization()
                    .kind(),
                ty::Adt(def, _) if def.did() == id
            )
        });
        let mut owner_impl = None;
        for impl_id in matching.by_ref() {
            let self_ty = tcx
                .type_of(impl_id)
                .instantiate_identity()
                .skip_normalization();
            let ty::Adt(_, args) = *self_ty.kind() else {
                continue;
            };
            let identity_order = args.len() == tcx.generics_of(id).count()
                && args.iter().enumerate().all(|(index, arg)| match arg.kind() {
                    ty::GenericArgKind::Type(inner) => {
                        matches!(inner.kind(), ty::Param(param) if param.index as usize == index)
                    }
                    ty::GenericArgKind::Lifetime(region) => {
                        matches!(region.kind(), ty::RegionKind::ReEarlyParam(param) if param.index as usize == index)
                    }
                    ty::GenericArgKind::Const(ct) => {
                        matches!(ct.kind(), ty::ConstKind::Param(param) if param.index as usize == index)
                    }
                });
            if !identity_order {
                // A concrete disjoint or reordered impl cannot stand for the
                // whole type; whether or not a universal impl exists, the
                // machine element is no longer unique.
                return None;
            }
            // Predicates on the impl itself (a conditional Iterator impl)
            // mean whole instantiations of the cursor may not iterate at
            // all; the type-level machine cannot assume them.
            // Outlives clauses are region arithmetic the erased machine
            // ignores. A trait clause the cursor type does not itself
            // require makes iteration conditional: whole instantiations of
            // the cursor would not iterate, so the machine cannot exist.
            let adt_clauses = tcx.explicit_clauses_of(id).clauses;
            if tcx
                .explicit_clauses_of(impl_id)
                .clauses
                .iter()
                .any(|(clause, _)| {
                    // Only region arithmetic is erased with the machine: any
                    // other clause not already required by the cursor type
                    // itself — trait bounds, projections, const evaluables —
                    // can change what the impl means per instance, so the
                    // universal proof fails conservatively.
                    match clause.kind().skip_binder() {
                        ty::ClauseKind::TypeOutlives(_) | ty::ClauseKind::RegionOutlives(_) => {
                            false
                        }
                        _ => !adt_clauses
                            .iter()
                            .any(|(adt_clause, _)| adt_clause.kind() == clause.kind()),
                    }
                })
            {
                return None;
            }
            if owner_impl.replace(impl_id).is_some() {
                return None;
            }
        }
        let owner_impl = owner_impl?;
        // The element is the node payload instantiated with the node
        // arguments as they appear in the cursor field. Guessing by type
        // parameter index is wrong for reordered or nested payload types.
        let payload = tcx
            .type_of(chain.payload)
            .instantiate(tcx, node_args)
            .skip_normalization();
        // The impl must yield exactly the corresponding reference to that payload.
        let item = tcx
            .associated_items(owner_impl)
            .in_definition_order()
            .find(|item| {
                matches!(item.kind, ty::AssocKind::Type { .. })
                    && item.trait_item_def_id().is_some_and(|trait_item| {
                        tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, trait_item)
                    })
            })?;
        let item_ty = tcx
            .type_of(item.def_id)
            .instantiate_identity()
            .skip_normalization();
        let ty::Ref(item_region, item_payload, item_mode) = *item_ty.kind() else {
            return None;
        };
        if item_payload != payload || mode != item_mode || (mode.is_mut() && region != item_region)
        {
            return None;
        }
        Some(ChainIter {
            chain,
            field: field.did,
            mode,
            // The node arguments above express the payload in terms of
            // the cursor parameters, even if they are reordered or nested.
            element: ty::EarlyBinder::bind(tcx, payload),
        })
    }
}
