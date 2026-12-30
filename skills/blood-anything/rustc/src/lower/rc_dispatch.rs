//! An exclusive RefCell guard must outlive the whole payload operation.
//! The Rust host owns the non-representable receiver. Blood acquires the
//! loan, passes its identity to one resolved inherent method, and releases
//! it before propagating the return value, error or panic.
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;

pub(crate) struct RcDispatch {
    wrapper: DefId,
    method: DefId,
    arguments: Vec<usize>,
    forward: Option<(DefId, hir::HirId)>,
    outcome: Outcome,
}

enum Outcome {
    Return,
    Discard,
    Fallback(hir::HirId),
}

// Discard and unwrap_or can only move the result past the end of the
// guard if destroying it has no effects and it carries no live loan.
fn plain_error<'tcx>(tcx: TyCtxt<'tcx>, error: Ty<'tcx>) -> bool {
    if scalar(error) || error.is_unit() {
        return true;
    }
    let ty::Adt(def, args) = *error.kind() else {
        return false;
    };
    args.is_empty()
        && def.is_enum()
        && !def.has_dtor(tcx)
        && def.all_fields().all(|field| {
            let ty = field.ty(tcx, args).skip_normalization();
            scalar(ty)
                || matches!(*ty.kind(), ty::Ref(region, text, hir::Mutability::Not)
            if region.is_static() && text.is_str())
        })
}

fn operation<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Outcome)> {
    let check = tcx.typeck_body(body.id());
    let mut expr = body.value;
    while let E::Block(block, None) = expr.kind {
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        if let ([stmt], None) = (block.stmts, block.expr) {
            let discarded = match stmt.kind {
                hir::StmtKind::Semi(expr) => expr,
                hir::StmtKind::Let(local)
                    if matches!(local.pat.kind, PatKind::Wild) && local.els.is_none() =>
                {
                    local.init?
                }
                _ => return None,
            };
            return Some((discarded, Outcome::Discard));
        }
        expr = direct_tail(expr)?;
    }
    if let E::MethodCall(_, result, [fallback], _) = expr.kind
        && let Some((ok, _)) = result_parts(tcx, check.expr_ty(result))
    {
        let id = check.type_dependent_def_id(expr.hir_id)?;
        let implementation = tcx.impl_of_assoc(id)?;
        let E::Lit(lit) = fallback.kind else {
            return None;
        };
        if tcx.trait_of_assoc(id).is_some()
            || tcx.item_name(id).as_str() != "unwrap_or"
            || result_parts(tcx, tcx.type_of(implementation).skip_binder()).is_none()
            || !check.expr_adjustments(expr).is_empty()
            || !check.expr_adjustments(fallback).is_empty()
            || !crate::types::views::snapshot_literal(tcx, ok, lit.node)
        {
            return None;
        }
        return Some((result, Outcome::Fallback(fallback.hir_id)));
    }
    Some((expr, Outcome::Return))
}

pub(super) fn scalar(ty: Ty<'_>) -> bool {
    (ty.is_numeric() || ty.is_bool() || ty.is_char()) && !wide_int(ty)
}

pub(super) fn supported_argument(ty: Ty<'_>) -> bool {
    match *ty.kind() {
        ty::Ref(_, inner, mutability) => match *inner.kind() {
            ty::Str => mutability == hir::Mutability::Not,
            ty::Slice(element) | ty::Array(element, _) => scalar(element),
            _ => false,
        },
        _ => scalar(ty),
    }
}

pub(super) fn parameter(body: &hir::Body<'_>, expr: &Expr<'_>) -> Option<usize> {
    let E::Path(hir::QPath::Resolved(_, path)) = expr.kind else {
        return None;
    };
    let Res::Local(binding) = path.res else {
        return None;
    };
    body.params.iter().position(|p| {
        matches!(p.pat.kind,
        PatKind::Binding(hir::BindingMode::NONE, id, _, None) if id == binding)
    })
}

