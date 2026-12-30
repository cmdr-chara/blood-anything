//! A provider executes one whole statement on the original Arc<Mutex<T>>.
//! It must catch unwind outside the guard scope. A panic in the method then
//! poisons the mutex before the provider reports failure to Blood.
use super::*;
use crate::lower::dynamic_field::identity;
use crate::lower::rc_dispatch::parameter;
use crate::lower::shared_write::single;
use rustc_span::Symbol;

pub(super) struct Call<'tcx> {
    method: DefId,
    pub(super) args: &'tcx [Expr<'tcx>],
    projection: Option<Projection<'tcx>>,
}

struct Projection<'tcx> {
    field: DefId,
    key: &'tcx Expr<'tcx>,
    lower_bound: u64,
    offset: u64,
    index: usize,
}

// The adapter computes the index while the guard is live. Moving the
// subtraction into Blood is valid only on paths proving it cannot panic.
fn literal(expr: &Expr<'_>) -> Option<u64> {
    let E::Lit(lit) = expr.kind else { return None };
    let LitKind::Int(n, _) = lit.node else {
        return None;
    };
    n.get().try_into().ok()
}

fn lower_bound(body: &hir::Body<'_>, expr: &Expr<'_>) -> Option<u64> {
    let test = if let E::DropTemps(inner) = expr.kind {
        inner
    } else {
        expr
    };
    let E::Binary(op, left, right) = test.kind else {
        return None;
    };
    use hir::BinOpKind::*;
    let (comparison, bound) = if parameter(body, left) == Some(1) {
        (op.node, literal(right)?)
    } else if parameter(body, right) == Some(1) {
        let reverse = match op.node {
            Lt => Gt,
            Le => Ge,
            Ne => Ne,
            _ => return None,
        };
        (reverse, literal(left)?)
    } else {
        return None;
    };
    match comparison {
        Ge => Some(bound),
        Gt => bound.checked_add(1),
        Ne if bound == 0 => Some(1),
        _ => None,
    }
}

fn offset(body: &hir::Body<'_>, expr: &Expr<'_>) -> Option<u64> {
    if parameter(body, expr) == Some(1) {
        return Some(0);
    }
    let E::Binary(op, left, right) = expr.kind else {
        return None;
    };
    if op.node != hir::BinOpKind::Sub || parameter(body, left) != Some(1) {
        return None;
    }
    literal(right)
}

impl<'tcx> Call<'tcx> {
    pub(super) fn describe(&self, tcx: TyCtxt<'tcx>, service: &mut String) -> String {
        let mut path = String::from("lock().unwrap().");
        if let Some(project) = &self.projection {
            service.push_str(&format!("{}Via", identity(project.field)));
            path.push_str(&format!("{}.", tcx.item_name(project.field)));
        }
        service.push_str(&identity(self.method));
        format!("    // {path}{}\n", tcx.def_path_str(self.method))
    }

    pub(super) fn invoke(&self, lower: &mut Lower<'_, 'tcx>, mut call: String) -> Code {
        let mut condition = None;
        for (index, arg) in self.args.iter().enumerate() {
            call.push_str(", ");
            if let Some(project) = &self.projection
                && project.index == index
            {
                let key = lower.expr(project.key)?;
                let ty = lower.ty(lower.check.expr_ty(project.key))?;
                condition = Some(format!("{key} >= {}{ty}", project.lower_bound));
                call.push_str(&format!("({key} - {}{ty})", project.offset));
            } else {
                call.push_str(&lower.expr(arg)?);
            }
        }
        let run = format!("{{ assert {call}) }}");
        Ok(match condition {
            Some(test) => format!("if {test} {run}"),
            None => run,
        })
    }
}

// Arguments cross the boundary before lock acquisition. Only inert copies
// can move across a possibly blocking or panicking lock().unwrap().
fn copy_value(ty: Ty<'_>) -> bool {
    match *ty.kind() {
        ty::Array(element, _) => scalar(element),
        ty::Tuple(fields) => fields.iter().all(copy_value),
        _ => scalar(ty),
    }
}

fn operand<'tcx>(check: &TypeckResults<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    check.expr_adjustments(expr).is_empty()
        && copy_value(check.expr_ty(expr))
        && match expr.kind {
            E::Path(ref path) => matches!(check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Lit(_) => true,
            E::Array(items) | E::Tup(items) => items.iter().all(|item| operand(check, item)),
            _ => false,
        }
}

