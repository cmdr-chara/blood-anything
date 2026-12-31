use super::*;
use crate::program::{NestedProjection, NestedWitness, projected_slice_field};
use crate::types::{associated_types, projection_name};
use hir::intravisit::Visitor;

// Blood cannot write through a slice returned by a trait operation. Pass
// the lexical uses to the operation so they run on the original field.
pub(super) struct SliceScope {
    pub end: usize,
    start: usize,
    call: String,
}

impl SliceScope {
    pub fn finish(self, lines: &mut Vec<String>) {
        let body = block(&lines.split_off(self.start));
        lines.push(format!("{}{body} }})", self.call));
    }
}

#[derive(Default)]
struct Uses {
    keys: HashSet<hir::HirId>,
    escape: bool,
    mutations: usize,
}

impl<'tcx> Visitor<'tcx> for Uses {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        // The control flow a `for` desugars to stays inside the statement.
        if let E::Match(head, [outer], MatchSource::ForLoopDesugar) = expr.kind
            && let E::Loop(body, None, LoopSource::ForLoop, _) = outer.body.kind
            && let Ok((_, some)) = Lower::for_loop_step(body)
        {
            self.visit_expr(head);
            self.visit_expr(some.body);
            return;
        }
        match expr.kind {
            E::Assign(..) | E::AssignOp(..) | E::AddrOf(_, hir::Mutability::Mut, _) => {
                self.mutations += 1;
            }
            E::Path(hir::QPath::Resolved(_, path)) => {
                if let Res::Local(id) = path.res {
                    self.keys.insert(id);
                }
            }
            E::Closure(..)
            | E::Ret(..)
            | E::Break(..)
            | E::Continue(..)
            | E::Yield(..)
            | E::Loop(..)
            | E::Become(..) => self.escape = true,
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // The mutable zip lowering indexes both owners directly. Only expose a
    // projected right side when its item is used solely as a write destination.
    fn projected_zip_writes(&self, outer: &'tcx hir::Arm<'tcx>) -> bool {
        let E::Loop(block, None, LoopSource::ForLoop, _) = outer.body.kind else {
            return false;
        };
        let Ok((_, some)) = Self::for_loop_step(block) else { return false };
        let PatKind::Struct(_, [field], _) = some.pat.kind else { return false };
        let PatKind::Tuple([first, second], dots) = field.pat.kind else { return false };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = second.kind else {
            return false;
        };
        let E::Block(body, None) = some.body.kind else { return false };
        if !matches!(first.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            || dots.as_opt_usize().is_some() || body.expr.is_some()
        {
            return false;
        }
        let mut other_uses = Uses::default();
        let mut written = false;
        for statement in body.stmts {
            if let StmtKind::Semi(expr) = statement.kind
                && let E::Assign(place, value, _) = expr.kind
                && let E::Unary(UnOp::Deref, pointer) = place.kind
                && self.expr_local(pointer) == Some(key)
                && self.check.expr_adjustments(pointer).is_empty()
            {
                written = true;
                other_uses.visit_expr(value);
            } else {
                other_uses.visit_stmt(statement);
            }
        }
        written && !other_uses.escape && !other_uses.keys.contains(&key)
    }

    // Keep both calls on the original allocation. The inner method's
    // MIR supplies the checked range. The outer method must project that
    // range through a transparent field or an explicit trait requirement.
    // A named intermediate reborrow has no separate storage. Both bindings
    // must be adjacent, and the only use of the first must be the projection.
    pub(super) fn projected_slice_pair(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        index: usize,
        local: &'tcx hir::LetStmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(view) = local.init else { return Ok(false) };
        let PatKind::Binding(hir::BindingMode::NONE, first, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let Some(StmtKind::Let(next)) = block.stmts.get(index + 1).map(|s| s.kind) else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = next.pat.kind else {
            return Ok(false);
        };
        let Some(init) = next.init else { return Ok(false) };
        let E::MethodCall(_, receiver, [], _) = init.kind else { return Ok(false) };
        if self.expr_local(receiver) != Some(first) || local.els.is_some() || next.els.is_some()
            || !matches!(self.check.expr_ty(view).kind(), ty::Ref(_, _, hir::Mutability::Mut))
            || self.check.expr_ty(view) != self.check.pat_ty(local.pat)
            || self.check.expr_ty(init) != self.check.pat_ty(next.pat)
            || self.check.expr_adjustments(receiver).iter().any(|adj| !matches!(
                adj.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            ))
            || !self.single_local_use(block, first)
            || !self.indexed_write_loop(block, index + 2, key)
        {
            return Ok(false);
        }
        let Some((base, start, end)) = self.reborrow_slice(view, init, key, lines, None)? else {
            return Ok(false);
        };
        self.mutable_range_aliases.insert(key, MutableRangeAlias { base, start, end });
        Ok(true)
    }

    fn loop_write(&self, block: &'tcx hir::Block<'tcx>, index: usize) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let expr = match block.stmts.get(index).map(|s| s.kind) {
            Some(StmtKind::Expr(e) | StmtKind::Semi(e)) => e,
            None if let Some(e) = block.expr => e,
            _ => return None,
        };
        let expr = match expr.kind { E::DropTemps(e) => e, _ => expr };
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) = expr.kind else { return None };
        let E::Call(_, [range]) = head.kind else { return None };
        let E::Loop(body, _, LoopSource::ForLoop, _) = outer.body.kind else { return None };
        let (_, some) = Self::for_loop_step(body).ok()?;
        let E::Block(body, None) = some.body.kind else { return None };
        let [stmt] = body.stmts else { return None };
        let StmtKind::Semi(assign) = stmt.kind else { return None };
        let E::Assign(place, _, _) = assign.kind else { return None };
        Some((range, place))
    }

    // The owner is borrowed once, even for an empty loop. The projection
    // itself can mutate the wrapper and must run after each assignment RHS.
    pub(super) fn projected_write_target(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        index: usize,
        local: &'tcx hir::LetStmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(view) = local.init else { return Ok(false) };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let Some((range, place)) = self.loop_write(block, index + 1) else { return Ok(false) };
        let E::Index(base, at, _) = place.kind else { return Ok(false) };
        let E::MethodCall(_, receiver, [], _) = base.kind else { return Ok(false) };
        if local.els.is_some() || self.expr_local(receiver) != Some(key)
            || self.check.expr_ty(view) != self.check.pat_ty(local.pat)
            || !self.check.expr_ty(range).ty_adt_def().is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Range))
            || self.check.type_dependent_def_id(place.hir_id).is_some()
            || !self.builtin_index(base, at)
            || !self.check.expr_adjustments(place).is_empty()
            || self.check.expr_adjustments(receiver).iter().any(|adj| !matches!(
                adj.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            ))
            || !self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), self.check.expr_ty(place))
            || !self.single_local_use(block, key)
        {
            return Ok(false);
        }
        let mut projection = Vec::new();
        let Some((base, start, end)) = self.reborrow_slice(view, base, key, lines, Some(&mut projection))? else {
            return Ok(false);
        };
        self.indexed_reborrows.insert(place.hir_id, (MutableRangeAlias { base, start, end }, projection));
        Ok(true)
    }

    fn indexed_write_loop(&self, block: &'tcx hir::Block<'tcx>, index: usize, key: hir::HirId) -> bool {
        let Some((range, place)) = self.loop_write(block, index) else { return false };
        let E::Struct(_, fields, _) = range.kind else { return false };
        let E::Unary(UnOp::Deref, getter) = place.kind else { return false };
        self.unchecked_slice_method(getter, true).is_some_and(|(base, at)| {
            self.expr_local(base) == Some(key) && self.check.expr_ty(at) == self.tcx.types.usize
        }) && fields.iter().any(|field| {
            matches!(field.expr.kind, E::MethodCall(_, base, [], _)
                if self.expr_local(base) == Some(key)
                    && self.check.type_dependent_def_id(field.expr.hir_id)
                        .is_some_and(|method| self.inherent_slice_method(method, &["len"])))
        }) && self.local_use_count(block, key) == 2
    }

    pub(super) fn projected_slice_alias(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        index: usize,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        statements: &mut Vec<String>,
    ) -> Result<Option<(String, String, String)>, String> {
        let E::MethodCall(_, view, [], _) = init.kind else { return Ok(None) };
        // The short-lived projection can be loaned to one local consumer.
        // Do not allow storage, capture, rebinding or a borrowed result.
        let next = match block.stmts.get(index + 1).map(|stmt| stmt.kind) {
            Some(StmtKind::Semi(call) | StmtKind::Expr(call)) => call,
            None if let Some(tail) = block.expr => tail,
            _ => return Ok(None),
        };
        let next = match next.kind {
            E::DropTemps(inner) => inner,
            _ => next,
        };
        let consumed = match next.kind {
            E::Call(callee, arguments) => {
                matches!(self.check.expr_ty(callee).kind(), ty::FnDef(id, _) if id.is_local())
                    && arguments.iter().any(|arg| self.expr_local(arg) == Some(key))
            }
            E::Match(head, [outer], MatchSource::ForLoopDesugar)
                if let E::Call(_, [zip]) = head.kind
                    && let E::MethodCall(_, left, [right], _) = zip.kind
                    && self.iterator_method(zip, "zip")
                    && self.mutable_zip_leaf_place(left).is_some() =>
            {
                self.expr_local(right) == Some(key) && self.projected_zip_writes(outer)
            }
            _ => false,
        };
        if !consumed || !self.check.expr_ty(next).is_unit() || !self.single_local_use(block, key) {
            return Ok(None);
        }
        self.reborrow_slice(view, init, key, statements, None)
    }

    fn reborrow_slice(
        &mut self,
        view: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        key: hir::HirId,
        statements: &mut Vec<String>,
        at_access: Option<&mut Vec<String>>,
    ) -> Result<Option<(String, String, String)>, String> {
        let E::MethodCall(_, source, params, _) = view.kind else { return Ok(None) };
        let ty::Ref(_, wrapper, hir::Mutability::Mut) = *self.check.expr_ty(view).kind() else {
            return Ok(None);
        };
        let ty::Ref(_, out, hir::Mutability::Mut) = *self.check.expr_ty(init).kind() else {
            return Ok(None);
        };
        let ty::Slice(element) = *out.kind() else { return Ok(None) };
        if self.check.expr_ty_adjusted(view) != self.check.expr_ty(view)
            || [view, source].iter().any(|expr| self.check.expr_adjustments(expr).iter().any(|a| !matches!(
                a.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            )))
            || self.expr_local(source).is_none()
            || self.check.expr_ty(source).is_ref() && !self.fixed_local(source)
        {
            return Ok(None);
        }
        let Some(root) = self.place_root(source) else { return Ok(None) };
        let resolve = |expr: &Expr<'tcx>| {
            let method = self.check.type_dependent_def_id(expr.hir_id)?;
            let args = self.check.node_args(expr.hir_id);
            Some(self.resolved(method, args))
        };
        let Some((method, args)) = resolve(view) else { return Ok(None) };
        let Some((project, types)) = resolve(init) else { return Ok(None) };
        // The inner call is interpreted in full by the MIR machine, which
        // rejects caller-location reads. The projection may use a witness,
        // so it must not depend on a caller location.
        if project.is_local() || method.is_local() || track_caller(self.tcx, project)
            || self.tcx.fn_sig(method).skip_binder().safety().is_unsafe()
        {
            return Ok(None);
        }
        let bounds = self.unique_local(format!("baBounds{}", init.hir_id.local_id.as_u32()));
        let mut inputs = vec![source];
        inputs.extend(params);
        let reborrow = mir_inline::SliceReborrow {
            wrapper, element, project, args: types, bounds: &bounds, statements, at_access,
        };
        let Some(base) = self.external_mir_mut_call_inner(
            method, args, view, &inputs, None, Some(reborrow),
        )? else { return Ok(None) };
        self.aliases.insert(key, root);
        Ok(Some((base, format!("{bounds}.0"), format!("{bounds}.1"))))
    }

    // Concrete callers must resolve the dependency method themselves.
    // The associated element may occur only inside the body, not in
    // the signature. Scan the typed subscripts independently of worklist order.
    pub(super) fn indexed_slice_owner(
        &self,
        target: DefId,
        args: ty::GenericArgsRef<'tcx>,
        actual: Ty<'tcx>,
    ) -> bool {
        let Some(body) = self.tcx.hir_maybe_body_owned_by(target.expect_local()) else {
            return false;
        };
        let check = self.tcx.typeck_body(body.id());
        check.node_types().items().any(|(local_id, ty)| {
            let ty::Alias(_, item) = ty.kind() else {
                return false;
            };
            let ty::AliasTyKind::Projection { def_id } = item.kind else {
                return false;
            };
            if def_id.is_local()
                || item.args.len() != 1
                || !matches!(item.args.type_at(0).kind(), ty::Param(p)
                    if args.get(p.index as usize).and_then(|arg| arg.as_type()) == Some(actual))
            {
                return false;
            }
            let id = hir::HirId {
                owner: check.hir_owner,
                local_id,
            };
            let hir::Node::Expr(Expr {
                kind: E::Index(base, index, _),
                ..
            }) = self.tcx.hir_node(id)
            else {
                return false;
            };
            matches!(base.kind, E::MethodCall(_, _, [], _))
                && check.expr_ty(index) == self.tcx.types.usize
                && check.type_dependent_def_id(id).is_none()
                && matches!(check.expr_ty(base).kind(), ty::Ref(_, slice, _)
                    if matches!(slice.kind(), ty::Slice(element) if element == ty))
                && check
                    .type_dependent_def_id(base.hir_id)
                    .and_then(|method| self.tcx.trait_of_assoc(method))
                    == Some(self.tcx.parent(def_id))
        })
    }

    // Fuse a dependency's slice borrow with a single builtin subscript.
    // The witness copies one element out or writes it in place, so neither
    // a generic view nor a mutable loan crosses the operation boundary.
    pub(super) fn projected_slice_index(
        &mut self,
        place: &'tcx Expr<'tcx>,
        rhs: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Index(base, index, _) = place.kind else {
            return Ok(None);
        };
        if let Some(rhs) = rhs
            && let Some((alias, projection)) = self.indexed_reborrows.get(&place.hir_id).cloned()
        {
            let value = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
            let at = self.unique_local(format!("baAt{}", place.hir_id.local_id.as_u32()));
            let ty = self.ty(self.check.expr_ty(place))?;
            let mut lines = vec![format!("let {value}: {ty} = {}", self.value(rhs)?)];
            lines.extend(projection);
            lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
            lines.push(format!("assert {at} < {}", alias.length()));
            lines.push(format!("{}[{} + {at}] = {value}", alias.base, alias.start));
            return Ok(Some(block(&lines)));
        }
        let E::MethodCall(_, receiver, [], _) = base.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(base.hir_id) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let Some(owner) = tcx.trait_of_assoc(method) else {
            return Ok(None);
        };
        let element = self.check.raw.expr_ty(place);
        if tcx.generics_of(method).count() != 1 {
            return Ok(None);
        }
        let source = self.check.raw.node_args(base.hir_id).type_at(0);
        // An associated owner can fix the slice element to an ordinary
        // parameter through an equality bound on the associated type.
        let nested_read = rhs.is_none() && self.key.args.is_none()
            && matches!(source.kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { .. }))
            && matches!(element.kind(), ty::Param(_));
        if !nested_read && !(matches!(source.kind(), ty::Param(_))
            && matches!(element.kind(), ty::Alias(_, item)
                if matches!(item.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == owner)
                    && item.args.len() == 1 && item.args.type_at(0) == source))
        {
            return Ok(None);
        }
        let mode = if rhs.is_some() {
            hir::Mutability::Mut
        } else {
            hir::Mutability::Not
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if owner.is_local()
            || self.check.type_dependent_def_id(place.hir_id).is_some()
            || !self.check.expr_adjustments(place).is_empty()
            || !self.trait_bound_proven(owner, source)
            || track_caller(tcx, method)
            || !tcx.type_is_copy_modulo_regions(env, source)
            || !tcx.type_is_copy_modulo_regions(env, element)
            || !self.builtin_index(base, index)
            || self.expr_local(receiver).is_none()
            || self.check.raw.expr_ty(receiver).peel_refs() != source
            || !matches!(self.check.raw.expr_ty(base).kind(), ty::Ref(_, slice, m)
                if *m == mode && matches!(slice.kind(), ty::Slice(t) if *t == element))
        {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([input], ty::Ref(out, _, _)) if matches!(input.kind(),
                    ty::Ref(region, t, m) if *m == mode && t.is_param(0) && region == out))
        {
            return Ok(None);
        }
        // The slice method precedes the index in Rust. Only an inert
        // subscript may move across the dispatch into the witness.
        if !(self.fixed_local(index) || matches!(index.kind, E::Lit(_))) {
            return Err("effectful projected slice index".into());
        }
        // Concrete reads already go through the regular MIR call lowering.
        if self.key.args.is_some() && rhs.is_none() {
            return Ok(None);
        }
        let name = format!(
            "BaIndex_{}_{}",
            crate::types::trait_name(tcx, owner),
            ident(tcx.item_name(method))
        );
        let parameter = self.ty(source)?;
        let actual = self.check.expr_ty(place);
        let rendered = self.ty(actual)?;
        let at = self.expr(index)?;
        let (operation, code) = if let Some(rhs) = rhs {
            // Rust evaluates the RHS before borrowing the assignment target.
            let value = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
            let mut lines = vec![format!("let {value}: {rendered} = {}", self.value(rhs)?)];
            let target = self
                .exclusive_place(receiver, &mut lines)?
                .ok_or("projected slice owner")?;
            if self.key.args.is_some() {
                let (implementation, args) =
                    self.resolved(method, self.check.node_args(base.hir_id));
                if implementation == method || !actual.is_primitive() || wide_int(actual) {
                    return Err("unproven specialized slice operation".into());
                }
                let field = self.mir_mut_slice_place(implementation, args, target)?;
                lines.push(format!("{field}[{at}] = {value}"));
                return Ok(Some(block(&lines)));
            }
            self.guard_effects += 1;
            self.storable.insert(parameter.clone());
            lines.push(format!("{name}.put(mut {target}, {at}, move {value})"));
            (
                "fn put(mut arg0: Self, at: u64, move value: T) -> ()",
                block(&lines),
            )
        } else {
            let source = self.expr(receiver)?;
            (
                "fn get(arg0: Self, at: u64) -> T from {}",
                format!("{name}.get({source}, {at})"),
            )
        };
        if nested_read || self.key.args.is_none() {
            if rhs.is_some() {
                let storage = tcx.mk_args(&[source.into()]);
                self.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
            }
            let args = tcx.mk_args(&[source.into(), actual.into()]);
            self.method_witnesses.push((rustc_span::Symbol::intern(&name), args));
        } else {
            self.owned_slice_bounds.insert((parameter, format!("{name}<{rendered}>")));
        }
        self.program.types.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!("pub trait {name}<T> {{ {operation} }}"),
        );
        Ok(Some(code))
    }

    fn range_slice_writes(&self, expr: &'tcx Expr<'tcx>, key: hir::HirId) -> bool {
        let expr = match expr.kind { E::DropTemps(inner) => inner, _ => expr };
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) = expr.kind else { return false };
        let E::Call(_, [range]) = head.kind else { return false };
        let E::Loop(body, None, LoopSource::ForLoop, _) = outer.body.kind else { return false };
        let Ok((_, some)) = Self::for_loop_step(body) else { return false };
        let E::Block(body, None) = some.body.kind else { return false };
        let mut uses = Uses::default();
        uses.visit_expr(range);
        !uses.keys.contains(&key)
            && self.check.expr_ty(range).ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Range))
            && body.expr.is_none()
            && !body.stmts.is_empty()
            && body.stmts.iter().all(|stmt| {
                let StmtKind::Semi(assign) = stmt.kind else { return false };
                let E::Assign(place, _, _) = assign.kind else { return false };
                let E::Index(base, at, _) = place.kind else { return false };
                self.expr_local(base) == Some(key) && self.builtin_index(base, at)
            })
    }

    fn scoped_slice_witness(
        &mut self,
        owner: DefId,
        method: DefId,
        source: Ty<'tcx>,
        element: Ty<'tcx>,
    ) -> String {
        let tcx = self.tcx;
        let name = format!(
            "BaScope_{}_{}", crate::types::trait_name(tcx, owner), ident(tcx.item_name(method))
        );
        let args = tcx.mk_args(&[source.into(), element.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern(&name), args));
        self.program.types.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!("pub trait {name}<T> {{ fn with_slice(mut arg0: Self, action: (mut [T]) -> ()) -> () }}"),
        );
        self.guard_effects += 1;
        name
    }

    // A tuple zip can keep the final mutable slice inside a continuation
    // when the body only writes through its item and reads the other lanes.
    pub(super) fn projected_zip_slice(
        &mut self,
        input: &'tcx Expr<'tcx>,
        bindings: &'tcx [Pat<'tcx>],
        body: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<(String, Option<SliceScope>)>, String> {
        let E::MethodCall(_, receiver, [], _) = input.kind else { return Ok(None) };
        let source = self.check.expr_ty(receiver);
        let Some(callback) = self.program.functions[&self.key].callback_projection else {
            return Ok(None);
        };
        let (ty::Alias(_, projection), ty::Alias(_, other)) = (source.kind(), callback.kind()) else {
            return Ok(None);
        };
        if projection.kind != other.kind || projection.args[0] != other.args[0] {
            return Ok(None);
        }
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(input.hir_id).ok_or("zip method")?;
        let owner = tcx.trait_of_assoc(method).ok_or("zip trait")?;
        let ty::Ref(_, slice, mode) = *self.check.expr_ty(input).kind() else { return Ok(None) };
        let ty::Slice(element) = *slice.kind() else { return Ok(None) };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if owner.is_local() || tcx.generics_of(method).count() != 1
            || self.check.node_args(input.hir_id).type_at(0) != source
            || !self.trait_bound_proven(owner, source)
            || track_caller(tcx, method) || sig.safety().is_unsafe()
            || !tcx.type_is_copy_modulo_regions(env, source)
            || !element.is_integral() || self.expr_local(receiver).is_none()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([arg], ty::Ref(out, _, m)) if *m == mode && matches!(arg.kind(),
                    ty::Ref(region, t, m) if *m == mode && t.is_param(0) && region == out))
        {
            return Err("unproven zip slice".into());
        }
        let parameter = self.ty(element)?;
        let slot = self.unique_local(format!("baZipSlice{}", input.hir_id.local_id.as_u32()));
        if mode == hir::Mutability::Not {
            let name = format!(
                "BaOwned_{}_{}", crate::types::trait_name(tcx, owner), ident(tcx.item_name(method))
            );
            let args = tcx.mk_args(&[source.into(), element.into()]);
            self.method_witnesses.push((rustc_span::Symbol::intern(&name), args));
            self.program.types.witness_declarations.borrow_mut().insert(
                name.clone(), format!("pub trait {name}<T> {{ fn snapshot(arg0: Self) -> Vec<T> }}")
            );
            lines.push(format!("let {slot} = {name}.snapshot({})", self.expr(receiver)?));
            return Ok(Some((slot, None)));
        }
        let mut uses = Uses::default();
        uses.visit_expr(body);
        if uses.escape || uses.mutations != 1 || uses.keys.iter().any(|&key| {
            !bindings.iter().any(|p| matches!(p.kind, PatKind::Binding(_, id, _, _) if id == key))
        }) {
            return Err("projected zip capture".into());
        }
        let target = self.exclusive_place(receiver, lines)?.ok_or("zip owner")?;
        let name = self.scoped_slice_witness(owner, method, source, element);
        let call = format!("{name}.with_slice(mut {target}, {{ (mut {slot}: [{parameter}]) -> () => ");
        Ok(Some((slot, Some(SliceScope { end: 0, start: lines.len(), call }))))
    }

    // A generic method lending a mutable slice must keep the entire
    // enumeration inside its borrow. Dispatch once, even for an empty slice.
    pub(super) fn projected_enumeration(
        &mut self,
        input: &'tcx Expr<'tcx>,
        item: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
        start: usize,
    ) -> Result<Option<(String, SliceScope)>, String> {
        let E::MethodCall(_, receiver, [], _) = input.kind else { return Ok(None) };
        let source = self.check.expr_ty(receiver);
        let ty::Param(_) = source.kind() else { return Ok(None) };
        let Some(local) = self.expr_local(receiver) else { return Ok(None) };
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(input.hir_id).ok_or("slice method")?;
        let Some(owner) = tcx.trait_of_assoc(method) else { return Ok(None) };
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        let ty::Ref(region, slice, hir::Mutability::Mut) = *sig.output().kind() else { return Ok(None) };
        let ty::Slice(ty) = *slice.kind() else { return Ok(None) };
        let ty::Alias(_, part) = ty.kind() else { return Ok(None) };
        let ty::AliasTyKind::Projection { def_id } = part.kind else { return Ok(None) };
        let ty::Slice(element) = *self.check.expr_ty(input).peel_refs().kind() else { return Ok(None) };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !owner.is_local() || tcx.generics_of(method).count() != 1
            || associated_types(tcx, owner) != [def_id] || !part.args.type_at(0).is_param(0)
            || self.check.node_args(input.hir_id).type_at(0) != source
            || !self.trait_bound_proven(owner, source)
            || track_caller(tcx, method) || sig.safety().is_unsafe()
            || !tcx.type_is_copy_modulo_regions(env, source)
            || !tcx.type_is_copy_modulo_regions(env, element)
            || !matches!(sig.inputs(), [arg] if matches!(arg.kind(),
                ty::Ref(r, t, hir::Mutability::Mut) if t.is_param(0) && *r == region))
        {
            return Ok(None);
        }
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = item.kind else {
            return Err("projected enumeration binding".into());
        };
        // A write-only item stays local to the continuation. A return,
        // break, or second write could affect the enclosing control flow.
        let E::Block(block, None) = body.kind else { return Ok(None) };
        let Some((last, prefix)) = block.stmts.split_last() else { return Ok(None) };
        let StmtKind::Semi(store) = last.kind else { return Ok(None) };
        let E::Assign(place, value, _) = store.kind else { return Ok(None) };
        let E::Unary(UnOp::Deref, pointer) = place.kind else { return Ok(None) };
        if block.expr.is_some() || self.expr_local(pointer) != Some(key)
            || !self.check.expr_adjustments(pointer).is_empty()
        {
            return Ok(None);
        }
        let mut uses = Uses::default();
        for stmt in prefix {
            if !matches!(stmt.kind, StmtKind::Let(binding) if binding.els.is_none()) {
                return Ok(None);
            }
            uses.visit_stmt(stmt);
        }
        uses.visit_expr(value);
        if uses.escape || uses.mutations != 0 || uses.keys.iter().any(|&id| {
            id == key || id == local || !tcx.type_is_copy_modulo_regions(env, self.check.raw.node_type(id))
        }) {
            return Err("projected enumeration capture".into());
        }
        let target = self.expr(receiver)?;
        let parameter = self.ty(element)?;
        let receiver_type = self.ty(source)?;
        let slot = self.unique_local(format!("baProjected{}", input.hir_id.local_id.as_u32()));
        let name = NestedWitness::slice_name(tcx, method);
        let args = tcx.mk_args(&[source.into(), element.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern(&name), args));
        self.slice_operation(owner, method, def_id, None);
        self.guard_effects += 1;
        let call = format!("{name}.with_slice<{receiver_type}>(mut {target}, {{ (mut {slot}: [{parameter}]) -> () => ");
        Ok(Some((slot, SliceScope { end: 0, start, call })))
    }

    // A generic receiver lends its mutable slice to a single zip. Keep the
    // loop inside the loan, where reborrows cannot escape and the source
    // array and any scalar operands are read-only captures.
    pub(super) fn projected_array_zip(
        &mut self,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, left, [right], _) = source.kind else { return Ok(None) };
        let E::MethodCall(_, array, [], _) = left.kind else { return Ok(None) };
        let Some(view) = self.mutable_zip_leaf_place(right) else { return Ok(None) };
        let E::MethodCall(_, receiver, [], _) = view.kind else { return Ok(None) };
        let ty::Array(input, _) = *self.check.expr_ty(array).kind() else { return Ok(None) };
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.expr_ty(receiver).kind()
            else { return Ok(None) };
        let ty::Ref(_, slice, hir::Mutability::Mut) = *self.check.expr_ty(view).kind()
            else { return Ok(None) };
        let ty::Slice(element) = *slice.kind() else { return Ok(None) };
        if !self.key.is_original() || !matches!(target.kind(), ty::Param(_))
            || !self.iterator_method(source, "zip")
            || !self.check.type_dependent_def_id(left.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
            || !self.fixed_local(array) || !self.fixed_local(receiver)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !input.is_integral() || !element.is_integral() || wide_int(input) || wide_int(element)
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(view.hir_id).ok_or("zip slice method")?;
        let Some(owner) = tcx.trait_of_assoc(method) else { return Ok(None) };
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if tcx.generics_of(method).count() != 1 || !self.trait_bound_proven(owner, target)
            || self.check.node_args(view.hir_id).type_at(0) != target
            || track_caller(tcx, method) || sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([arg], ty::Ref(out, _, hir::Mutability::Mut)) if !out.is_static() && matches!(arg.kind(),
                    ty::Ref(region, t, hir::Mutability::Mut) if t.is_param(0) && region == out))
        {
            return Ok(None);
        }
        let PatKind::Tuple([a, b], dots) = pattern.kind else { return Ok(None) };
        let (PatKind::Binding(hir::BindingMode::NONE, from, _, None),
             PatKind::Binding(hir::BindingMode::NONE, to, _, None)) = (a.kind, b.kind)
            else { return Ok(None) };
        let mut action = crate::program::strip_trivial_hir(body);
        if let E::Block(block, None) = action.kind
            && block.expr.is_none() && let [stmt] = block.stmts
            && let StmtKind::Semi(expr) = stmt.kind
        {
            action = expr;
        }
        let mut uses = Uses::default();
        uses.visit_expr(body);
        let fixed_integer = |id| {
            self.check.raw.node_type(id).is_integral()
                && matches!(tcx.hir_node(id), hir::Node::Pat(pat)
                    if matches!(pat.kind, PatKind::Binding(hir::BindingMode::NONE, ..)))
        };
        if dots.as_opt_usize().is_some() || uses.escape || uses.mutations != 1
            || !self.zip_item_dereferenced(to, body)
            || uses.keys.iter().any(|&id| id != from && id != to && !fixed_integer(id))
            || !matches!(action.kind, E::Assign(lhs, ..)
                if matches!(lhs.kind, E::Unary(UnOp::Deref, place) if self.expr_local(place) == Some(to)))
        {
            return Err("unsupported projected zip update".into());
        }
        let at = self.unique_local(format!("baZipAt{}", view.hir_id.local_id.as_u32()));
        let input = self.expr(array)?;
        let mut setup = Vec::new();
        let receiver = self.exclusive_place(receiver, &mut setup)?.ok_or("zip slice receiver")?;
        if !setup.is_empty() {
            return Err("computed zip slice receiver".into());
        }
        let slot = self.unique_local(format!("baZipSlice{}", view.hir_id.local_id.as_u32()));
        let len = self.zip_length(
            source, &format!("{input}.len()"), &format!("{slot}.len()"), None, &mut setup,
        )?;
        self.bindings.insert(from, format!("{input}[{at}]"));
        self.bindings.insert(to, format!("{slot}[{at}]"));
        let lowered = self.expr(body);
        self.bindings.remove(&from);
        self.bindings.remove(&to);
        setup.push(format!("for {at} in 0..{len} {}", lowered?));
        let ty = self.ty(element)?;
        let witness = self.scoped_slice_witness(owner, method, target, element);
        Ok(Some(format!(
            "{witness}.with_slice(mut {receiver}, {{ (mut {slot}: [{ty}]) -> () => {} }})",
            block(&setup),
        )))
    }

    pub(super) fn projected_slice_scope(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        start: usize,
    ) -> Result<Option<SliceScope>, String> {
        let E::MethodCall(_, receiver, [], _) = init.kind else {
            return Ok(None);
        };
        let ty::Ref(_, slice, hir::Mutability::Mut) = *self.check.raw.expr_ty(init).kind() else {
            return Ok(None);
        };
        let ty::Slice(element) = *slice.kind() else {
            return Ok(None);
        };
        let method = self
            .check
            .type_dependent_def_id(init.hir_id)
            .ok_or("slice method")?;
        let tcx = self.tcx;
        // A bound such as P: Buffer<Item = T> may already have normalized
        // the element to T. Recover the projection from the selected trait
        // signature, retaining the actual element type for the continuation.
        let direct = self.key.args.is_none()
            && matches!(self.check.raw.expr_ty(receiver).kind(), ty::Param(_))
            && matches!(element.kind(), ty::Param(_));
        let projected = if direct {
            let args = self.check.node_args(init.hir_id);
            let output = tcx.fn_sig(method).instantiate(tcx, args).skip_normalization()
                .skip_binder().output();
            let ty::Slice(item) = *output.peel_refs().kind() else { return Ok(None) };
            item
        } else {
            element
        };
        let ty::Alias(_, item) = projected.kind() else { return Ok(None) };
        let ty::AliasTyKind::Projection { def_id } = item.kind else { return Ok(None) };
        let owner = tcx.parent(def_id);
        let actual = self.check.expr_ty(receiver);
        let E::Path(hir::QPath::Resolved(_, path)) = receiver.kind else {
            return Ok(None);
        };
        let Res::Local(local) = path.res else {
            return Ok(None);
        };
        let external = !owner.is_local();
        let local_projection = if external || direct {
            None
        } else {
            let Some((projection, root)) = NestedProjection::from_type(element) else {
                return Ok(None);
            };
            if projection.prefix.is_some() {
                return Ok(None);
            }
            Some((projection, root))
        };
        if (external || direct)
            && (self.key.args.is_some()
                || !self.trait_bound_proven(owner, self.check.raw.expr_ty(receiver))
                || tcx.fn_sig(method).skip_binder().safety().is_unsafe())
        {
            return Ok(None);
        }
        if tcx.trait_of_assoc(method) != Some(owner)
            || tcx.generics_of(method).count() != 1
            || !external && associated_types(tcx, owner) != [def_id]
            || item.args.type_at(0) != self.check.raw.expr_ty(receiver)
            || !matches!(self.check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == actual)
            || self.origins.contains_key(&local)
            || track_caller(tcx, method)
        {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if !matches!((sig.inputs(), sig.output().kind()),
            ([input], ty::Ref(region, _, hir::Mutability::Mut))
                if matches!(input.kind(), ty::Ref(source, _, hir::Mutability::Mut) if source == region))
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !tcx.type_is_copy_modulo_regions(env, element)
            || !tcx.type_is_copy_modulo_regions(env, self.check.raw.expr_ty(receiver))
            || !b.stmts[..index].iter().any(|stmt| matches!(stmt.kind, StmtKind::Let(binding)
                if matches!(binding.pat.kind, PatKind::Binding(hir::BindingMode::MUT, id, _, None) if id == local)))
        {
            return Err("projected slice requires owned Copy local".into());
        }
        // Find the last use. A local defined inside the continuation cannot
        // be used after it; abrupt transfers cannot cross its boundary.
        let mut later = Uses::default();
        if let Some(tail) = b.expr {
            later.visit_expr(tail);
        }
        if later.keys.contains(&key) || later.escape {
            return Err("escaping projected slice".into());
        }
        let mut end = None;
        for (i, stmt) in b.stmts.iter().enumerate().skip(index + 1).rev() {
            let mut uses = Uses::default();
            uses.visit_stmt(stmt);
            if uses.escape {
                return Err("projected slice control flow".into());
            }
            if end.is_none() && !uses.keys.contains(&key) {
                later.keys.extend(uses.keys);
                continue;
            }
            end.get_or_insert(i);
            if uses.keys.iter().any(|&id| {
                id != key
                    && (id == local
                        || !tcx.type_is_copy_modulo_regions(env, self.check.raw.node_type(id)))
            }) {
                return Err("projected slice capture".into());
            }
            match stmt.kind {
                StmtKind::Let(binding)
                    if binding.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::NONE, id, _, None) =
                            binding.pat.kind
                        && !later.keys.contains(&id)
                        && tcx.type_is_copy_modulo_regions(
                            env,
                            self.check.raw.pat_ty(binding.pat),
                        ) => {}
                StmtKind::Semi(expr)
                    if let E::Assign(lhs, _, _) = expr.kind
                        && let E::Index(base, _, _) = lhs.kind
                        && self.place_root(base) == Some(key) => {}
                StmtKind::Semi(expr) | StmtKind::Expr(expr)
                    if self.range_slice_writes(expr, key) => {
                    let E::Match(_, [outer], _) = (match expr.kind {
                        E::DropTemps(inner) => inner.kind,
                        kind => kind,
                    }) else { unreachable!() };
                    let E::Loop(body, ..) = outer.body.kind else { unreachable!() };
                    let (_, some) = Self::for_loop_step(body)?;
                    let E::Block(body, _) = some.body.kind else { unreachable!() };
                    if uses.mutations != body.stmts.len() {
                        return Err("projected slice capture".into());
                    }
                }
                _ => return Err("unsupported projected slice use".into()),
            }
        }
        let end = end.ok_or("unused projected slice")? + 1;
        self.slice_owners.insert(local);
        if self.key.args.is_some() {
            let (target, _) = self.resolved(method, self.check.node_args(init.hir_id));
            if target == method || projected_slice_field(tcx, target).is_none() {
                return Err("unproven specialized slice operation".into());
            }
        }
        let parameter = self.ty(self.check.instantiate(element))?;
        let Some((projection, root)) = local_projection else {
            let source = self.check.raw.expr_ty(receiver);
            let name = self.scoped_slice_witness(owner, method, source, element);
            let slot = self.local_name(key);
            let value = self.expr(receiver)?;
            let call = format!("{name}.with_slice(mut {value}, {{ (mut {slot}: [{parameter}]) -> () => ");
            return Ok(Some(SliceScope { end, start, call }));
        };
        let witness = NestedWitness {
            path: projection,
            index: root,
            slice: Some(method),
        };
        let receiver_type = self.ty(actual)?;
        let slot = self.local_name(key);
        let value = self.expr(receiver)?;
        let call = format!(
            "{}.with_slice<{receiver_type}>(mut {value}, {{ (mut {slot}: [{parameter}]) -> () => ",
            witness.name(tcx)
        );
        self.slice_operation(owner, method, def_id, Some(witness));
        Ok(Some(SliceScope { end, start, call }))
    }

    fn slice_operation(
        &mut self,
        owner: DefId,
        method: DefId,
        def_id: DefId,
        nested_witness: Option<NestedWitness>,
    ) {
        let name = "with_slice".to_owned();
        let field = projection_name(self.tcx, "Self", def_id);
        let declaration = format!("fn {name}(mut arg0: Self, action: (mut [{field}]) -> ()) -> ()");
        self.operations.push(Operation {
            owner,
            method,
            name,
            declaration,
            result: "()".into(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            witness: nested_witness.is_none().then_some(Witness::Slice),
            byte_buffer_args: Vec::new(),
            nested_witness,
        });
    }
}
