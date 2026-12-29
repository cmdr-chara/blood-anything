//! An opaque optional Box stays in the owner's live Rust field. The host
//! checks presence and reborrows the same box for each operation. Between
//! the check and the call, only inert computations on independent inputs
//! are allowed. No pointer or guard crosses a service return or trap.
use super::rc_dispatch::{parameter, scalar, supported_argument};
use super::*;
use crate::program::{
    builtin_reborrow, direct_tail, inherent_slice_method, only_borrow_uses, some_binding,
};
use crate::types::Types;
use hir::HirId;

#[derive(Clone, PartialEq)]
pub(crate) struct BoxReceiver {
    pub field: DefId,
    pub input: String,
}

pub(crate) struct BoxDispatch<'tcx> {
    pub receiver: BoxReceiver,
    action: Action<'tcx>,
}

#[derive(Clone, Copy)]
enum Action<'tcx> {
    Imported,
    Forward(DefId, HirId),
    Present(bool),
    Clear,
    Invoke {
        missing: Option<&'tcx Expr<'tcx>>,
        method: DefId,
        call: &'tcx Expr<'tcx>,
        statement: bool,
        tail: Option<&'tcx Expr<'tcx>>,
    },
}

fn binding(pat: &Pat<'_>) -> Option<HirId> {
    match pat.kind {
        PatKind::Binding(hir::BindingMode::NONE, id, _, None) => Some(id),
        _ => None,
    }
}

pub(super) fn returned<'tcx>(block: &'tcx hir::Block<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let expr = match (block.stmts, block.expr) {
        ([], Some(expr)) => expr,
        ([stmt], None) if let StmtKind::Semi(expr) = stmt.kind => expr,
        _ => return None,
    };
    matches!(expr.kind, E::Ret(_)).then_some(expr)
}

// Both let-else and a match with a diverging arm can establish the
// same unique loan. The successful arm must forward exactly its binding.
struct Guard<'tcx> {
    source: &'tcx Expr<'tcx>,
    payload: HirId,
    missing: Option<&'tcx Expr<'tcx>>,
    statements: &'tcx [hir::Stmt<'tcx>],
    tail: Option<&'tcx Expr<'tcx>>,
}

fn guard<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<Guard<'tcx>> {
    let E::Block(root, None) = body.value.kind else {
        return None;
    };
    if let Some(expr) = direct_tail(body.value)
        && let E::If(cond, yes, None) = expr.kind
        && let E::Let(local) = cond.kind
        && let E::Block(block, None) = yes.kind
    {
        return Some(Guard {
            source: local.init,
            payload: some_binding(tcx, check, local.pat)?,
            missing: None,
            statements: block.stmts,
            tail: block.expr,
        });
    }
    let (first, statements) = root.stmts.split_first()?;
    let StmtKind::Let(local) = first.kind else {
        return None;
    };
    let init = local.init?;
    let (source, payload, missing) = if let Some(els) = local.els {
        (init, some_binding(tcx, check, local.pat)?, returned(els)?)
    } else {
        let E::Match(source, [a, b], MatchSource::Normal) = init.kind else {
            return None;
        };
        let (some, none) = if matches!(a.body.kind, E::Ret(_)) {
            (b, a)
        } else {
            (a, b)
        };
        let id = some_binding(tcx, check, some.pat)?;
        let PatKind::Expr(pattern) = none.pat.kind else {
            return None;
        };
        let PatExprKind::Path(ref path) = pattern.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, pattern.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone)
            || some.guard.is_some()
            || none.guard.is_some()
            || !matches!(none.body.kind, E::Ret(_))
            || !matches!(some.body.kind, E::Path(ref p) if check.qpath_res(p, some.body.hir_id) == Res::Local(id))
            || !builtin_reborrow(check.expr_adjustments(some.body))
            || !check.expr_adjustments(init).is_empty()
        {
            return None;
        }
        (source, binding(local.pat)?, none.body)
    };
    Some(Guard {
        source,
        payload,
        missing: Some(missing),
        statements,
        tail: root.expr,
    })
}