impl<'tcx> Proof<'_, 'tcx> {
    fn deref_borrow(
        check: &TypeckResults<'tcx>,
        expr: &'tcx Expr<'tcx>,
        target: Ty<'tcx>,
        mode: hir::Mutability,
    ) -> bool {
        let [deref, borrow] = check.expr_adjustments(expr) else {
            return false;
        };
        matches!(&deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl == mode)
            && deref.target == target
            && matches!(borrow.kind, Adjust::Borrow(_))
            && matches!(*borrow.target.kind(), ty::Ref(_, ty, m) if ty == target && m == mode)
    }

    fn guard(
        &self,
        check: &TypeckResults<'tcx>,
        field: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let tcx = self.types.tcx;
        let arc = check.expr_ty(field);
        let mutex = self.types.shared_handle_target(arc)?;
        let ty::Adt(def, params) = *mutex.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Arc, arc.ty_adt_def()?.did())
            || !tcx.is_diagnostic_item(Symbol::intern("Mutex"), def.did())
            || !Self::deref_borrow(check, field, mutex, hir::Mutability::Not)
        {
            return None;
        }
        let data = params.type_at(0);
        let (lock, []) = parent_method(tcx, field)? else {
            return None;
        };
        let (unwrap, []) = parent_method(tcx, lock)? else {
            return None;
        };
        let inherent = |expr: &Expr<'_>, owner: Ty<'tcx>, name: &str| {
            let id = check.type_dependent_def_id(expr.hir_id)?;
            (tcx.trait_of_assoc(id).is_none()
                && tcx
                    .type_of(tcx.impl_of_assoc(id)?)
                    .skip_binder()
                    .ty_adt_def()
                    == owner.ty_adt_def()
                && tcx.item_name(id).as_str() == name)
                .then_some(())
        };
        let result = check.expr_ty(lock);
        let (guard, _) = result_parts(tcx, result)?;
        inherent(lock, mutex, "lock")?;
        inherent(unwrap, result, "unwrap")?;
        let ty::Adt(guard_def, args) = *guard.kind() else {
            return None;
        };
        (tcx.is_diagnostic_item(Symbol::intern("MutexGuard"), guard_def.did())
            && args.types().next() == Some(data)
            && check.expr_adjustments(lock).is_empty()
            && check.expr_ty(unwrap) == guard)
            .then_some((unwrap, data))
    }

    fn resolve_method(
        &self,
        call: &'tcx Expr<'tcx>,
        data: Ty<'tcx>,
    ) -> Option<(DefId, hir::Mutability)> {
        let tcx = self.types.tcx;
        let check = self.check;
        let E::MethodCall(_, _, args, _) = call.kind else {
            return None;
        };
        if !check.expr_ty(call).is_unit()
            || !check.expr_adjustments(call).is_empty()
            || !args.iter().all(|arg| operand(check, arg))
        {
            return None;
        }
        let method = check.type_dependent_def_id(call.hir_id)?;
        let subst = check.node_args(call.hir_id);
        if !subst.is_empty()
            || tcx.trait_of_assoc(method).is_some()
            || !tcx.visibility(method).is_public()
            || track_caller(tcx, method)
            || tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder() != data
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.body.value.hir_id.owner.def_id);
        let instance = ty::Instance::try_resolve(tcx, env, method, subst).ok()??;
        let sig = tcx.fn_sig(method).skip_binder().skip_binder();
        let (receiver, inputs) = sig.inputs().split_first()?;
        let ty::Ref(_, target, mode) = *receiver.kind() else {
            return None;
        };
        if sig.safety().is_unsafe()
            || !matches!(instance.def, ty::InstanceKind::Item(id) if id == method)
            || target != data
            || inputs.len() != args.len()
            || !inputs
                .iter()
                .zip(args)
                .all(|(&ty, arg)| ty == check.expr_ty(arg))
        {
            return None;
        }
        Some((method, mode))
    }

    pub(super) fn locked(&mut self, field: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        let (guard, data) = self.guard(check, field)?;
        let (call, args) = parent_method(tcx, guard)?;
        let (method, mode) = self.resolve_method(call, data)?;
        // Sibling expressions could observe a live guard. Even a tail
        // expression can outlive a local destructor in older Rust editions.
        if !matches!(tcx.parent_hir_node(call.hir_id), hir::Node::Stmt(stmt)
            if matches!(stmt.kind, StmtKind::Semi(_)))
            || !Self::deref_borrow(check, guard, data, mode)
        {
            return None;
        }
        self.slots.operations.insert(
            call.hir_id,
            Slot {
                field: Location::Direct(check.field_index(field.hir_id).as_usize()),
                ty: check.expr_ty(call),
                action: Action::Locked(Box::new(Call {
                    method,
                    args,
                    projection: None,
                })),
            },
        );
        Some(())
    }

    // The closure receives a reborrow of an actual field, not a copied
    // payload. Check both implicit derefs (Arc and MutexGuard) separately.
    fn projected_field(
        &self,
        body: &'tcx hir::Body<'tcx>,
        loan: &'tcx Expr<'tcx>,
    ) -> Option<(usize, DefId, Ty<'tcx>)> {
        let tcx = self.types.tcx;
        let check = tcx.typeck_body(body.id());
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = loan.kind else {
            return None;
        };
        let E::Field(guard, _) = place.kind else {
            return None;
        };
        let E::MethodCall(_, lock, [], _) = guard.kind else {
            return None;
        };
        let E::MethodCall(_, field, [], _) = lock.kind else {
            return None;
        };
        let E::Field(base, _) = field.kind else {
            return None;
        };
        let (unwrap, data) = self.guard(check, field)?;
        let ty::Adt(def, args) = *data.kind() else {
            return None;
        };
        let [deref] = check.expr_adjustments(guard) else {
            return None;
        };
        if !def.is_struct()
            || !args.is_empty()
            || unwrap.hir_id != guard.hir_id
            || parameter(body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty_adjusted(base).ty_adt_def()?.did() != self.slots.owner
            || !matches!(&deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl.is_mut())
            || deref.target != data
            || !check.expr_adjustments(place).is_empty()
            || !builtin_reborrow(check.expr_adjustments(loan))
        {
            return None;
        }
        let member = &def.non_enum_variant().fields[check.field_index(place.hir_id)];
        let target = check.expr_ty(place);
        if !member.vis.is_public() || member.ty(tcx, args).skip_normalization() != target {
            return None;
        }
        Some((
            check.field_index(field.hir_id).as_usize(),
            member.did,
            target,
        ))
    }

    fn adapter(
        &self,
        id: DefId,
        key: &'tcx Expr<'tcx>,
        index: usize,
    ) -> Option<(usize, Ty<'tcx>, Projection<'tcx>)> {
        let tcx = self.types.tcx;
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let [_, selector, callback] = body.params else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let param = check.pat_ty(callback.pat);
        let ty::Uint(width) = *check.pat_ty(selector.pat).kind() else {
            return None;
        };
        if width == ty::UintTy::U128
            || !matches!(key.kind, E::Path(_))
            || !operand(self.check, key)
            || self.check.expr_ty(key) != check.pat_ty(selector.pat)
            || tcx.trait_of_assoc(id).is_some()
            || track_caller(tcx, id)
            || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
            || tcx.generics_of(id).count() != 1
            || !matches!(
                tcx.generics_of(id).own_params.first()?.kind,
                ty::GenericParamDefKind::Type {
                    synthetic: true,
                    ..
                }
            )
            || !matches!(param.kind(), ty::Param(_))
            || tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), param)
        {
            return None;
        }
        let E::If(test, branch, None) = single(body.value)?.kind else {
            return None;
        };
        let lower_bound = lower_bound(body, test)?;
        let (_, max) = check
            .pat_ty(selector.pat)
            .numeric_min_and_max_as_bits(tcx)?;
        let invoke = single(branch)?;
        let E::Call(fun, [loan, value]) = invoke.kind else {
            return None;
        };
        let offset = offset(body, value)?;
        if offset > lower_bound
            || u128::from(lower_bound) > max
            || parameter(body, fun) != Some(2)
            || !check.expr_adjustments(fun).is_empty()
            || !check.expr_adjustments(value).is_empty()
            || check.expr_ty(value) != check.pat_ty(selector.pat)
            || !check.expr_ty(invoke).is_unit()
            || tcx.trait_of_assoc(check.type_dependent_def_id(invoke.hir_id)?)?
                != tcx.lang_items().fn_once_trait()?
        {
            return None;
        }
        let (slot, field, target) = self.projected_field(body, loan)?;
        Some((
            slot,
            target,
            Projection {
                field,
                key,
                lower_bound,
                offset,
                index,
            },
        ))
    }

    pub(super) fn locked_adapter(
        &mut self,
        site: &'tcx Expr<'tcx>,
        key: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let id = check.type_dependent_def_id(site.hir_id)?;
        let body = tcx.hir_body(closure.body);
        let [receiver, index] = body.params else {
            return None;
        };
        let call = single(body.value)?;
        let E::MethodCall(_, base, args, _) = call.kind else {
            return None;
        };
        // Resolve the index by binding, including when captured data
        // precedes it in the call. All other arguments are inert copies.
        let mut positions = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| parameter(body, arg) == Some(1));
        let position = positions.next()?.0;
        if positions.next().is_some()
            || args
                .iter()
                .any(|arg| !matches!(arg.kind, E::Lit(_) | E::Path(_)))
        {
            return None;
        }
        let (slot, data, projection) = self.adapter(id, key, position)?;
        let (method, mode) = self.resolve_method(call, data)?;
        if !mode.is_mut()
            || !check.expr_adjustments(callback).is_empty()
            || !check.expr_ty(site).is_unit()
            || parameter(body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || !matches!(*check.pat_ty(receiver.pat).kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == data)
            || check.pat_ty(index.pat) != check.expr_ty(key)
            || tcx.closure_captures(closure.def_id).iter().any(|capture| {
                !capture.place.projections.is_empty() || !copy_value(capture.place.base_ty)
            })
        {
            return None;
        }
        self.slots.operations.insert(
            site.hir_id,
            Slot {
                field: Location::Direct(slot),
                ty: check.expr_ty(site),
                action: Action::Locked(Box::new(Call {
                    method,
                    args,
                    projection: Some(projection),
                })),
            },
        );
        Some(())
    }
}
