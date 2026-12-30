//! One host loan, scoped to the entire entry point. Rust keeps the cell and
//! its guard. Some carries the projection under try_borrow[_mut], None is
//! a conflict. The host stores the changed fields or cursor through that
//! same guard before releasing it. No second handle can observe a
//! detached state in the meantime.
use super::{E, Types, ident, local_path, snapshot_literal};
use crate::LangItem;
use hir::{BindingMode, HirId, PatKind, StmtKind, def::Res};
use rustc_middle::ty::{self, Ty};

pub struct RcLoan {
    pub exclusive: bool,
    pub guard_stmt: Option<HirId>,
    pub projections: Vec<(HirId, String)>,
    pub iterator_call: Option<(HirId, hir::def_id::DefId)>,
    pub forwarded_guard: Option<HirId>,
}

fn scalar(ty: Ty<'_>) -> bool {
    (ty.is_numeric() || ty.is_bool() || ty.is_char()) && !crate::types::wide_int(ty)
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx ty::TypeckResults<'tcx>,
    payload: Ty<'tcx>,
    guard: HirId,
    loan: RcLoan,
}

impl<'tcx> Proof<'_, 'tcx> {
    fn project(&mut self, expr: &'tcx hir::Expr<'tcx>, site: HirId, suffix: &str) -> Option<()> {
        let E::Field(base, field) = expr.kind else {
            return None;
        };
        if !(base.hir_id == self.guard || local_path(base, self.guard))
            || self.check.expr_ty_adjusted(base) != self.payload
        {
            return None;
        }
        let id = self.payload.ty_adt_def()?.did();
        if !self.types.names.contains_key(&id)
            && self.types.views.get(&id)?.fields.get(&field.name) != Some(&None)
        {
            return None;
        }
        self.loan
            .projections
            .push((site, format!("{}{suffix}", ident(field))));
        Some(())
    }

    // Only primitive operands, ordinary control flow and stores through the
    // proved guard. In particular there is no early exit, panic, user Drop,
    // overloaded operator or escape between the first store and writeback.
    fn operation(&mut self, expr: &'tcx hir::Expr<'tcx>) -> Option<()> {
        let ty = self.check.expr_ty(expr);
        if (!ty.is_unit() && !scalar(ty))
            || !self.check.expr_adjustments(expr).is_empty()
            || self.check.type_dependent_def_id(expr.hir_id).is_some()
        {
            return None;
        }
        match expr.kind {
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_))
                    && scalar(ty) => {}
            E::Lit(lit) if snapshot_literal(self.types.tcx, ty, lit.node) => {}
            E::Field(..) if scalar(ty) => self.project(expr, expr.hir_id, "")?,
            E::Assign(lhs, rhs, _) if self.loan.exclusive && matches!(lhs.kind, E::Field(..)) => {
                self.operation(lhs)?;
                self.operation(rhs)?;
            }
            E::DropTemps(inner) | E::Unary(hir::UnOp::Not, inner) => self.operation(inner)?,
            E::Binary(op, lhs, rhs)
                if op.node.is_comparison()
                    || matches!(op.node, hir::BinOpKind::And | hir::BinOpKind::Or) =>
            {
                self.operation(lhs)?;
                self.operation(rhs)?;
            }
            E::If(cond, yes, no) => {
                self.operation(cond)?;
                self.operation(yes)?;
                if let Some(no) = no {
                    self.operation(no)?;
                }
            }
            E::Block(block, None) => {
                for stmt in block.stmts {
                    if Some(stmt.hir_id) == self.loan.guard_stmt {
                        continue;
                    }
                    match stmt.kind {
                        StmtKind::Let(local)
                            if matches!(
                                local.pat.kind,
                                PatKind::Binding(BindingMode::NONE, _, _, None)
                            ) && local.els.is_none()
                                && scalar(self.check.pat_ty(local.pat)) =>
                        {
                            self.operation(local.init?)?;
                        }
                        StmtKind::Expr(e) | StmtKind::Semi(e) => self.operation(e)?,
                        _ => return None,
                    }
                }
                if let Some(tail) = block.expr {
                    self.operation(tail)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

impl<'tcx> Types<'tcx> {
    // A single unconditional poll through a temporary guard. The host
    // keeps the Rc and its borrow flag live, even across trait dispatch.
    fn rc_iterator_loan(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, RcLoan)> {
        let [first] = body.params else { return None };
        let PatKind::Binding(BindingMode::NONE, binding, _, None) = first.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else { return None };
        let tail = block.expr?;
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        if !block.stmts.is_empty() || !check.expr_adjustments(body.value).is_empty()
            || !check.expr_adjustments(tail).is_empty()
        {
            return None;
        }
        let (call, exclusive) = match tail.kind {
            E::MethodCall(..) => (tail, true),
            E::Tup([low, high]) if matches!(low.kind, E::Lit(_))
                && check.expr_ty(low).is_usize()
                && let E::Field(call, field) = high.kind
                && field.name.as_str() == "1"
                && check.expr_adjustments(high).is_empty() => (call, false),
            _ => return None,
        };
        let E::MethodCall(_, guard, [], _) = call.kind else { return None };
        let E::MethodCall(_, handle, [], _) = guard.kind else { return None };
        let E::Field(base, _) = handle.kind else { return None };
        let ty::Ref(_, owner, _) = *check.expr_ty(base).kind() else { return None };
        let def = owner.ty_adt_def()?;
        if !local_path(base, binding) || !def.is_struct() || !def.did().is_local()
            || def.all_fields().count() != 1 || def.has_dtor(tcx)
            || check.expr_ty_adjusted(base) != owner
            || !check.expr_adjustments(call).is_empty()
        {
            return None;
        }
        let rc = check.expr_ty(handle);
        let borrow = if exclusive { "borrow_mut" } else { "borrow" };
        let payload = self.rc_guard_payload(check, guard, rc, borrow)?;
        let ty::Param(param) = *payload.kind() else { return None };
        let method = check.type_dependent_def_id(call.hir_id)?;
        let tr = tcx.trait_of_assoc(method)?;
        let valid = match (exclusive, tcx.item_name(method).as_str()) {
            (true, "next") | (false, "size_hint") => tcx.is_lang_item(tr, LangItem::Iterator),
            (true, "next_back") => tcx.crate_name(tr.krate).as_str() == "core"
                && tcx.item_name(tr).as_str() == "DoubleEndedIterator",
            _ => false,
        };
        if !valid || check.node_args(call.hir_id).type_at(0) != payload
            || check.expr_ty_adjusted(guard).peel_refs() != payload
            || check.expr_ty_adjusted(handle).peel_refs() != self.rc_target(rc)?
        {
            return None;
        }
        let cursor = crate::types::type_param_name(param.name, param.index);
        Some((format!("Option<{cursor}>"), RcLoan {
            exclusive,
            guard_stmt: None,
            projections: Vec::new(),
            iterator_call: Some((call.hir_id, method)),
            forwarded_guard: None,
        }))
    }

    // The only argument evaluated while the cell is borrowed is a scalar
    // parameter. The callee receives the same exclusive place as in Rust.
    fn cell_forward(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, RcLoan)> {
        let [first, second] = body.params else { return None };
        let PatKind::Binding(BindingMode::NONE, binding, _, None) = first.pat.kind else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE, value, _, None) = second.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else { return None };
        let call = match (block.stmts, block.expr) {
            ([], Some(call)) => call,
            ([stmt], None) if let StmtKind::Semi(call) = stmt.kind => call,
            _ => return None,
        };
        let E::MethodCall(_, guard, [arg], _) = call.kind else { return None };
        let E::MethodCall(_, handle, [], _) = guard.kind else { return None };
        let E::Field(base, _) = handle.kind else { return None };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = owner.ty_adt_def()?;
        let cell = check.expr_ty(handle);
        let payload = self.cell_guard_payload(check, guard, cell, "borrow_mut")?;
        let method = check.type_dependent_def_id(call.hir_id)?;
        let output = check.expr_ty(call);
        if !output.is_unit() {
            block.expr?;
            let item = self.option_payload(output)?;
            let ty::Alias(_, alias) = item.kind() else { return None };
            let ty::AliasTyKind::Projection { def_id } = alias.kind else { return None };
            if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
                || !matches!(alias.args.type_at(0).kind(), ty::Param(_))
            {
                return None;
            }
        }
        if !local_path(base, binding) || !local_path(arg, value) || !scalar(check.expr_ty(arg))
            || !check.expr_adjustments(arg).is_empty() || !check.expr_adjustments(call).is_empty()
            || !check.expr_adjustments(body.value).is_empty() || check.expr_ty_adjusted(base) != owner
            || check.expr_ty_adjusted(handle).peel_refs() != cell
            || !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
            || !method.is_local() || tcx.trait_of_assoc(method).is_some()
            || !matches!(check.expr_ty_adjusted(guard).kind(),
                ty::Ref(_, target, hir::Mutability::Mut) if *target == payload)
            || !self.names.contains_key(&payload.ty_adt_def()?.did())
        {
            return None;
        }
        let mut cells = def.all_fields().filter(|field| {
            tcx.type_of(field.did).instantiate_identity().skip_normalization()
                .ty_adt_def().is_some_and(|d| tcx.is_diagnostic_item(rustc_span::sym::RefCell, d.did()))
        });
        let selected = &def.non_enum_variant().fields[check.field_index(handle.hir_id)];
        if cells.next()?.did != selected.did || cells.next().is_some() {
            return None;
        }
        let state = self.signature_type(payload).ok()?;
        Some((format!("Option<{state}>"), RcLoan {
            exclusive: true,
            guard_stmt: None,
            projections: Vec::new(),
            iterator_call: None,
            forwarded_guard: Some(guard.hir_id),
        }))
    }

    pub fn rc_loan(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, RcLoan)> {
        if let Some(loan) = self.tagged_loan(body) {
            return Some(loan);
        }
        if let Some(loan) = self.cell_forward(body) {
            return Some(loan);
        }
        if let Some(loan) = self.rc_iterator_loan(body) {
            return Some(loan);
        }
        let [first, rest @ ..] = body.params else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE, binding, _, None) = first.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        // A temporary guard must be reached unconditionally. The RHS of an
        // inline assignment is checked below before moving the borrow earlier.
        let (guard, local, clone) = match (block.stmts, block.expr) {
            ([stmt, ..], _) if let StmtKind::Let(init) = stmt.kind => {
                let PatKind::Binding(BindingMode::NONE | BindingMode::MUT, id, _, None) =
                    init.pat.kind
                else {
                    return None;
                };
                if init.els.is_some() {
                    return None;
                }
                (init.init?, Some((stmt.hir_id, id)), None)
            }
            _ => {
                let expr = match (block.stmts, block.expr) {
                    ([], Some(tail)) => tail,
                    ([stmt], None) if let StmtKind::Semi(expr) = stmt.kind => expr,
                    _ => return None,
                };
                match expr.kind {
                    E::Assign(lhs, _, _) if let E::Field(guard, _) = lhs.kind => {
                        (guard, None, None)
                    }
                    E::MethodCall(_, field, [], _) if let E::Field(guard, _) = field.kind => {
                        (guard, None, Some((expr, field)))
                    }
                    _ => return None,
                }
            }
        };
        let E::MethodCall(_, handle, [], _) = guard.kind else {
            return None;
        };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let method = check.type_dependent_def_id(guard.hir_id)?;
        let exclusive = match tcx.item_name(method).as_str() {
            "borrow_mut" if clone.is_none() && check.expr_ty(body.value).is_unit() => true,
            "borrow" if local.is_some() || clone.is_some() => false,
            _ => return None,
        };
        if !check.expr_adjustments(body.value).is_empty()
            || rest.iter().any(|param| {
                !scalar(check.pat_ty(param.pat))
                    || !matches!(
                        param.pat.kind,
                        PatKind::Binding(BindingMode::NONE, _, _, None)
                    )
            })
        {
            return None;
        }
        let rc = match handle.kind {
            E::Field(base, _) if local_path(base, binding) => {
                let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
                    return None;
                };
                let def = owner.ty_adt_def()?;
                let rc = check.expr_ty(handle);
                // The input is the payload alone. Its type must identify a
                // unique declared slot even on a larger generic receiver.
                if !def.is_struct()
                    || check.expr_ty_adjusted(base) != owner
                    || def.has_dtor(tcx)
                    || def
                        .all_fields()
                        .filter(|f| {
                            tcx.type_of(f.did)
                                .instantiate_identity()
                                .skip_normalization()
                                == rc
                        })
                        .count()
                        != 1
                    || tcx
                        .type_of(
                            def.non_enum_variant().fields[check.field_index(handle.hir_id)].did,
                        )
                        .instantiate_identity()
                        .skip_normalization()
                        != rc
                {
                    return None;
                }
                rc
            }
            _ if local_path(handle, binding) => {
                let ty::Ref(_, rc, hir::Mutability::Not) = *check.expr_ty(handle).kind() else {
                    return None;
                };
                rc
            }
            _ => return None,
        };
        let payload = self.rc_guard_payload(check, guard, rc, tcx.item_name(method).as_str())?;
        let ty::Adt(state, args) = *payload.kind() else {
            return None;
        };
        if !state.is_struct() || !args.is_empty() || state.has_dtor(tcx) || !state.did().is_local()
        {
            return None;
        }
        let mut proof = Proof {
            types: self,
            check,
            payload,
            guard: local.map_or(guard.hir_id, |(_, id)| id),
            loan: RcLoan {
                exclusive,
                guard_stmt: local.map(|(stmt, _)| stmt),
                projections: Vec::new(),
                iterator_call: None,
                forwarded_guard: None,
            },
        };
        if let Some((call, field)) = clone {
            // String and Option<String> have closed, standard Clone impls.
            // Matching the method alone would permit a user implementation.
            let ty = check.expr_ty(field);
            let inner = self.option_payload(ty).unwrap_or(ty);
            if !rest.is_empty()
                || !tcx.is_lang_item(inner.ty_adt_def()?.did(), LangItem::String)
                || !tcx.is_lang_item(check.type_dependent_def_id(call.hir_id)?, LangItem::CloneFn)
                || check.expr_ty(call) != ty
                || check.expr_ty_adjusted(field).peel_refs() != ty
                || !check.expr_adjustments(call).is_empty()
                || block.expr.is_none()
                || self.rc_cell_read(body).is_some()
            {
                return None;
            }
            proof.project(field, call.hir_id, ".clone()")?;
        } else {
            proof.operation(body.value)?;
        }
        if proof.loan.projections.is_empty() {
            return None;
        }
        let snapshot = if self.names.contains_key(&state.did()) {
            let env = ty::TypingEnv::post_analysis(tcx, binding.owner.def_id);
            if !self.view_field(payload, env) {
                return None;
            }
            self.signature_type(payload).ok()?
        } else {
            self.views.get(&state.did())?;
            self.view_type(state.did(), payload).ok()?
        };
        Some((format!("Option<{snapshot}>"), proof.loan))
    }
}