fn inert<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &hir::Body<'tcx>,
    check: &TypeckResults<'tcx>,
    arg: &Expr<'tcx>,
) -> bool {
    if !builtin_reborrow(check.expr_adjustments(arg)) {
        return false;
    }
    if let Some(index) = parameter(body, arg) {
        return index != 0 && supported_argument(check.expr_ty(arg));
    }
    if !scalar(check.expr_ty(arg)) {
        return false;
    }
    match arg.kind {
        E::Lit(_) => true,
        E::Cast(inner, _) => inert(tcx, body, check, inner),
        E::Binary(op, lhs, rhs)
            if op.node == hir::BinOpKind::Div
                && matches!(check.expr_ty(lhs).kind(), ty::Uint(_))
                && matches!(rhs.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() > 0)) =>
        {
            inert(tcx, body, check, lhs)
        }
        E::MethodCall(_, base, [], _) => {
            parameter(body, base).is_some_and(|i| i != 0)
                && matches!(check.expr_ty(base).peel_refs().kind(), ty::Slice(_))
                && builtin_reborrow(check.expr_adjustments(base))
                && check
                    .type_dependent_def_id(arg.hir_id)
                    .is_some_and(|id| inherent_slice_method(tcx, id, &["len"]))
        }
        _ => false,
    }
}

fn ok_payload<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
    let E::Call(fun, [arg]) = expr.kind else {
        return None;
    };
    let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    (matches!(tcx.def_kind(id), DefKind::Ctor(..))
        && tcx.is_lang_item(tcx.parent(id), crate::LangItem::ResultOk))
    .then_some(arg)
}

