//! A stored FnOnce can outlive this call. Only pass scalar copies to the
//! host, which must queue the original Rust wrapper on the calling thread.
//! The virtual method runs on the object supplied at drain time.
use super::access::{binding, local, tail};
use super::*;
use crate::lower::rc_dispatch::scalar;
use crate::program::builtin_reborrow;
use hir::intravisit::Visitor;

struct Queue {
    key: DefId,
    success: String,
}

// The wrapper is retained verbatim by the provider, including any error
// handling or conversion it performs after invoking the callback.
fn wrapper<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    callback: hir::HirId,
) -> Option<()> {
    let E::Closure(c) = expr.kind else {
        return None;
    };
    let [capture] = tcx.closure_captures(c.def_id) else {
        return None;
    };
    if capture.get_root_variable() != callback
        || !capture.place.projections.is_empty()
        || !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
    {
        return None;
    }
    let body = tcx.hir_body(c.body);
    let mut usage = Invocation {
        tcx,
        check,
        callback,
        parameter: binding(body)?,
        found: false,
        invalid: false,
    };
    usage.visit_expr(body.value);
    (usage.found && !usage.invalid).then_some(())
}

// The concrete closure type must be unobservable. Reject inspection,
// replacement, indirect calls and forwarding to another object.
struct Invocation<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    callback: hir::HirId,
    parameter: hir::HirId,
    found: bool,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for Invocation<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let E::Call(fun, [arg]) = expr.kind
            && local(fun, self.callback)
        {
            let tr = self
                .check
                .type_dependent_def_id(expr.hir_id)
                .and_then(|id| self.tcx.trait_of_assoc(id));
            self.invalid |= self.found
                || tr != self.tcx.lang_items().fn_once_trait()
                || !local(arg, self.parameter)
                || !crate::program::object_reborrow(self.check.expr_adjustments(arg))
                || self
                    .tcx
                    .erase_and_anonymize_regions(self.check.expr_ty(arg))
                    != self
                        .tcx
                        .erase_and_anonymize_regions(self.check.expr_ty_adjusted(arg));
            self.found = true;
            return;
        }
        if local(expr, self.callback)
            || matches!(expr.kind, E::Closure(c)
            if self.tcx.closure_captures(c.def_id).iter().any(|capture| capture.get_root_variable() == self.callback))
        {
            self.invalid = true;
            return;
        }
        intravisit::walk_expr(self, expr);
    }
}

fn function<'tcx>(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>) -> Option<DefId> {
    let E::Path(ref path) = expr.kind else {
        return None;
    };
    let Res::Def(DefKind::Fn, id) = check.qpath_res(path, expr.hir_id) else {
        return None;
    };
    check.expr_adjustments(expr).is_empty().then_some(id)
}