// A tagged handle can read the guarded record and its own scalar tag.
// Rust keeps the Rc, the tag and the guard. The host supplies the pair
// only for the duration of this call. Neither handle can be forwarded.
struct TaggedLoan<'tcx> {
    check: &'tcx ty::TypeckResults<'tcx>,
    tcx: ty::TyCtxt<'tcx>,
    owner: HirId,
    guard: HirId,
    payload: Ty<'tcx>,
    tag: rustc_span::Symbol,
    projections: Vec<(HirId, String)>,
    reads_tag: bool,
    uses_guard: bool,
    invalid: bool,
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for TaggedLoan<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        match expr.kind {
            E::Field(base, field) if local_path(base, self.owner) && field.name == self.tag => {
                // The handle's tag is read-only even for a mutable poll.
                self.invalid |= !matches!(
                    self.tcx.parent_hir_node(expr.hir_id),
                    hir::Node::Expr(hir::Expr {
                        kind: E::Binary(..) | E::Unary(hir::UnOp::Not, _),
                        ..
                    })
                );
                self.reads_tag = true;
                self.projections.push((expr.hir_id, "1".into()));
            }
            E::Field(base, _)
                if local_path(base, self.guard)
                    && self.check.expr_ty_adjusted(base) == self.payload =>
            {
                self.uses_guard = true;
                self.projections.push((base.hir_id, "0".into()));
            }
            // An early return writes the state back before reading the
            // result. Only a detached local can be returned in that order.
            E::Ret(Some(value))
                if matches!(value.kind,
                E::Path(hir::QPath::Resolved(_, path)) if matches!(path.res, Res::Local(_)))
                    && self.check.expr_adjustments(value).is_empty() =>
            {
                self.visit_expr(value)
            }
            E::Match(_, _, hir::MatchSource::Normal) => hir::intravisit::walk_expr(self, expr),
            E::Closure(_) | E::Ret(_) | E::Loop(..) | E::Match(..) => self.invalid = true,
            _ if local_path(expr, self.owner) || local_path(expr, self.guard) => {
                self.invalid = true
            }
            _ => hir::intravisit::walk_expr(self, expr),
        }
    }
}

