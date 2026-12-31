//! Fuse a lazy Cow selector with a single fallible operation on an enum
//! payload. A shared variant is borrowed directly. Only the missing case
//! invokes the owned conversion, and the Cow never escapes the arm.
use super::*;
use crate::program::{direct_tail, loan_option_none, loan_path_local};
use hir::Mutability::{Mut, Not};

type Node<'tcx> = &'tcx Expr<'tcx>;

struct Arm<'tcx> {
    variant: String,
    replace: Option<String>,
    source: Node<'tcx>,
    borrowed: String,
    convert: DefId,
    method: Node<'tcx>,
}

fn binding(pat: &Pat<'_>) -> Option<hir::HirId> {
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind else {
        return None;
    };
    Some(key)
}

fn constructor(check: &TypeckResults<'_>, fun: &Expr<'_>) -> Option<DefId> {
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    Some(id)
}

// Prove both calls use the same source, and the owned callback is executed
// precisely by Option::unwrap_or_else on the missing projection.
fn selector(tcx: TyCtxt<'_>, id: DefId) -> Option<()> {
    let local = id.as_local()?;
    let body = tcx.hir_maybe_body_owned_by(local)?;
    let check = tcx.typeck(local);
    let [input, borrow, owned] = body.params else {
        return None;
    };
    let tail = direct_tail(body.value)?;
    let E::MethodCall(_, map, [fallback], _) = tail.kind else {
        return None;
    };
    let E::MethodCall(_, query, [borrowed], _) = map.kind else {
        return None;
    };
    let E::Call(get, [first]) = query.kind else {
        return None;
    };
    let E::Closure(closure) = fallback.kind else {
        return None;
    };
    let fallback = tcx.hir_body(closure.body);
    let E::Call(wrap, [make]) = fallback.value.kind else {
        return None;
    };
    let E::Call(convert, [second]) = make.kind else {
        return None;
    };
    for (expr, name) in [(map, "map"), (tail, "unwrap_or_else")] {
        let method = check.type_dependent_def_id(expr.hir_id)?;
        let owner = tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .skip_binder()
            .ty_adt_def()?;
        if !tcx.is_lang_item(owner.did(), crate::LangItem::Option)
            || tcx.trait_of_assoc(method).is_some()
            || tcx.item_name(method).as_str() != name
        {
            return None;
        }
    }
    for (expr, name) in [(borrowed, "Borrowed"), (wrap, "Owned")] {
        let variant = tcx.parent(constructor(check, expr)?);
        if !tcx.is_diagnostic_item(sym::Cow, tcx.parent(variant))
            || tcx.item_name(variant).as_str() != name
        {
            return None;
        }
    }
    (loan_path_local(check, get)? == binding(borrow.pat)?
        && loan_path_local(check, convert)? == binding(owned.pat)?
        && loan_path_local(check, first)? == binding(input.pat)?
        && loan_path_local(check, second)? == binding(input.pat)?
        && crate::program::builtin_reborrow(check.expr_adjustments(first))
        && crate::program::builtin_reborrow(check.expr_adjustments(second)))
    .then_some(())
}

// Inline only a plain projection. A translated Option<&T> can otherwise
// contain an owned snapshot, losing allocation identity on the fast path.
fn projection(tcx: TyCtxt<'_>, id: DefId, source: DefId) -> Option<String> {
    let local = id.as_local()?;
    let body = tcx.hir_maybe_body_owned_by(local)?;
    let check = tcx.typeck(local);
    let [input] = body.params else { return None };
    let E::Match(head, [hit, miss], MatchSource::Normal) = direct_tail(body.value)?.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, owner) = head.kind else {
        return None;
    };
    let PatKind::TupleStruct(ref path, [item], dots) = hit.pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::REF, key, _, None) = item.kind else {
        return None;
    };
    let E::Call(some, [payload]) = hit.body.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, hit.pat.hir_id) else {
        return None;
    };
    let variant = tcx.parent(ctor);
    (loan_path_local(check, owner)? == binding(input.pat)?
        && crate::program::builtin_reborrow(check.expr_adjustments(owner))
        && crate::program::builtin_reborrow(check.expr_adjustments(payload))
        && hit.guard.is_none()
        && miss.guard.is_none()
        && dots.as_opt_usize().is_none()
        && tcx.parent(variant) == source
        && tcx.is_lang_item(
            tcx.parent(constructor(check, some)?),
            crate::LangItem::OptionSome,
        )
        && loan_path_local(check, payload)? == key
        && matches!(miss.pat.kind, PatKind::Wild)
        && loan_option_none(tcx, check, miss.body))
    .then(|| ident(tcx.item_name(variant)))
}