impl<'tcx> Lower<'_, 'tcx> {
    fn queue_push(
        &self,
        check: &'tcx TypeckResults<'tcx>,
        call: &'tcx Expr<'tcx>,
        callback: hir::HirId,
    ) -> Option<DefId> {
        let tcx = self.tcx;
        let E::MethodCall(_, key, [access], _) = call.kind else {
            return None;
        };
        let with = check.type_dependent_def_id(call.hir_id)?;
        let (id, args, _) = thread_key(tcx, check, with, key, check.expr_ty(key)).ok()??;
        let ty::Adt(cell, contents) = *args.type_at(0).kind() else {
            return None;
        };
        if tcx.item_name(with).as_str() != "with"
            || !tcx.is_diagnostic_item(sym::RefCell, cell.did())
        {
            return None;
        }
        let ty::Adt(vector, items) = *contents.type_at(0).kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Vec, vector.did())
            || !self.program.types.global_allocator(items)
            || dynamic(items.type_at(0).boxed_ty()?)? != tcx.lang_items().fn_once_trait()?
        {
            return None;
        }
        let E::Closure(c) = access.kind else {
            return None;
        };
        let body = tcx.hir_body(c.body);
        let push = tail(check, body.value)?;
        let E::MethodCall(_, guard, [argument], _) = push.kind else {
            return None;
        };
        let E::MethodCall(_, receiver, [], _) = guard.kind else {
            return None;
        };
        let borrow = check.type_dependent_def_id(guard.hir_id)?;
        let E::Call(ctor, [stored]) = argument.kind else {
            return None;
        };
        let E::Path(ref path) = ctor.kind else {
            return None;
        };
        let Res::Def(DefKind::AssocFn, new) = check.qpath_res(path, ctor.hir_id) else {
            return None;
        };
        if !local(receiver, binding(body)?)
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || tcx.trait_of_assoc(borrow).is_some()
            || tcx
                .type_of(tcx.impl_of_assoc(borrow)?)
                .skip_binder()
                .ty_adt_def()?
                != cell
            || tcx.item_name(borrow).as_str() != "borrow_mut"
            || !self.inherent_vec_method(check.type_dependent_def_id(push.hir_id)?, &["push"])
            || tcx.trait_of_assoc(new).is_some()
            || !tcx.type_of(tcx.impl_of_assoc(new)?).skip_binder().is_box()
            || tcx.item_name(new).as_str() != "new"
            || check.expr_ty_adjusted(argument) != items.type_at(0)
            || check.expr_ty(argument).boxed_ty()? != check.expr_ty(stored)
        {
            return None;
        }
        wrapper(tcx, check, stored, callback)?;
        Some(id)
    }

    fn queue(&self, id: DefId, seen: &mut HashSet<DefId>) -> Option<Queue> {
        let tcx = self.tcx;
        if !seen.insert(id) || track_caller(tcx, id) || tcx.generics_of(id).count() != 1 {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let callback = binding(body)?;
        let check = tcx.typeck_body(body.id());
        let ty = check.pat_ty(body.params[0].pat);
        if !matches!(ty.kind(), ty::Param(_))
            || !tcx.param_env(id).caller_bounds().any(|bound| {
                bound.as_trait_clause().is_some_and(|bound| {
                    let bound = bound.skip_binder();
                    bound.self_ty() == ty
                        && tcx.is_lang_item(bound.def_id(), crate::LangItem::FnOnce)
                })
            })
        {
            return None;
        }
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [stmt] = block.stmts else { return None };
        let StmtKind::Semi(action) = stmt.kind else {
            return None;
        };
        let E::Call(ctor, [value]) = block.expr?.kind else {
            return None;
        };
        let E::Path(ref path) = ctor.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ok) = check.qpath_res(path, ctor.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ok), crate::LangItem::ResultOk)
            || !check.expr_adjustments(value).is_empty()
        {
            return None;
        }
        let success = match value.kind {
            E::Tup([]) => "()".into(),
            E::Lit(lit)
                if let LitKind::Int(n, _) = lit.node
                    && scalar(check.expr_ty(value))
                    && check.expr_ty(value).is_integral()
                    && crate::types::views::snapshot_literal(
                        tcx,
                        check.expr_ty(value),
                        lit.node,
                    ) =>
            {
                n.get().to_string()
            }
            _ => return None,
        };
        let key = if let E::Match(head, _, MatchSource::TryDesugar(_)) = action.kind {
            let E::Call(branch, [operand]) = head.kind else {
                return None;
            };
            let ty::FnDef(method, _) = *check.expr_ty(branch).kind() else {
                return None;
            };
            if !tcx.is_lang_item(method, crate::LangItem::TryTraitBranch) {
                return None;
            }
            result_parts(tcx, check.expr_ty(operand))?;
            let E::Call(fun, [delegate]) = operand.kind else {
                return None;
            };
            wrapper(tcx, check, delegate, callback)?;
            self.queue(function(check, fun)?, seen)?.key
        } else {
            self.queue_push(check, action, callback)?
        };
        Some(Queue { key, success })
    }

    fn deferred_method(&self, callback: &'tcx Expr<'tcx>) -> Option<(DefId, &'tcx [Expr<'tcx>])> {
        let tcx = self.tcx;
        let check = &self.check;
        let E::Closure(c) = callback.kind else {
            return None;
        };
        let body = tcx.hir_body(c.body);
        let call = tail(check, body.value)?;
        let E::MethodCall(_, receiver, operands, _) = call.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(call.hir_id)?;
        let ty::Ref(_, object, hir::Mutability::Mut) = *check.expr_ty(receiver).kind() else {
            return None;
        };
        if !local(receiver, binding(body)?)
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || !check.expr_adjustments(call).is_empty()
            || tcx.trait_of_assoc(method)? != dynamic(object)?
            || track_caller(tcx, method)
            || !tcx.generics_of(method).own_params.is_empty()
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let args = check.node_args(call.hir_id);
        let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method)
                .instantiate(tcx, args)
                .skip_normalization(),
        );
        let (target, inputs) = sig.inputs().split_first()?;
        let captures = tcx.closure_captures(c.def_id);
        if !matches!(instance.def, ty::InstanceKind::Virtual(..))
            || sig.safety().is_unsafe()
            || sig.c_variadic()
            || !matches!(*target.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == object)
            || inputs.len() != operands.len()
            || captures.iter().any(|capture| {
                !capture.place.projections.is_empty()
                    || !scalar(capture.place.base_ty)
                    || !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
            })
            || operands.iter().zip(inputs).any(|(arg, &ty)| {
                !scalar(ty)
                    || ty != check.expr_ty(arg)
                    || !check.expr_adjustments(arg).is_empty()
                    || !captures
                        .iter()
                        .any(|capture| local(arg, capture.get_root_variable()))
            })
        {
            return None;
        }
        Some((method, operands))
    }

    pub(in crate::lower) fn deferred_call(
        &mut self,
        call: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some((ok, error)) = result_parts(tcx, self.check.expr_ty(call)) else {
            return Ok(None);
        };
        let Some(adapter) = function(&self.check, fun) else {
            return Ok(None);
        };
        if !adapter.is_local() || !self.check.expr_adjustments(callback).is_empty() {
            return Ok(None);
        }
        let Some((method, operands)) = self.deferred_method(callback) else {
            return Ok(None);
        };
        let Some(queue) = self.queue(adapter, &mut HashSet::new()) else {
            return Ok(None);
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance =
            ty::Instance::try_resolve(tcx, env, adapter, self.check.node_args(fun.hir_id));
        if !matches!(instance, Ok(Some(i)) if matches!(i.def, ty::InstanceKind::Item(id) if id == adapter))
        {
            return Ok(None);
        }
        let service = format!(
            "BaQueue{}Via{}Method{}_{}",
            queue.key.index.as_u32(),
            adapter.index.as_u32(),
            method.krate.as_u32(),
            method.index.as_u32()
        );
        if self.unique_local(service.clone()) != service {
            return Err("shadowed deferred operation provider".into());
        }
        let mut params = Vec::new();
        let mut values = Vec::new();
        for (i, operand) in operands.iter().enumerate() {
            params.push(format!("arg{i}: {}", self.ty(self.check.expr_ty(operand))?));
            values.push(self.expr(operand)?);
        }
        let decl = format!(
            "pub service {service} {{\n    // {} via {} on {}. Retain the original Rust wrappers. False means unwind.\n    fn enqueue({}) -> bool;\n}}",
            tcx.def_path_str(method),
            tcx.def_path_str(adapter),
            tcx.def_path_str(queue.key),
            params.join(", ")
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("incompatible deferred operation provider".into());
        }
        self.effects.needs.insert(service.clone());
        self.std_results.insert(call.hir_id);
        let value = self.unique_local("baQueued".into());
        Ok(Some(block(&[
            format!("assert {service}.enqueue({})", values.join(", ")),
            format!(
                "let {value}: std.Result<{}, {}> = .Ok({})",
                self.ty(ok)?,
                self.ty(error)?,
                queue.success
            ),
            value,
        ])))
    }
}
