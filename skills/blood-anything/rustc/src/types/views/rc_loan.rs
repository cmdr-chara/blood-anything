//! One host loan, scoped to the entire entry point. Rust keeps the Rc and
//! its guard. Some carries the projection under try_borrow[_mut], None is
//! a conflict. The host stores the changed scalar fields through that same
//! guard before releasing it. No second handle or callback can observe a
//! detached state in the meantime.
use super::{E, Types, ident, local_path, snapshot_literal};
use crate::LangItem;
use hir::{BindingMode, HirId, PatKind, StmtKind, def::Res};
use rustc_middle::ty::{self, Ty};

pub struct RcLoan {
    pub exclusive: bool,
    pub guard_stmt: Option<HirId>,
    pub projections: Vec<(HirId, String)>,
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
    pub fn rc_loan(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, RcLoan)> {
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
