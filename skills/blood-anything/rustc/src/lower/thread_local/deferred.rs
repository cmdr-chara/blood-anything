//! A stored FnOnce can outlive this call. The host must take any private
//! copies before accessing the queue, then store the original Rust wrapper
//! on the calling thread. No loan may escape the enqueue operation.
//! The virtual method runs on the object supplied at drain time.
use super::access::{binding, local, tail};
use super::*;
use crate::lower::rc_dispatch::scalar;
use crate::program::builtin_reborrow;

// Only the original parameter view crosses the boundary. The provider
// performs each allocation exactly once, in Rust initializer order.
struct Snapshot<'tcx> {
    binding: hir::HirId,
    source: &'tcx Expr<'tcx>,
    owned: Ty<'tcx>,
}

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
    // Follow only positions evaluated unconditionally before any other
    // code. Seeing a single call somewhere in the wrapper is insufficient
    // (it might be conditional, or the parameter might have been changed).
    let mut first = body.value;
    loop {
        first = match first.kind {
            E::Block(_, None) => tail(check, first)?,
            E::DropTemps(expr) | E::If(expr, _, _) | E::Match(expr, _, _) => expr,
            E::Let(test) => test.init,
            E::MethodCall(_, receiver, _, _) => receiver,
            _ => break,
        };
    }
    let E::Call(fun, [arg]) = first.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(first.hir_id)?;
    (local(fun, callback)
        && tcx.trait_of_assoc(method)? == tcx.lang_items().fn_once_trait()?
        && local(arg, binding(body)?)
        && crate::program::object_reborrow(check.expr_adjustments(arg))
        && tcx.erase_and_anonymize_regions(check.expr_ty(arg))
            == tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg)))
    .then_some(())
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
        // A named generic can observe the concrete closure type even after
        // moving the callback (for example via size_of::<F>()).
        if !seen.insert(id)
            || track_caller(tcx, id)
            || tcx.generics_of(id).count() != 1
            || !matches!(
                tcx.generics_of(id).own_params.first()?.kind,
                ty::GenericParamDefKind::Type {
                    synthetic: true,
                    ..
                }
            )
        {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let callback = binding(body)?;
        let check = tcx.typeck_body(body.id());
        let ty = check.pat_ty(body.params[0].pat);
        // The mandatory FnOnce invocation must consume the binding.
        if !matches!(ty.kind(), ty::Param(_))
            || tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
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

    fn snapshot_inputs(
        &self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        copies: &mut Vec<Snapshot<'tcx>>,
    ) -> Option<()> {
        if !self.check.expr_adjustments(init).is_empty() {
            return None;
        }
        if let PatKind::Tuple(items, rest) = pat.kind
            && let E::Tup(values) = init.kind
            && rest.as_opt_usize().is_none()
            && items.len() == values.len()
        {
            for (item, value) in items.iter().zip(values) {
                self.snapshot_inputs(item, value, copies)?;
            }
            return Some(());
        }
        let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, binding, _, None) =
            pat.kind
        else {
            return None;
        };
        let tcx = self.tcx;
        let owned = self.check.expr_ty(init);
        let source = match init.kind {
            E::Unary(UnOp::Deref, source)
                if matches!(owned.kind(), ty::Array(elem, _) if scalar(*elem))
                    && self.check.type_dependent_def_id(init.hir_id).is_none()
                    && matches!(*self.check.expr_ty(source).kind(), ty::Ref(_, t, _) if t == owned)
                    && self.check.expr_adjustments(source).is_empty() =>
            {
                source
            }
            E::MethodCall(_, source, [], _) => {
                let method = self.check.type_dependent_def_id(init.hir_id)?;
                let ty::Ref(_, view, _) = *self.check.expr_ty(source).kind() else {
                    return None;
                };
                if !builtin_reborrow(self.check.expr_adjustments(source))
                    || self.check.expr_ty_adjusted(source).peel_refs() != view
                {
                    return None;
                }
                match (*view.kind(), *owned.kind()) {
                    (ty::Slice(elem), ty::Adt(def, args))
                        if scalar(elem)
                            && self.inherent_slice_method(method, &["to_vec"])
                            && tcx.is_diagnostic_item(sym::Vec, def.did())
                            && args.type_at(0) == elem
                            && self.program.types.global_allocator(args) =>
                    {
                        ()
                    }
                    (ty::Str, ty::Adt(def, _))
                        if tcx.is_lang_item(def.did(), crate::LangItem::String)
                            && tcx.is_diagnostic_item(
                                rustc_span::Symbol::intern("ToString"),
                                tcx.trait_of_assoc(method)?,
                            )
                            && tcx.item_name(method).as_str() == "to_string" =>
                    {
                        ()
                    }
                    _ => return None,
                }
                source
            }
            _ => return None,
        };
        let body = tcx.hir_body_owned_by(self.id.expect_local());
        crate::lower::rc_dispatch::parameter(body, source)?;
        copies.push(Snapshot {
            binding,
            source,
            owned,
        });
        Some(())
    }

    // A unit-returning method may be lifted into Result by the closure.
    // Require the real Ok constructor with no intervening computation.
    fn deferred_invocation(&self, value: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if let Some(call) = tail(&self.check, value) {
            return Some(call);
        }
        let E::Block(block, None) = value.kind else {
            return None;
        };
        let [stmt] = block.stmts else { return None };
        let StmtKind::Semi(call) = stmt.kind else {
            return None;
        };
        let E::Call(ctor, [unit]) = block.expr?.kind else {
            return None;
        };
        let E::Path(ref path) = ctor.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), id) = self.check.qpath_res(path, ctor.hir_id) else {
            return None;
        };
        (self.check.expr_ty(call).is_unit()
            && matches!(unit.kind, E::Tup([]))
            && self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultOk))
        .then_some(call)
    }

    fn deferred_method(
        &self,
        callback: &'tcx Expr<'tcx>,
        copies: &[Snapshot<'tcx>],
    ) -> Option<(DefId, Vec<&'tcx Expr<'tcx>>)> {
        let tcx = self.tcx;
        let check = &self.check;
        let E::Closure(c) = callback.kind else {
            return None;
        };
        let body = tcx.hir_body(c.body);
        let call = self.deferred_invocation(body.value)?;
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
                    || !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
            })
        {
            return None;
        }
        let mut remaining = copies.iter();
        let mut sources = Vec::new();
        for (arg, &ty) in operands.iter().zip(inputs) {
            let source = if scalar(ty)
                && ty == check.expr_ty(arg)
                && check.expr_adjustments(arg).is_empty()
                && captures
                    .iter()
                    .any(|c| local(arg, c.get_root_variable()) && c.place.base_ty == ty)
            {
                arg
            } else {
                let E::AddrOf(hir::BorrowKind::Ref, mode, place) = arg.kind else {
                    return None;
                };
                let snapshot = remaining.next()?;
                let ty::Ref(_, target, borrow) = *ty.kind() else {
                    return None;
                };
                // Coercion from the checked String/Vec has just the standard
                // deref to str/[T]. Fixed arrays use a plain reborrow.
                if !local(place, snapshot.binding)
                    || !check.expr_adjustments(place).is_empty()
                    || !captures.iter().any(|c| {
                        c.get_root_variable() == snapshot.binding
                            && c.place.base_ty == snapshot.owned
                    })
                    || !check
                        .expr_adjustments(arg)
                        .iter()
                        .all(|adjustment| match adjustment.kind {
                            Adjust::Deref(DerefAdjustKind::Builtin) => {
                                adjustment.target == snapshot.owned
                            }
                            Adjust::Deref(DerefAdjustKind::Overloaded(ref op)) => {
                                op.mutbl == mode && adjustment.target == target
                            }
                            Adjust::Borrow(_) => adjustment.target.peel_refs() == target,
                            _ => false,
                        })
                    || mode != borrow
                    || check.expr_ty(snapshot.source).peel_refs() != target
                    || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg)) != ty
                {
                    return None;
                }
                snapshot.source
            };
            sources.push(source);
        }
        remaining.next().is_none().then_some((method, sources))
    }

    // Fuse only a complete sequence of inert copies followed by a single
    // enqueue. Other blocks must retain ordinary statement and drop lowering.
    pub(in crate::lower) fn deferred_block(
        &mut self,
        body: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let (prefix, call, discard) = match (body.stmts, body.expr) {
            ([], _) => return Ok(None),
            (items, Some(expr)) => (items, expr, false),
            ([items @ .., last], None)
                if let StmtKind::Let(stmt) = last.kind
                    && matches!(stmt.pat.kind, PatKind::Wild)
                    && let Some(expr) = stmt.init
                    && stmt.els.is_none() =>
            {
                (items, expr, true)
            }
            _ => return Ok(None),
        };
        let E::Call(fun, [callback]) = call.kind else {
            return Ok(None);
        };
        if !matches!(callback.kind, E::Closure(_))
            || !self.check.expr_adjustments(call).is_empty()
            || !matches!(self.tcx.hir_body_owned_by(self.id.expect_local()).value.kind,
                E::Block(root, None) if root.hir_id == body.hir_id)
        {
            return Ok(None);
        }
        let mut copies = Vec::new();
        for stmt in prefix {
            let StmtKind::Let(binding) = stmt.kind else {
                return Ok(None);
            };
            if binding.els.is_some()
                || binding
                    .init
                    .and_then(|init| self.snapshot_inputs(binding.pat, init, &mut copies))
                    .is_none()
            {
                return Ok(None);
            }
        }
        let Some(code) = self.enqueue(call, fun, callback, &copies)? else {
            return Ok(None);
        };
        let function = &self.program.functions[&self.key];
        Ok(Some(if discard {
            block(&[code, "()".into()])
        } else if let Some(error) = &function.error
            && !function.error_value
        {
            self.raise_stored(code, error)
        } else {
            code
        }))
    }

    pub(in crate::lower) fn deferred_call(
        &mut self,
        call: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        self.enqueue(call, fun, callback, &[])
    }

    fn enqueue(
        &mut self,
        call: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        copies: &[Snapshot<'tcx>],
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
        let Some((method, operands)) = self.deferred_method(callback, copies) else {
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
        let contract = if copies.is_empty() {
            ""
        } else {
            "    // Copy each view in argument order before TLS access. Only the owned copies enter the closure.\n"
        };
        let decl = format!(
            "pub service {service} {{\n    // {} via {} on {}. Retain the original Rust wrappers. False means unwind.\n{contract}    fn enqueue({}) -> bool;\n}}",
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
