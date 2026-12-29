//! A helper which only queries a shared generic argument through one
//! side-effect-free reader can instead receive that reader's scalar tuple.
use super::*;
use crate::program::{Function, builtin_reborrow, direct_tail};

struct Read<'tcx> {
    check: &'tcx ty::TypeckResults<'tcx>,
    parameter: hir::HirId,
    call: Option<&'tcx Expr<'tcx>>,
    invalid: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for Read<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let parameter = |x: &Expr<'tcx>| {
            matches!(x.kind, E::Path(ref path)
            if self.check.qpath_res(path, x.hir_id) == Res::Local(self.parameter))
        };
        if let E::MethodCall(_, receiver, [], _) = e.kind
            && parameter(receiver)
            && builtin_reborrow(self.check.expr_adjustments(receiver))
            && self.check.expr_adjustments(e).is_empty()
        {
            self.invalid |= self.call.replace(e).is_some();
        } else if parameter(e) || matches!(e.kind, E::Closure(..)) {
            self.invalid = true;
        } else {
            intravisit::walk_expr(self, e);
        }
    }
}

// Resolve a single forwarding method, then require an infallible field read.
fn projection(tcx: TyCtxt<'_>, id: DefId, forward: bool) -> Option<Vec<String>> {
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    if !check.expr_adjustments(tail).is_empty() {
        return None;
    }
    let direct = |expr: &Expr<'_>| {
        matches!(expr.kind, E::Path(ref path)
        if check.qpath_res(path, expr.hir_id) == Res::Local(root))
            && builtin_reborrow(check.expr_adjustments(expr))
    };
    if forward
        && let E::MethodCall(_, receiver, [], _) = tail.kind
        && direct(receiver)
    {
        let target = check.type_dependent_def_id(tail.hir_id)?;
        if tcx.trait_of_assoc(target).is_none() {
            return projection(tcx, target, false);
        }
    }
    let E::Tup(items) = tail.kind else {
        return None;
    };
    items
        .iter()
        .map(|field| {
            let E::Field(receiver, name) = field.kind else {
                return None;
            };
            (direct(receiver)
                && check.expr_adjustments(field).is_empty()
                && check.expr_ty(field).is_integral())
            .then(|| ident(name))
        })
        .collect()
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn field_reader(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        owner: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        let key = Key::original(id);
        let f = self.program.functions.get(&key)?;
        let args = self.check.node_args(e.hir_id);
        let [argument] = args.as_slice() else {
            return None;
        };
        let actual = argument.as_type()?;
        let nested = self.program.functions[&self.key]
            .nested_loan
            .as_ref()
            .and_then(|loan| loan.readers.get(&e.hir_id));
        if (nested.is_none()
            && (!actual.has_non_region_param()
                || self.origin(owner) != Some(0)
                || !matches!(owner.kind, E::Path(_))))
            || !matches!(actual.kind(), ty::Adt(..))
            || actual != self.check.expr_ty(owner).peel_refs()
            || !builtin_reborrow(self.check.expr_adjustments(receiver))
            || !builtin_reborrow(self.check.expr_adjustments(owner))
            || f.todo.is_some()
            || f.params.len() != 2
            || f.field_slice.is_some()
            || f.shared_view_input.is_some()
            || !f.effects.needs.is_empty()
            || !f.owned.is_empty()
            || !f.effects.mutable.is_empty()
        {
            return None;
        }
        let sig = normalized_signature(tcx, key).ok()?;
        let [first, second] = sig.inputs() else {
            return None;
        };
        if !matches!(first.kind(), ty::Ref(_, t, hir::Mutability::Not)
            if !t.has_non_region_param() && self.program.types.is_copy(*t))
            || !matches!(second.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(0))
            || sig.output().has_non_region_param()
        {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let PatKind::Binding(hir::BindingMode::NONE, parameter, _, None) = body.params[1].pat.kind
        else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let mut read = Read {
            check,
            parameter,
            call: None,
            invalid: false,
        };
        intravisit::Visitor::visit_expr(&mut read, body.value);
        if read.invalid {
            return None;
        }
        let call = read.call?;
        let method = check.type_dependent_def_id(call.hir_id)?;
        tcx.trait_of_assoc(method)?;
        // Only Self may vary. A generic method or an extra trait argument
        // would require its own substitutions at the original read site.
        let [source] = check.node_args(call.hir_id).as_slice() else {
            return None;
        };
        if !source.as_type()?.is_param(0) || check.expr_ty(call).has_non_region_param() {
            return None;
        }
        let (implementation, site) = self.resolved(method, args);
        let fields = projection(tcx, implementation, true)?;
        // Re-lower the original helper so its control flow, error channel
        // and argument order stay intact. Only the pure query is hoisted.
        let mut params = f.params.clone();
        params[1].1 = self.ty(check.expr_ty(call)).ok()?;
        let mut lower = Lower::new(self.program, key);
        lower
            .expr_substitutions
            .insert(call.hir_id, params[1].0.clone());
        let value = lower.expr(body.value).ok()?;
        if lower.blocked.is_some() || lower.request.is_some() || !lower.operations.is_empty() {
            return None;
        }
        let helper = Function {
            name: format!("baFieldRead_{}", f.name),
            params,
            output: f.output.clone(),
            effects: f.effects.clone(),
            ..Function::default()
        };
        Some((|| {
            let first = self.expr(receiver)?;
            let read = if let Some(path) = nested {
                if fields.len() < 2 {
                    return Err("unsupported nested record tuple".into());
                }
                let values: Vec<_> = fields
                    .iter()
                    .map(|field| format!("{path}.{field}"))
                    .collect();
                format!("({})", values.join(", "))
            } else {
                let target = self.call_key(implementation, site)?;
                self.invoke_instantiated(target, &[owner], None, Some(site), None, None)?
            };
            let code = helper.code(&lower.wrap_prologue(value), false, true, None, false);
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert(helper.name.clone(), code);
            self.calls.push(Call {
                target: key,
                handles_error: false,
                origins: vec![self.origin(receiver), self.origin(owner)],
            });
            let suffix = if f.effects.fails.is_empty() { "" } else { "?" };
            Ok(format!("{}({first}, {read}){suffix}", helper.name))
        })())
    }
}
