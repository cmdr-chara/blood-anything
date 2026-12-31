//! A local FnOnce may move an owning field to one of several mutually
//! exclusive tail calls. Require direct calls, an unchanged shared
//! environment and an exact Result::map_err tail. No closure object or
//! copy of the captured resource needs to cross a Blood boundary.
use super::*;
use crate::program::loan_path_local;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn once_tail(
        &self,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Option<(hir::HirId, &'tcx Expr<'tcx>)> {
        let init = local.init?;
        let E::Closure(closure) = init.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return None;
        };
        let ty::Closure(_, args) = self.check.expr_ty(init).kind() else {
            return None;
        };
        if local.els.is_some()
            || !self.check.expr_adjustments(init).is_empty()
            || args.as_closure().kind_ty().to_opt_closure_kind() != Some(ty::ClosureKind::FnOnce)
            || self.in_closure
            || self.program.functions[&self.key].error.is_none()
        {
            return None;
        }
        let tcx = self.tcx;
        let outer = tcx.hir_body_owned_by(self.id.as_local()?);
        let inner = tcx.hir_body(closure.body);
        let [param] = inner.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, _, _, None) = param.pat.kind else {
            return None;
        };
        let ty = self.check.pat_ty(param.pat);
        if !self.program.types.is_copy(ty)
            || self.program.types.borrowed(ty)
            || self.has_interior_borrow(ty)
        {
            return None;
        }
        let E::Block(block, None) = inner.value.kind else {
            return None;
        };
        let tail = block.expr?;
        let E::MethodCall(_, source, [conversion], _) = tail.kind else {
            return None;
        };
        let map = self.check.type_dependent_def_id(tail.hir_id)?;
        if !block.stmts.is_empty()
            || !matches!(conversion.kind, E::Closure(_))
            || tcx.trait_of_assoc(map).is_some()
            || tcx.item_name(map).as_str() != "map_err"
            || result_parts(tcx, tcx.type_of(tcx.impl_of_assoc(map)?).skip_binder()).is_none()
            || result_parts(tcx, self.check.expr_ty(source)).is_none()
            || !self.check.expr_adjustments(tail).is_empty()
        {
            return None;
        }
        let E::MethodCall(_, place, inputs, _) = source.kind else {
            return None;
        };
        // Keep control flow inside its original closure. Only direct
        // operands with built-in reborrows can move to the caller's tail.
        if !inputs.iter().all(|arg| {
            self.expr_local(arg).is_some()
                && crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
        }) {
            return None;
        }
        let E::Field(base, _) = place.kind else {
            return None;
        };
        let root = self.expr_local(base)?;
        let owner = self.check.expr_ty(base);
        let ty::Adt(record, _) = *owner.kind() else {
            return None;
        };
        let index = self.parameter_index(base)?;
        // A single-field wrapper has no other partially moved state. Check
        // all uses, including nested captures, before deferring the move.
        if !record.is_struct()
            || !record.did().is_local()
            || record.has_dtor(tcx)
            || record.repr().packed()
            || record.all_fields().count() != 1
            || self.program.types.is_partial_view(owner)
            || !self.program.functions[&self.key].owned.contains(&index)
            || !self.check.expr_adjustments(base).is_empty()
            || !self.check.expr_adjustments(place).is_empty()
            || ceded::sites(tcx, outer, root).len() != 1
        {
            return None;
        }
        let mut moved = false;
        for cap in tcx.closure_captures(closure.def_id) {
            let item = cap.get_root_variable();
            if item == root {
                if moved || !matches!(cap.info.capture_kind, ty::UpvarCapture::ByValue) {
                    return None;
                }
                moved = true;
            } else if !matches!(
                cap.info.capture_kind,
                ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
            ) || self.has_interior_borrow(cap.place.base_ty)
                || !match cap.place.projections.as_slice() {
                    [] => true,
                    [step] => {
                        matches!(
                            cap.place.base_ty.kind(),
                            ty::Ref(_, _, hir::Mutability::Not)
                        ) && step.kind == rustc_middle::hir::place::ProjectionKind::Deref
                    }
                    _ => false,
                }
            {
                return None;
            }
        }
        let uses = ceded::sites(tcx, outer, key);
        if !moved || uses.is_empty() {
            return None;
        }
        for site in uses {
            let hir::Node::Expr(call) = tcx.parent_hir_node(site.hir_id) else {
                return None;
            };
            if !matches!(call.kind, E::Call(fun, [arg])
                if fun.hir_id == site.hir_id && loan_path_local(self.check.raw, arg).is_some()
                  && self.check.expr_ty(arg) == ty && self.check.expr_adjustments(arg).is_empty())
                || !self.result_exits.contains(&call.hir_id)
                || self.check.expr_ty(call) != self.check.expr_ty(tail)
                || !self.check.expr_adjustments(call).is_empty()
                || ceded::captured(tcx, site.hir_id, key)
            {
                return None;
            }
        }
        Some((key, init))
    }

    pub(super) fn call_once_tail(&mut self, init: &'tcx Expr<'tcx>, arg: &'tcx Expr<'tcx>) -> Code {
        let E::Closure(c) = init.kind else {
            return Err("consuming closure".into());
        };
        let body = self.tcx.hir_body(c.body);
        let E::Block(block, None) = body.value.kind else {
            return Err("consuming closure body".into());
        };
        let tail = block.expr.ok_or("consuming closure tail")?;
        let E::MethodCall(_, source, [conversion], _) = tail.kind else {
            return Err("consuming conversion".into());
        };
        let key = body.params[0].pat.hir_id;
        let value = self.expr(arg)?;
        let saved = self.bindings.clone();
        let name = self.unique_local("baOnceArg".into());
        self.bindings.insert(key, name.clone());
        let mapped = self.map_err_block(tail, source, conversion);
        self.bindings = saved;
        Ok(super::block(&[
            format!(
                "let {name}: {} = {value}",
                self.ty(self.check.expr_ty(arg))?
            ),
            mapped?,
        ]))
    }
}