impl<'tcx> Types<'tcx> {
    fn tagged_loan(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, RcLoan)> {
        use hir::intravisit::Visitor;
        let [first] = body.params else { return None };
        let PatKind::Binding(BindingMode::NONE, owner, _, None) = first.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [stmt, rest @ ..] = block.stmts else {
            return None;
        };
        let StmtKind::Let(local) = stmt.kind else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE | BindingMode::MUT, guard, _, None) = local.pat.kind
        else {
            return None;
        };
        let init = local.init?;
        let E::MethodCall(_, handle, [], _) = init.kind else {
            return None;
        };
        let E::Field(base, slot) = handle.kind else {
            return None;
        };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let ty::Ref(_, record, mutability) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = record.ty_adt_def()?;
        let rc = check.expr_ty(handle);
        let exclusive = mutability.is_mut();
        let borrow = if exclusive { "borrow_mut" } else { "borrow" };
        let payload = self.rc_guard_payload(check, init, rc, borrow)?;
        let data = payload.ty_adt_def()?;
        let result = check.expr_ty(body.value);
        if exclusive {
            let item = self.option_payload(result)?;
            let ty::Alias(_, alias) = item.kind() else {
                return None;
            };
            let ty::AliasTyKind::Projection { def_id } = alias.kind else {
                return None;
            };
            if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
                || !matches!(alias.args.type_at(0).kind(), ty::Param(_))
            {
                return None;
            }
        } else {
            let ty::Tuple(parts) = *result.kind() else {
                return None;
            };
            if parts.len() != 2
                || !parts[0].is_usize()
                || self.option_payload(parts[1])? != parts[0]
            {
                return None;
            }
        }
        if !local_path(base, owner)
            || check.expr_ty_adjusted(base) != record
            || check.expr_ty_adjusted(handle).peel_refs() != self.rc_target(rc)?
            || !check.expr_adjustments(init).is_empty()
            || local.els.is_some()
            || !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || def.all_fields().count() != 2
            || !data.did().is_local()
            || !data.is_struct()
            || data.has_dtor(tcx)
            || !self.names.contains_key(&data.did())
            || !check.expr_adjustments(body.value).is_empty()
            || !check.expr_adjustments(block.expr?).is_empty()
        {
            return None;
        }
        let tag = def.all_fields().find(|f| f.name != slot.name)?;
        if !tcx
            .type_of(tag.did)
            .instantiate_identity()
            .skip_normalization()
            .is_bool()
        {
            return None;
        }
        let mut uses = TaggedLoan {
            tcx,
            check,
            owner,
            guard,
            payload,
            tag: tag.name,
            projections: Vec::new(),
            reads_tag: false,
            uses_guard: false,
            invalid: false,
        };
        for statement in rest {
            uses.visit_stmt(statement);
        }
        uses.visit_expr(block.expr?);
        if uses.invalid || !uses.reads_tag || !uses.uses_guard {
            return None;
        }
        let state = self.signature_type(payload).ok()?;
        Some((
            format!("Option<({state}, bool)>"),
            RcLoan {
                exclusive,
                guard_stmt: Some(stmt.hir_id),
                projections: uses.projections,
                iterator_call: None,
                forwarded_guard: None,
            },
        ))
    }
}
