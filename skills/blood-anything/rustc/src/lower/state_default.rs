use super::*;
use crate::program::Call;
use rustc_middle::mir;

// Prove a dependency default denotes a sequence of fallible calls on the
// same loan. Symbolically execute both outcomes at each call. A failure
// must reach Return with its original payload and no intervening effects.
// No assumptions about block order, temporary numbers or call names.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    Input(usize),
    Outcome(bool),
    Discriminant(u128),
    Error,
}

type Locals = HashMap<mir::Local, Value>;

fn read(locals: &Locals, operand: &mir::Operand<'_>) -> Option<Value> {
    let place = operand.place()?;
    let value = *locals.get(&place.local)?;
    match place.projection.as_slice() {
        [] => Some(value),
        [
            mir::ProjectionElem::Downcast(..),
            mir::ProjectionElem::Field(field, _),
        ] if field.as_usize() == 0 && value == Value::Outcome(false) => Some(Value::Error),
        _ => None,
    }
}

struct Proof<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    env: ty::TypingEnv<'tcx>,
    body: &'a mir::Body<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
    result: Ty<'tcx>,
}

impl<'tcx> Proof<'_, 'tcx> {
    fn trace(
        &self,
        mut bb: mir::BasicBlock,
        mut locals: Locals,
        success: bool,
        gas: usize,
    ) -> Option<Vec<(ty::Instance<'tcx>, usize)>> {
        let tcx = self.tcx;
        let ty::Adt(result, _) = *self.result.kind() else {
            return None;
        };
        let variant = |ok| {
            let item = if ok {
                crate::LangItem::ResultOk
            } else {
                crate::LangItem::ResultErr
            };
            result
                .variants()
                .iter_enumerated()
                .find(|(_, v)| tcx.is_lang_item(v.def_id, item))
                .map(|(id, _)| id)
        };
        for remaining in (0..gas).rev() {
            let block = &self.body[bb];
            for stmt in &block.statements {
                let assignment = match &stmt.kind {
                    mir::StatementKind::Assign(pair) => pair,
                    mir::StatementKind::StorageDead(local)
                    | mir::StatementKind::StorageLive(local) => {
                        locals.remove(local);
                        continue;
                    }
                    mir::StatementKind::Nop => continue,
                    _ => return None,
                };
                let (dest, rhs) = &**assignment;
                let value = match rhs {
                    mir::Rvalue::Use(operand, _) => read(&locals, operand)?,
                    mir::Rvalue::Discriminant(place) => {
                        let Value::Outcome(ok) = *locals.get(&place.as_local()?)? else {
                            return None;
                        };
                        Value::Discriminant(result.discriminant_for_variant(tcx, variant(ok)?).val)
                    }
                    mir::Rvalue::Aggregate(kind, fields)
                        if matches!(**kind,mir::AggregateKind::Adt(id,index,_,_,_) if id == result.did() && index == variant(false)?)
                            && fields.len() == 1
                            && read(&locals, fields.iter().next()?)? == Value::Error =>
                    {
                        Value::Outcome(false)
                    }
                    _ => return None,
                };
                locals.insert(dest.as_local()?, value);
            }
            match &block.terminator().kind {
                mir::TerminatorKind::Goto { target } => bb = *target,
                mir::TerminatorKind::SwitchInt { discr, targets } => {
                    let Value::Discriminant(bits) = read(&locals, discr)? else {
                        return None;
                    };
                    bb = targets.target_for_value(bits);
                }
                mir::TerminatorKind::Return
                    if locals.get(&mir::RETURN_PLACE) == Some(&Value::Outcome(success)) =>
                {
                    return Some(vec![]);
                }
                mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    unwind: mir::UnwindAction::Continue,
                    ..
                } if success && args.len() == 2 => {
                    if read(&locals, &args[0].node)? != Value::Input(0) {
                        return None;
                    }
                    let Value::Input(input) = read(&locals, &args[1].node)? else {
                        return None;
                    };
                    let local = destination.as_local()?;
                    let output = ty::EarlyBinder::bind(tcx, self.body.local_decls[local].ty)
                        .instantiate(tcx, self.args);
                    if tcx.try_normalize_erasing_regions(self.env, output).ok()? != self.result {
                        return None;
                    }
                    let raw = func.ty(&self.body.local_decls, tcx);
                    let ty::FnDef(method, site) = *ty::EarlyBinder::bind(tcx, raw)
                        .instantiate(tcx, self.args)
                        .skip_normalization()
                        .kind()
                    else {
                        return None;
                    };
                    let target =
                        ty::Instance::try_resolve(tcx, self.env, method, site.skip_binder())
                            .ok()??;
                    locals.insert(local, Value::Outcome(false));
                    self.trace(*next, locals.clone(), false, remaining)?;
                    locals.insert(local, Value::Outcome(true));
                    let mut calls = self.trace(*next, locals, true, remaining)?;
                    calls.insert(0, (target, input));
                    return Some(calls);
                }
                _ => return None,
            }
        }
        None
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn state_default(
        &mut self,
        e: &Expr<'tcx>,
        id: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let f = &self.program.functions[&self.key];
        let result = self.check.expr_ty(e);
        if !result_parts(tcx, result).is_some_and(|(ok, _)| ok.is_unit())
            || f.error.is_none()
            || f.error_value
            || track_caller(tcx, id)
            || !self.result_exits.contains(&e.hir_id)
            || !tcx.is_mir_available(id)
            || !tcx.defaultness(id).has_value()
            || !ty::Instance::try_resolve(tcx, env, id, site)
                .ok()
                .flatten()
                .is_some_and(|i| i.def_id() == id)
        {
            return Err("unresolved state default".into());
        }
        let body = tcx.optimized_mir(id);
        if body.arg_count != args.len() || args.len() + usize::from(f.state_mut) != f.params.len() {
            return Err("default arity".into());
        }
        // MIR may reuse or ignore an input. Only substitute direct shared
        // parameters: evaluating one again cannot drop a temporary, panic,
        // move the value or invoke a user-provided Deref.
        for (index, arg) in args.iter().enumerate().skip(1) {
            if !matches!(arg.kind, E::Path(_))
                || self.origin(arg) != Some(index)
                || !matches!(
                    self.check.expr_ty(arg).kind(),
                    ty::Ref(_, _, hir::Mutability::Not)
                )
                || self.check.expr_adjustments(arg).iter().any(|a| {
                    !matches!(
                        a.kind,
                        Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                    )
                })
            {
                return Err("computed default argument".into());
            }
        }
        let locals = body
            .args_iter()
            .enumerate()
            .map(|(i, local)| (local, Value::Input(i)))
            .collect();
        let proof = Proof {
            tcx,
            env,
            body,
            args: site,
            result,
        };
        let steps = proof
            .trace(mir::START_BLOCK, locals, true, 64)
            .ok_or("unproven fallible state default")?;
        if steps.is_empty() {
            return Err("empty state default".into());
        }
        let mut lines = Vec::new();
        for (instance, index) in steps {
            let key = Key::original(instance.def_id());
            let callee = self
                .program
                .functions
                .get(&key)
                .ok_or("unknown state operation")?;
            let arg = &args[index];
            if !f.state_mut {
                if !instance.def_id().is_local()
                    || index == 0
                    || callee.state_mut
                    || callee.error != f.error
                    || callee.error_value
                    || callee.caller_context.is_some()
                    || track_caller(tcx, instance.def_id())
                    || callee.params.len() != 2
                    || callee.params[0].1 != f.params[0].1
                {
                    return Err("unsupported local default operation".into());
                }
                let mut key = self.call_key(instance.def_id(), instance.args)?;
                // For a concrete str, resolve the trait implementation in
                // the specialized body instead of requiring a text witness.
                if instance.args.len() == 1
                    && instance.args[0].as_type().is_some_and(|t| t.is_str())
                    && self.check.expr_ty(arg).peel_refs().is_str()
                {
                    key.args = Some(instance.args);
                }
                lines.push(self.invoke_instantiated(
                    key,
                    &[&args[0], arg],
                    None,
                    Some(instance.args),
                    None,
                    None,
                )?);
                continue;
            }
            if !callee.state_mut
                || callee.params.len() != 3
                || callee.error != f.error
                || callee.error_value
                || callee.caller_context.is_some()
                || callee.todo.is_some()
                || callee.erased_borrows
                || callee.params[0].1 != f.params[0].1
                || callee.params[2].1 != f.params[args.len()].1
                || !matches!(
                    self.check.expr_ty(arg).kind(),
                    ty::Ref(_, _, hir::Mutability::Not)
                )
            {
                return Err("unsupported default operation".into());
            }
            // Forward the owner's type parameters identically. The sole
            // operation input may also be instantiated with Rust str, whose
            // shared reference is already a Blood text view.
            if instance.args.types().count() != callee.generics.len() {
                return Err("unproven default type substitution".into());
            }
            let mut types = Vec::new();
            for (actual, declaration) in instance.args.types().zip(&callee.generics) {
                let name = declaration.split(':').next().unwrap();
                match actual.kind() {
                    ty::Param(p) if type_param_name(p.name, p.index) == name => (),
                    ty::Str
                        if name == callee.params[1].1
                            && self.check.expr_ty(arg).peel_refs().is_str() =>
                    {
                        ()
                    }
                    _ => return Err("unproven default type substitution".into()),
                }
                types.push(self.ty(actual)?);
            }
            if !callee.state_methods.is_empty() {
                types.push("BaDispatch".into());
            }
            if !callee.loan_operations.is_empty() {
                types.push("BaProvider".into());
            }
            lines.push(format!(
                "{}<{}>(mut {}, {}, mut {})?",
                callee.name,
                types.join(", "),
                f.params[0].0,
                self.expr(arg)?,
                f.params[args.len()].0
            ));
            self.calls.push(Call {
                target: key,
                handles_error: false,
                origins: vec![Some(0), self.origin(arg), Some(args.len())],
            });
        }
        Ok(block(&lines))
    }
}
