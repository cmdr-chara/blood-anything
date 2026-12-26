use super::*;
use hir::def::DefKind;

fn scalar(ty: Ty<'_>) -> bool {
    ty.is_bool() || ty.is_char() || (ty.is_integral() && !wide_int(ty))
}

impl<'tcx> Lower<'_, 'tcx> {
    // Only accept the pinned std thread_local! eager expansion. The macro
    // puts the user's const initializer in a separate const item. Lazy
    // initializers instead contain a function with observable first access.
    pub(super) fn thread_local_init(
        &self,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<DefId>, String> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *self.check.expr_ty(receiver).kind() else {
            return Ok(None);
        };
        if tcx.crate_name(method.krate).as_str() != "std"
            || tcx.trait_of_assoc(method).is_some()
            || tcx.def_path_str(def.did()) != "std::thread::LocalKey"
        {
            return Ok(None);
        }
        let E::Path(ref path) = receiver.kind else {
            return Err("indirect thread-local key".into());
        };
        let Res::Def(DefKind::Const, key) = self.check.qpath_res(path, receiver.hir_id) else {
            return Err("indirect thread-local key".into());
        };
        let local = key.as_local().ok_or("external thread-local key")?;
        let body = tcx.hir_body_owned_by(local).value;
        let expansion = body.span.ctxt().outer_expn_data();
        let Some(mac) = expansion.macro_def_id else {
            return Err("unknown thread-local key".into());
        };
        if !mac.is_local()
            && tcx.def_path_str(mac) == "std::thread::local_impl::thread_local_inner"
            && let E::Block(block, _) = body.kind
            && let [stmt] = block.stmts
            && let StmtKind::Item(item) = stmt.kind
            && let init = item.owner_id.to_def_id()
            && tcx.def_kind(init) == DefKind::Const
            && tcx.item_name(init).as_str() == "__RUST_STD_INTERNAL_INIT"
            && tcx.type_of(init).skip_binder() == args.type_at(0)
        {
            return Ok(Some(init));
        }
        Err("unproven thread-local initializer".into())
    }

    // Permit only value computations. Even for immutable data the address
    // of the callback argument can distinguish threads or different keys.
    fn tls_value_expr(&self, expr: &Expr<'tcx>) -> bool {
        let value = |e| self.tls_value_expr(e);
        if !scalar(self.check.expr_ty(expr)) {
            return false;
        }
        match expr.kind {
            E::Lit(_) | E::Path(_) => true,
            E::Block(block, _) => block.stmts.is_empty() && block.expr.is_some_and(value),
            E::DropTemps(x) | E::Cast(x, _) => value(x),
            E::Unary(UnOp::Deref, x) => {
                matches!(x.kind, E::Path(_))
                    && matches!(self.check.expr_ty(x).kind(),
                    ty::Ref(_, inner, hir::Mutability::Not) if scalar(*inner))
            }
            E::Unary(_, x) => value(x),
            E::Binary(_, x, y) => value(x) && value(y),
            E::If(test, yes, Some(no)) => value(test) && value(yes) && value(no),
            E::MethodCall(_, x, args, _) => {
                self.check
                    .type_dependent_def_id(expr.hir_id)
                    .is_some_and(|id| {
                        self.tcx.crate_name(id.krate).as_str() == "core"
                            && self.tcx.trait_of_assoc(id).is_none()
                    })
                    && (value(x)
                        || (matches!(x.kind, E::Path(_))
                            && scalar(self.check.expr_ty(x).peel_refs())))
                    && args.iter().all(value)
            }
            _ => false,
        }
    }

    pub(super) fn thread_local_with(&mut self, init: DefId, callback: &'tcx Expr<'tcx>) -> Code {
        let ty = self.tcx.type_of(init).skip_binder();
        if !scalar(ty)
            || !matches!(callback.kind, E::Closure(c)
                if self.tls_value_expr(self.tcx.hir_body(c.body).value))
        {
            return Err("non-value thread-local callback".into());
        }
        let value = self.constant(init)?;
        let local = self.unique_local(format!(
            "baThreadValue{}",
            callback.hir_id.local_id.as_u32()
        ));
        let mut lines = vec![format!("let {local}: {} = {value}", self.ty(ty)?)];
        let result = self.closure(callback, &[&local], &mut lines)?;
        lines.push(result);
        Ok(block(&lines))
    }
}
