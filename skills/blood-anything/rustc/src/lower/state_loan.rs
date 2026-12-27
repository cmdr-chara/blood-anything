use super::*;
use crate::program::Function;

// The only data that must cross a call boundary beside the exclusive
// referent is an owned tag. Neither unpacking nor consuming it may run Drop.
pub(crate) fn state_loan<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
    let ty::Adt(def, args) = *ty.kind() else {
        return None;
    };
    if !def.did().is_local() || !def.is_enum() || def.variants().len() != 1 || def.has_dtor(tcx) {
        return None;
    }
    let fields = &def.variants().iter().next()?.fields;
    let [first, second] = fields.raw.as_slice() else {
        return None;
    };
    let loan = first.ty(tcx, args).skip_normalization();
    let state = second.ty(tcx, args).skip_normalization();
    let ty::Ref(_, owner, hir::Mutability::Mut) = *loan.kind() else {
        return None;
    };
    let ty::Adt(tag, params) = *state.kind() else {
        return None;
    };
    if !owner.is_adt()
        || !tag.did().is_local()
        || !tag.is_enum()
        || !params.is_empty()
        || tag.has_dtor(tcx)
        || tag.variants().iter().any(|v| !v.fields.is_empty())
    {
        return None;
    }
    Some((loan, state))
}

impl<'tcx> Lower<'_, 'tcx> {
    fn state_owner(&self, expr: &Expr<'tcx>) -> bool {
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        matches!(body.params[0].pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
            if matches!(expr.kind, E::Path(ref path) if self.check.qpath_res(path, expr.hir_id) == Res::Local(id)))
            && self.check.expr_adjustments(expr).iter().all(|a| {
                matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
    }

    // A call producing the split representation is valid only in tail
    // position, forwarding the same place. In particular no local variable
    // or generic argument can accidentally store just the tag as a loan.
    pub(super) fn check_state_forward(
        &self,
        callee: &Function<'tcx>,
        args: &[&Expr<'tcx>],
    ) -> Result<(), String> {
        let caller = &self.program.functions[&self.key];
        if caller.state_input != callee.state_input
            || caller.state_output != callee.state_output
            || !args.first().is_some_and(|arg| {
                self.state_owner(arg)
                    && self
                        .tcx
                        .hir_parent_iter(arg.hir_id)
                        .next()
                        .is_some_and(|(id, _)| self.result_exits.contains(&id))
            })
        {
            return Err("unproven state loan forwarding".into());
        }
        Ok(())
    }

    pub(crate) fn state_loan_body(&mut self, body: &'tcx hir::Body<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        if function.state_output {
            // Reject exits which could hide a different lender (a local
            // Result, a labelled break or a computed block, for example).
            for &site in &self.result_exits {
                let e = self.tcx.hir_expect_expr(site);
                match e.kind {
                    E::Block(_, None) | E::If(..) | E::DropTemps(_) | E::Use(..) | E::Ret(_) => (),
                    E::Match(_, _, MatchSource::Normal) => (),
                    E::Call(..) | E::MethodCall(..) => (),
                    _ if self.check.expr_ty(e).is_never() => (),
                    _ => return Err("indirect state loan return".into()),
                }
            }
            return self.expr(body.value);
        }

        // Consume a loan by destructuring the only variant. The referent
        // binding names the mutable Blood parameter itself, including when
        // the arm fails before its final expression.
        let E::Block(block, None) = body.value.kind else {
            return Err("state loan body".into());
        };
        let Some(tail) = block.expr.filter(|_| block.stmts.is_empty()) else {
            return Err("stored state loan".into());
        };
        let mut value = tail;
        if let E::Match(head, [arm], MatchSource::Normal) = tail.kind {
            if !self.state_owner(head) || arm.guard.is_some() {
                return Err("conditional state loan match".into());
            }
            let PatKind::Struct(_, fields, _) = arm.pat.kind else {
                return Err("state loan pattern".into());
            };
            value = arm.body;
            if !fields.is_empty() {
                if fields.len() != 2 || self.reads_state_owner(value) {
                    return Err("partially consumed state loan".into());
                }
                for field in fields {
                    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.pat.kind
                    else {
                        return Err("state loan binding".into());
                    };
                    let index = self.check.field_index(field.hir_id).as_usize();
                    self.bindings.insert(key, function.params[index].0.clone());
                }
                let lowered = self.expr(value)?;
                return Ok(super::block(&[lowered]));
            }
        }
        if !matches!(value.kind, E::Call(_, [arg]) if self.state_owner(arg)) {
            return Err("indirect state loan consumption".into());
        }
        let code = self.expr(value)?;
        if !self
            .calls
            .last()
            .is_some_and(|call| self.program.functions[&call.target].state_input)
        {
            return Err("state loan forwarded to an unknown operation".into());
        }
        Ok(super::block(&[code]))
    }

    fn reads_state_owner(&self, value: &'tcx Expr<'tcx>) -> bool {
        struct Uses<'a, 'tcx>(&'a Lower<'a, 'tcx>, bool);
        impl<'tcx> intravisit::Visitor<'tcx> for Uses<'_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if matches!(e.kind, E::Closure(..)) || self.0.state_owner(e) {
                    self.1 = true;
                } else {
                    intravisit::walk_expr(self, e);
                }
            }
        }
        let mut uses = Uses(self, false);
        intravisit::Visitor::visit_expr(&mut uses, value);
        uses.1
    }

    pub(super) fn state_result(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        if let E::Call(fun, [arg]) = e.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
        {
            if self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultErr)
            {
                return self.expr_unadjusted(e);
            }
            if self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultOk)
                && let E::Struct(_, fields, hir::StructTailExpr::None) = arg.kind
                && fields.len() == 2
                && let Some(owner) = fields
                    .iter()
                    .find(|f| self.check.field_index(f.hir_id).as_usize() == 0)
                && self.state_owner(owner.expr)
                && let Some(state) = fields
                    .iter()
                    .find(|f| self.check.field_index(f.hir_id).as_usize() == 1)
            {
                return self.value(state.expr);
            }
            return Err("unproven state loan constructor".into());
        }
        let before = self.calls.len();
        let code = self.expr_unadjusted(e)?;
        if !self.calls[before..]
            .last()
            .is_some_and(|call| self.program.functions[&call.target].state_output)
        {
            return Err("indirect state loan forwarding".into());
        }
        Ok(code)
    }
}