impl<'tcx> BoxDispatch<'tcx> {
    pub(crate) fn imported(receiver: BoxReceiver) -> Self {
        Self {
            receiver,
            action: Action::Imported,
        }
    }

    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, mode) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.is_struct() || !args.is_empty() {
            return None;
        }

        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let (first, rest) = body.params.split_first()?;
            let root = binding(first.pat)?;
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            if !matches!(*check.pat_ty(first.pat).kind(), ty::Ref(_, inner, m) if inner == owner && mode == m)
                || rest.iter().any(|p| {
                    let ty = check.pat_ty(p.pat);
                    !supported_argument(ty)
                        && !(matches!(ty.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, ty))
                })
            {
                return None;
            }

            if track_caller(tcx, first.hir_id.owner.def_id.to_def_id()) {
                return None;
            }
            if let Some(tail) = direct_tail(body.value) {
                let call = match tail.kind {
                    E::Call(fun, [input, others @ ..]) => {
                        let E::Path(ref path) = fun.kind else {
                            return None;
                        };
                        let Res::Def(DefKind::Fn | DefKind::AssocFn, id) =
                            check.qpath_res(path, fun.hir_id)
                        else {
                            return None;
                        };
                        Some((id, check.node_args(fun.hir_id), input, others))
                    }
                    E::MethodCall(_, input, others, _) => {
                        let id = check.type_dependent_def_id(tail.hir_id)?;
                        (!types.is_option_method(id))
                            .then(|| (id, check.node_args(tail.hir_id), input, others))
                    }
                    _ => None,
                };
                if let Some((target, args, input, others)) = call {
                    if tcx.trait_of_assoc(target).is_some()
                        || track_caller(tcx, target)
                        || parameter(body, input) != Some(0)
                        || !builtin_reborrow(check.expr_adjustments(input))
                        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(input))
                            != tcx.erase_and_anonymize_regions(receiver)
                        || others.iter().any(|arg| {
                            !builtin_reborrow(check.expr_adjustments(arg))
                                || !(parameter(body, arg).is_some_and(|i| i > 0)
                                    || matches!(arg.kind, E::Lit(_)) && scalar(check.expr_ty(arg)))
                        })
                    {
                        return None;
                    }
                    forward.get_or_insert(Action::Forward(target, input.hir_id));
                    if !target.is_local() {
                        let imported = types.imported_boxes.get(&target)?;
                        if ty::Instance::try_resolve(tcx, env, target, args)
                            .ok()??
                            .def_id()
                            != target
                            || tcx.parent(imported.field) != def.did()
                        {
                            return None;
                        }
                        return Some(Self {
                            receiver: imported.clone(),
                            action: forward?,
                        });
                    }
                    body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                    continue;
                }
            }
            // Only the defining crate can inspect the original live field.
            def.did().as_local()?;
            let view = types.views.get(&def.did())?;
            let field = |expr: &Expr<'tcx>| {
                let E::Field(base, name) = expr.kind else {
                    return None;
                };
                if parameter(body, base) != Some(0)
                    || check.expr_ty_adjusted(base) != owner
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || !builtin_reborrow(check.expr_adjustments(expr))
                    || view.fields.contains_key(&name.name)
                    || !only_borrow_uses(body, root, &HashSet::from([base.hir_id]))
                {
                    return None;
                }
                let field = &def.non_enum_variant().fields[check.field_index(expr.hir_id)];
                let boxed = types.option_payload(check.expr_ty(expr))?;
                let ty::Adt(box_def, args) = *boxed.kind() else {
                    return None;
                };
                (tcx.visibility(field.did).is_public()
                    && box_def.is_box()
                    && types.global_allocator(args))
                .then(|| (field.did, args.type_at(0)))
            };
            let finish = |field: DefId, action| {
                Some(Self {
                    receiver: BoxReceiver {
                        field,
                        input: format!("BaBoxField{}", field.index.as_u32()),
                    },
                    action: forward.unwrap_or(action),
                })
            };
            if let Some(tail) = direct_tail(body.value) {
                if let E::MethodCall(_, place, [], _) = tail.kind {
                    let id = check.type_dependent_def_id(tail.hir_id)?;
                    if !types.is_option_method(id) {
                        return None;
                    }
                    let positive = match tcx.item_name(id).as_str() {
                        "is_some" => true,
                        "is_none" => false,
                        _ => return None,
                    };
                    return finish(field(place)?.0, Action::Present(positive));
                }
            }
            if mode != hir::Mutability::Mut {
                return None;
            }
            if let E::Block(block, None) = body.value.kind
                && let ([stmt], None) = (block.stmts, block.expr)
                && let StmtKind::Semi(assign) = stmt.kind
                && let E::Assign(place, value, _) = assign.kind
                && crate::program::loan_option_none(tcx, check, value)
            {
                return finish(field(place)?.0, Action::Clear);
            }
            let guard = guard(tcx, check, body)?;
            let E::MethodCall(_, place, [], _) = guard.source.kind else {
                return None;
            };
            let (field, inner) = field(place)?;
            let projection = check.type_dependent_def_id(guard.source.hir_id)?;
            if !types.is_option_method(projection)
                || tcx.item_name(projection).as_str() != "as_deref_mut"
                || !check.expr_adjustments(guard.source).is_empty()
                || !matches!(*check.node_type(guard.payload).kind(), ty::Ref(_, ty, hir::Mutability::Mut) if ty == inner)
            {
                return None;
            }
            let call = match (guard.statements, guard.tail) {
                ([], Some(expr)) => ok_payload(tcx, check, expr).unwrap_or(expr),
                ([stmt], tail) if let StmtKind::Semi(expr) = stmt.kind => {
                    if let Some(tail) = tail {
                        let value = ok_payload(tcx, check, tail).unwrap_or(tail);
                        if !matches!(value.kind, E::Tup([])) {
                            return None;
                        }
                    }
                    expr
                }
                _ => return None,
            };
            let E::MethodCall(_, receiver, operands, _) = call.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(call.hir_id)?;
            if !matches!(receiver.kind, E::Path(ref p) if check.qpath_res(p, receiver.hir_id) == Res::Local(guard.payload))
                || !only_borrow_uses(body, guard.payload, &HashSet::from([receiver.hir_id]))
                || !builtin_reborrow(check.expr_adjustments(receiver))
                || !check.expr_adjustments(call).is_empty()
                || tcx.trait_of_assoc(method).is_some()
                || tcx.generics_of(method).count() != 0
                || !tcx.visibility(method).is_public()
                || track_caller(tcx, method)
            {
                return None;
            }
            let sig = normalized_signature(tcx, Key::original(method)).ok()?;
            let (target, inputs) = sig.inputs().split_first()?;
            if sig.safety().is_unsafe()
                || !matches!(*target.kind(), ty::Ref(region, ty, hir::Mutability::Mut) if ty == inner && !region.is_static())
                || !(sig.output().is_unit() || scalar(sig.output()))
                || inputs.len() != operands.len()
                || inputs.iter().zip(operands).any(|(&ty, arg)| {
                    !supported_argument(ty)
                        || matches!(*ty.kind(), ty::Ref(region, ..) if region.is_static())
                        || tcx.erase_and_anonymize_regions(check.expr_ty(arg)) != ty
                        || !inert(tcx, body, check, arg)
                })
            {
                return None;
            }
            return finish(
                field,
                Action::Invoke {
                    missing: guard.missing,
                    method,
                    call,
                    statement: !guard.statements.is_empty(),
                    tail: guard.tail,
                },
            );
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> String {
        let name = self.receiver.input.clone();
        if !self.receiver.field.is_local() {
            return name;
        }
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.receiver == next.receiver
            && matches!(self.action, Action::Forward(target, site)
            if target == id && args.first().is_some_and(|arg| arg.hir_id == site))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn box_service(&mut self, name: String, source: DefId, signature: String) -> Code {
        let decl = format!(
            "pub service {name} {{\n    // {}\n    fn {signature};\n}}",
            self.tcx.def_path_str(source)
        );
        if self.unique_local(name.clone()) != name
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(name.clone())
                .or_insert_with(|| decl.clone())
                != &decl
        {
            return Err("conflicting optional box service".into());
        }
        self.effects.needs.insert(name.clone());
        Ok(name)
    }

    pub(crate) fn box_dispatch_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        dispatch: &BoxDispatch<'tcx>,
    ) -> Code {
        let function = &self.program.functions[&self.key];
        let (owner, input) = &function.params[0];
        if let Action::Imported = dispatch.action {
            return Err("imported box operations require the defining crate".into());
        }
        if let Action::Forward(..) = dispatch.action {
            return self.expr(body.value);
        }
        if let Action::Clear = dispatch.action {
            let service = self.box_service(
                format!("{input}Reset"),
                dispatch.receiver.field,
                "clear(token: u64) -> bool".into(),
            )?;
            return Ok(block(&[format!("assert {service}.clear({owner}.token)")]));
        }
        let state = self.box_service(
            format!("{input}State"),
            dispatch.receiver.field,
            "present(token: u64) -> bool".into(),
        )?;
        let present = format!("{state}.present({owner}.token)");
        let Action::Invoke {
            missing,
            method,
            call,
            statement,
            tail,
        } = dispatch.action
        else {
            let neg = if matches!(dispatch.action, Action::Present(false)) {
                "!"
            } else {
                ""
            };
            return Ok(block(&[format!("{neg}{present}")]));
        };
        let E::MethodCall(_, _, operands, _) = call.kind else {
            unreachable!()
        };
        let mut params = vec!["token: u64".to_owned()];
        let mut args = vec![format!("{owner}.token")];
        for (i, arg) in operands.iter().enumerate() {
            let ty = self.check.expr_ty(arg);
            let mode = if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                "mut "
            } else {
                ""
            };
            let value = self.expr(arg)?;
            let ty = if let Some(index) = parameter(body, arg) {
                function.params[index].1.clone()
            } else {
                self.ty(ty)?
            };
            params.push(format!("{mode}a{i}: {ty}"));
            args.push(format!("{mode}{value}"));
        }
        let output = self.ty(self.check.expr_ty(call))?;
        let service = self.box_service(
            format!(
                "{input}Call{}_{}",
                method.krate.as_u32(),
                method.index.as_u32()
            ),
            method,
            format!("run({}) -> Option<{output}>", params.join(", ")),
        )?;
        let invoke = format!(
            "(match {service}.run({}) {{ .Some(value) => value, .None => {{ assert false }} }})",
            args.join(", ")
        );
        self.expr_substitutions.insert(call.hir_id, invoke);
        let mut success = Vec::new();
        if statement {
            success.push(self.expr(call)?);
        }
        if let Some(tail) = tail {
            success.push(self.return_value(tail)?);
        }
        if let Some(missing) = missing {
            let exit = self.expr(missing)?;
            success.insert(0, format!("if !{present} {{ {exit} }}"));
            Ok(block(&success))
        } else {
            Ok(block(&[format!("if {present} {}", block(&success))]))
        }
    }
}
