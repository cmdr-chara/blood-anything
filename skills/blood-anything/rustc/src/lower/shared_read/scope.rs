//! Keep a live Ref or RefMut for a lexical scope of scalar accesses.
//! Field services operate on that guard, never reborrow the cell. This
//! preserves short-circuit reads and writes before a later trap.
use super::*;
use hir::HirId;

#[derive(PartialEq)]
pub(super) struct Scope {
    binding: HirId,
    guard: transfer::Guard,
    fields: Vec<Field>,
}

#[derive(PartialEq)]
struct Field {
    id: DefId,
    place: HirId,
    assignment: Option<(HirId, HirId)>,
}

fn plain(t: Ty<'_>) -> bool {
    scalar(t) || matches!(t.kind(), ty::Tuple(items) if items.iter().all(plain))
}

struct Proof<'tcx> {
    check: &'tcx TypeckResults<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    payload: Ty<'tcx>,
    scope: Scope,
    exclusive: bool,
}

impl<'tcx> Proof<'tcx> {
    fn field(&mut self, place: &'tcx Expr<'tcx>, assignment: Option<(HirId, HirId)>) -> Option<()> {
        let E::Field(base, _) = place.kind else {
            return None;
        };
        let E::Path(ref path) = base.kind else {
            return None;
        };
        let check = self.check;
        if check.qpath_res(path, base.hir_id) != Res::Local(self.scope.binding)
            || check.expr_ty_adjusted(base) != self.payload
            || !scalar(check.expr_ty(place))
            || !check.expr_adjustments(place).is_empty()
        {
            return None;
        }
        let record = self.payload.ty_adt_def()?;
        if !record.is_struct() || record.repr().packed() {
            return None;
        }
        self.scope.fields.push(Field {
            id: record.non_enum_variant().fields[check.field_index(place.hir_id)].did,
            place: place.hir_id,
            assignment,
        });
        Some(())
    }

    fn statements(
        &mut self,
        stmts: &'tcx [hir::Stmt<'tcx>],
        tail: Option<&'tcx Expr<'tcx>>,
    ) -> Option<()> {
        for stmt in stmts {
            let (StmtKind::Expr(e) | StmtKind::Semi(e)) = stmt.kind else {
                return None;
            };
            if !self.check.expr_ty(e).is_unit() && !self.check.expr_ty(e).is_never() {
                return None;
            }
            self.visit(e)?;
        }
        if let Some(tail) = tail {
            self.visit(tail)?;
        }
        Some(())
    }

    fn visit(&mut self, e: &'tcx Expr<'tcx>) -> Option<()> {
        let check = self.check;
        let ty = check.expr_ty(e);
        if !ty.is_never() && (!plain(ty) || !check.expr_adjustments(e).is_empty()) {
            return None;
        }
        if check.type_dependent_def_id(e.hir_id).is_some() {
            return None;
        }
        match e.kind {
            E::Field(..) => self.field(e, None)?,
            E::Assign(lhs, rhs, _) if self.exclusive => {
                self.visit(rhs)?;
                self.field(lhs, Some((e.hir_id, rhs.hir_id)))?;
            }
            E::Path(_) if parameter(self.body, e)? > 0 && scalar(ty) => (),
            E::Lit(_) if scalar(ty) => (),
            E::Tup(items) => {
                for item in items {
                    self.visit(item)?;
                }
            }
            E::Cast(x, _) | E::Unary(hir::UnOp::Not | hir::UnOp::Neg, x) | E::DropTemps(x) => {
                self.visit(x)?
            }
            E::Binary(_, x, y) => {
                self.visit(x)?;
                self.visit(y)?;
            }
            E::If(cond, yes, no) => {
                self.visit(cond)?;
                self.visit(yes)?;
                if let Some(no) = no {
                    self.visit(no)?;
                }
            }
            E::Block(inner, None) => self.statements(inner.stmts, inner.expr)?,
            E::Ret(value) => {
                if let Some(x) = value {
                    self.visit(x)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

impl Scope {
    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<(CellPath, Self)> {
        let E::Block(root, None) = body.value.kind else {
            return None;
        };
        let [first, rest @ ..] = root.stmts else {
            return None;
        };
        let StmtKind::Let(local) = first.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, binding, _, None) =
            local.pat.kind
        else {
            return None;
        };
        let init = local.init?;
        let check = types.tcx.typeck_body(body.id());
        if local.els.is_some() || !check.expr_adjustments(init).is_empty() || !plain(result) {
            return None;
        }
        for (method, exclusive) in [("borrow", false), ("borrow_mut", true)] {
            let Some((path, payload)) = CellPath::via(types, body, init, method) else {
                continue;
            };
            let mut proof = Proof {
                check,
                body,
                payload,
                exclusive,
                scope: Self {
                    binding,
                    guard: transfer::Guard::local(exclusive),
                    fields: Vec::new(),
                },
            };
            proof.statements(rest, root.expr)?;
            if !proof.scope.fields.is_empty() {
                return Some((path, proof.scope));
            }
        }
        None
    }

    pub(super) fn lower<'tcx>(
        &self,
        lower: &mut Lower<'_, 'tcx>,
        body: &'tcx hir::Body<'tcx>,
        path: &CellPath,
    ) -> Code {
        let E::Block(root, None) = body.value.kind else {
            return Err("expected guard block".into());
        };
        let (service, acquire) = self.guard.acquire(lower, path)?;
        let lease = self.guard.output(&lower.program.types, path)?;
        let live = lower.unique_local("baLive".into());
        let mut lines = vec![
            format!("let {live}: {lease} = move {acquire}"),
            format!("defer {{ {service}.release(move {live}) }}"),
        ];
        // RHS reads have already been visited by the time a write is emitted.
        for op in &self.fields {
            let ty = lower.ty(lower.check.expr_ty(lower.tcx.hir_expect_expr(op.place)))?;
            let field = lower.tcx.def_path_str(op.id);
            let (verb, sig) = if op.assignment.is_some() {
                ("Set", format!("fn put(ticket: u64, value: {ty});"))
            } else {
                ("Get", format!("fn read(ticket: u64) -> {ty};"))
            };
            let name = format!("{lease}{verb}{}", identity(op.id));
            if lower.unique_local(name.clone()) != name {
                return Err("shadowed guard field service".into());
            }
            let decl =
                format!("pub service {name} {{\n    // {field} on the live guard.\n    {sig}\n}}");
            if lower
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(name.clone())
                .or_insert_with(|| decl.clone())
                != &decl
            {
                return Err("conflicting guard field provider".into());
            }
            lower.effects.needs.insert(name.clone());
            let (id, code) = if let Some((id, rhs)) = op.assignment {
                let value = lower.expr(lower.tcx.hir_expect_expr(rhs))?;
                (id, format!("{name}.put({live}.ticket, {value})"))
            } else {
                (op.place, format!("{name}.read({live}.ticket)"))
            };
            lower.expr_substitutions.insert(id, code);
        }
        for stmt in &root.stmts[1..] {
            let (StmtKind::Expr(e) | StmtKind::Semi(e)) = stmt.kind else {
                return Err("unexpected guard binding".into());
            };
            lines.push(lower.expr(e)?);
        }
        if let Some(tail) = root.expr {
            lines.push(lower.expr(tail)?);
        }
        Ok(block(&lines))
    }
}