impl RcDispatch {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, wrapper, hir::Mutability::Mut) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *wrapper.kind() else {
            return None;
        };
        let tcx = types.tcx;
        if !def.is_struct()
            || !def.did().is_local()
            || !args.is_empty()
            || def.has_dtor(tcx)
            || types.names.contains_key(&def.did())
            || types.is_partial_view(wrapper)
        {
            return None;
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let rc = field.ty(tcx, args).skip_normalization();
        let cell = types.rc_target(rc)?;
        if !tcx.is_diagnostic_item(sym::RefCell, cell.ty_adt_def()?.did()) {
            return None;
        }
        let mut forward = None;
        let mut seen = HashSet::new();
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            let (first, rest) = body.params.split_first()?;
            if tcx.erase_and_anonymize_regions(check.pat_ty(first.pat))
                != tcx.erase_and_anonymize_regions(receiver)
                || rest.iter().any(|p| {
                    let ty = check.pat_ty(p.pat);
                    !supported_argument(ty)
                        && !(matches!(ty.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, ty))
                })
            {
                return None;
            }
            let (expr, outcome) = operation(tcx, body)?;
            if !check.expr_adjustments(expr).is_empty() {
                return None;
            }
            if let E::Call(callee, [input, others @ ..]) = expr.kind {
                if !matches!(outcome, Outcome::Return) {
                    return None;
                }
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                if parameter(body, input) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(input))
                    || others.iter().any(|arg| {
                        !builtin_reborrow(check.expr_adjustments(arg))
                            || parameter(body, arg).is_none_or(|i| i == 0)
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, input.hir_id));
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let E::MethodCall(_, guard, operands, _) = expr.kind else {
                return None;
            };
            let E::MethodCall(_, handle, [], _) = guard.kind else {
                return None;
            };
            let E::Field(base, _) = handle.kind else {
                return None;
            };
            if parameter(body, base) != Some(0)
                || check.expr_ty_adjusted(base) != wrapper
                || check.expr_ty(handle) != rc
            {
                return None;
            }
            let payload = types.rc_guard_payload(check, guard, rc, "borrow_mut")?;
            let method = check.type_dependent_def_id(expr.hir_id)?;
            if tcx.trait_of_assoc(method).is_some()
                || tcx.generics_of(method).count() != 0
                || track_caller(tcx, method)
                || tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder() != payload
            {
                return None;
            }
            let sig = normalized_signature(tcx, Key::original(method)).ok()?;
            let (target, inputs) = sig.inputs().split_first()?;
            if !matches!(*target.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner == payload)
                || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(guard)) != *target
                || operands.len() != inputs.len()
                || sig.safety().is_unsafe()
            {
                return None;
            }
            let mut arguments = Vec::new();
            for (arg, &expected) in operands.iter().zip(inputs) {
                let index = parameter(body, arg)?;
                if index == 0
                    || !supported_argument(expected)
                    || matches!(*expected.kind(), ty::Ref(region, ..) if region.is_static())
                    || tcx.erase_and_anonymize_regions(check.expr_ty(arg)) != expected
                    || !builtin_reborrow(check.expr_adjustments(arg))
                {
                    return None;
                }
                arguments.push(index);
            }
            let output = sig.output();
            let value = if let Some((ok, error)) = result_parts(tcx, output) {
                if !plain_error(tcx, error)
                    || error.needs_drop(tcx, env)
                    || types.error_needs_value(error)
                    || types.is_partial_view(error)
                {
                    return None;
                }
                ok
            } else {
                output
            };
            if !(value.is_unit() || scalar(value)) {
                return None;
            }
            return Some(Self {
                wrapper: def.did(),
                method,
                arguments,
                forward,
                outcome,
            });
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        let name = format!("BaOpaqueRcReceiver{}", self.wrapper.index.as_u32());
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(crate) fn direct(&self) -> bool {
        self.forward.is_none()
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.wrapper == next.wrapper
            && self.method == next.method
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn rc_dispatch_body(&mut self, op: &RcDispatch) -> Code {
        let function = &self.program.functions[&self.key];
        let index = op.wrapper.index.as_u32();
        let loan = format!("BaRcLoan{index}");
        let operation = format!(
            "BaRcMethod{index}_{}_{}",
            op.method.krate.as_u32(),
            op.method.index.as_u32()
        );
        let method = format!("call_{}", self.tcx.item_name(op.method));
        let sig = normalized_signature(self.tcx, Key::original(op.method))?;
        let guard = self.unique_local("baGuard".into());
        let outcome = self.unique_local("baOutcome".into());
        let value = self.unique_local("baValue".into());
        let mut params = vec!["guard: u64".to_owned()];
        let mut arguments = vec![guard.clone()];
        for (i, &position) in op.arguments.iter().enumerate() {
            let (name, ty) = &function.params[position];
            let mode = if function.effects.mutable.contains(&position) {
                "mut "
            } else {
                ""
            };
            params.push(format!("{mode}arg{i}: {ty}"));
            arguments.push(format!("{mode}{name}"));
        }
        let result = if let Some((ok, error)) = result_parts(self.tcx, sig.output()) {
            format!("std.Result<{}, {}>", self.ty(ok)?, self.ty(error)?)
        } else {
            self.ty(sig.output())?
        };
        let acquire = format!(
            "pub service {loan} {{\n    fn borrow_mut(token: u64) -> Option<u64>;\n    fn release(guard: u64);\n}}"
        );
        // An inner None represents a caught panic. Mutation of the live
        // pointee and any output slices is already visible on that path.
        let invoke = format!(
            "pub service {operation} {{\n    fn {method}({}) -> Option<{result}>;\n}}",
            params.join(", ")
        );
        for (service, decl) in [(&loan, acquire), (&operation, invoke)] {
            if self.unique_local(service.clone()) != *service {
                return Err("shadowed mutable Rc provider".into());
            }
            let mut decls = self.program.types.witness_declarations.borrow_mut();
            if decls.entry(service.clone()).or_insert_with(|| decl.clone()) != &decl {
                return Err("incompatible mutable Rc provider".into());
            }
            self.effects.needs.insert(service.clone());
        }
        let success = match op.outcome {
            Outcome::Discard => "()".into(),
            Outcome::Fallback(id) => {
                let fallback = self.expr(self.tcx.hir_expect_expr(id))?;
                format!("match {value} {{ .Ok(ok) => ok, .Err(_) => {fallback} }}")
            }
            Outcome::Return if let Some(error) = &function.error => format!(
                "match {value} {{ .Ok(ok) => ok, .Err(err) => {{ fail {error} {{ value: err }} }} }}"
            ),
            Outcome::Return => value.clone(),
        };
        Ok(block(&[
            format!(
                "let {guard} = match {loan}.borrow_mut({}.token) {{ .Some(id) => id, .None => {{ assert false }} }}",
                function.params[0].0
            ),
            format!(
                "let {outcome} = {operation}.{method}({})",
                arguments.join(", ")
            ),
            format!("{loan}.release({guard})"),
            format!(
                "match {outcome} {{ .Some({value}) => {success}, .None => {{ assert false }} }}"
            ),
        ]))
    }
}