impl<'tcx> Lower<'_, 'tcx> {
    fn cow_payload_arm(
        &self,
        head: Node<'tcx>,
        arm: &'tcx hir::Arm<'tcx>,
        err: Ty<'tcx>,
    ) -> Option<Arm<'tcx>> {
        let tcx = self.tcx;
        let check = &self.check;
        let payload = self.enum_payload(head, arm.pat)?;
        let E::Block(block, None) = arm.body.kind else {
            return None;
        };
        let (first, rest) = block.stmts.split_first()?;
        let StmtKind::Let(local) = first.kind else {
            return None;
        };
        let init = local.init?;
        let E::Call(helper, [source, get, make]) = init.kind else {
            return None;
        };
        let ty::Adt(cow, args) = *check.expr_ty(init).kind() else {
            return None;
        };
        let item = args.types().next()?;
        let ty::Ref(_, input, Not) = *check.expr_ty(source).kind() else {
            return None;
        };
        let input_id = input.ty_adt_def()?.did();
        if arm.guard.is_some()
            || local.els.is_some()
            || !self.direct_payload(head, payload.key)
            || !tcx.is_diagnostic_item(sym::Cow, cow.did())
            || !matches!(
                tcx.parent_hir_node(self.expr_local(source)?),
                hir::Node::Param(_)
            )
            || !crate::program::builtin_reborrow(check.expr_adjustments(source))
            || !input_id.is_local()
            || !input.is_freeze(tcx, ty::TypingEnv::post_analysis(tcx, self.id))
        {
            return None;
        }
        let function = |expr: Node<'tcx>| {
            let ty::FnDef(id, _) = *check.expr_ty(expr).kind() else {
                return None;
            };
            (id.is_local()
                && matches!(expr.kind, E::Path(_))
                && check.expr_adjustments(expr).is_empty()
                && matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn))
            .then_some(id)
        };
        selector(tcx, function(helper)?)?;
        let borrowed = projection(tcx, function(get)?, input_id)?;
        let convert = function(make)?;
        let sig = normalized_signature(tcx, Key::original(convert)).ok()?;
        if sig.output() != item
            || !matches!(sig.inputs(), [ty] if matches!(ty.kind(), ty::Ref(_, src, Not) if *src == input))
        {
            return None;
        }
        let tail = block.expr?;
        let (method, replace) = match rest {
            [] => (tail, None),
            [stmt] => {
                let StmtKind::Semi(assign) = stmt.kind else {
                    return None;
                };
                let E::Assign(place, value, _) = assign.kind else {
                    return None;
                };
                let E::Unary(UnOp::Deref, owner) = place.kind else {
                    return None;
                };
                let E::Call(ctor, [question]) = value.kind else {
                    return None;
                };
                let E::Match(branch, _, MatchSource::TryDesugar(_)) = question.kind else {
                    return None;
                };
                let E::Call(_, [call]) = branch.kind else {
                    return None;
                };
                let E::Call(ok, [unit]) = tail.kind else {
                    return None;
                };
                let variant = tcx.parent(constructor(check.raw, ctor)?);
                if self.expr_local(owner)? != payload.scrut
                    || !matches!(unit.kind, E::Tup([]))
                    || tcx.parent(variant) != check.expr_ty(head).peel_refs().ty_adt_def()?.did()
                    || !tcx.is_lang_item(
                        tcx.parent(constructor(check.raw, ok)?),
                        crate::LangItem::ResultOk,
                    )
                    || !check.expr_adjustments(question).is_empty()
                {
                    return None;
                }
                (call, Some(ident(tcx.item_name(variant))))
            }
            _ => return None,
        };
        let E::MethodCall(_, receiver, [arg], _) = method.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, Not, val) = arg.kind else {
            return None;
        };
        let id = check.type_dependent_def_id(method.hir_id)?;
        let (out, error) = result_parts(tcx, check.expr_ty(method))?;
        let ty::Ref(_, target, mode) = *check.expr_ty_adjusted(receiver).kind() else {
            return None;
        };
        (id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && error == err
            && self.expr_local(receiver)? == payload.key
            && self.expr_local(val)? == binding(local.pat)?
            && target == check.expr_ty(receiver).peel_refs()
            && crate::program::builtin_reborrow(check.expr_adjustments(receiver))
            && (replace.is_some() && mode == Not
                || replace.is_none() && mode == Mut && out.is_unit())
            && matches!(check.expr_ty_adjusted(arg).kind(), ty::Ref(_, t, Not) if *t == item))
        .then_some(Arm {
            variant: payload.variant,
            replace,
            source,
            borrowed,
            convert,
            method,
        })
    }

    pub(super) fn cow_payload_match(
        &mut self,
        expr: Node<'tcx>,
        head: Node<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some((ok, err)) = result_parts(self.tcx, self.check.expr_ty(expr)) else {
            return Ok(None);
        };
        let ty::Ref(_, owner, Mut) = *self.check.expr_ty(head).kind() else {
            return Ok(None);
        };
        let Some(key) = self.expr_local(head) else {
            return Ok(None);
        };
        if !ok.is_unit()
            || !self.result_exits.contains(&expr.hir_id)
            || self.program.functions[&self.key].error_value
            || arms.is_empty()
            || !matches!(self.tcx.parent_hir_node(key), hir::Node::Param(_))
            || !owner
                .ty_adt_def()
                .is_some_and(|def| def.is_enum() && !def.has_dtor(self.tcx))
        {
            return Ok(None);
        }
        let Some(plans) = arms
            .iter()
            .map(|arm| self.cow_payload_arm(head, arm, err))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let dst = self.expr(head)?;
        let ty = self.ty(owner)?;
        let mut cases = vec![];
        for Arm {
            variant,
            replace,
            source,
            borrowed,
            convert,
            method,
        } in plans
        {
            let E::MethodCall(_, recv, [arg], _) = method.kind else {
                unreachable!()
            };
            let params = self.check.node_args(method.hir_id);
            let id = self.check.type_dependent_def_id(method.hir_id).unwrap();
            let key = self.call_key(id, params)?;
            let source_name = self.expr(source)?;
            let converted = self.invoke(Key::original(convert), &[source], None)?;
            let original = self.unique_local("baOriginal".into());
            let value = self.unique_local("baPayload".into());
            let view = self.unique_local("baBorrowed".into());
            let owned = self.unique_local("baConverted".into());
            let mut call = |arg_name: &str| {
                let start = self.calls.len();
                let code = self.invoke_instantiated(
                    key,
                    &[recv, arg],
                    None,
                    Some(params),
                    Some(&[&value, arg_name]),
                    Some((method.hir_id, method.span)),
                )?;
                let function = &self.program.functions[&key];
                if function.error_value || function.error != self.program.functions[&self.key].error
                {
                    return Err("incompatible payload error".into());
                }
                self.capture_invocation(start, code)
            };
            let fast = call(&view)?;
            let slow = block(&[format!("let {owned} = {converted}"), call(&owned)?]);
            let result = self.unique_local("baUpdate".into());
            let error = self.unique_local("baFailure".into());
            let restore = format!("{dst} = {ty}.{variant} {{ field0: move {value} }}");
            let success = if let Some(next) = replace {
                let new = self.unique_local("baReplacement".into());
                format!(".Ok({new}) => {{ {dst} = {ty}.{next} {{ field0: move {new} }} }}")
            } else {
                format!(".Ok(_) => {{ {restore} }}")
            };
            let body = block(&[
                format!("let {value} = move {original}"),
                format!(
                    "let {result} = match {source_name} {{ .{borrowed} {{ field0: {view} }} => {fast}, _ => {slow} }}"
                ),
                format!(
                    "match move {result} {{ {success}, .Err({error}) => {{ {restore}\nfail {error} }} }}"
                ),
            ]);
            cases.push(format!(".{variant} {{ field0: {original} }} => {body}"));
        }
        Ok(Some(format!("match move {dst} {{ {} }}", cases.join(", "))))
    }
}
