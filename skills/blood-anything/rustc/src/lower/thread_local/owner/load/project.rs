//! A temporary strong ticket can be consumed by a single scalar operation.
//! The host borrows the supplied allocation (never a new lookup of the key),
//! performs the resolved operation and drops the Ref before the Rc.
use super::*;
use rustc_middle::mir::{TerminatorKind as Term, UnwindAction};

// The HIR proves there are no sibling effects. Check every normal and
// unwinding exit of the operation using MIR locals, not block numbers.
fn releases_in_order(
    tcx: TyCtxt<'_>,
    id: DefId,
    getter: DefId,
    borrow: DefId,
    method: DefId,
) -> bool {
    if !tcx.is_mir_available(id) {
        return false;
    }
    let body = tcx.optimized_mir(id);
    let unique_call = |callee| {
        let mut calls = body.basic_blocks.iter().filter_map(|block| {
            let term = block.terminator();
            if let Term::Call {
                func,
                destination,
                unwind,
                ..
            } = &term.kind
                && func.const_fn_def()?.0 == callee
            {
                Some((term, destination.as_local()?, *unwind))
            } else {
                None
            }
        });
        let call = calls.next()?;
        calls.next().is_none().then_some(call)
    };
    let Some((_, owner, _)) = unique_call(getter) else {
        return false;
    };
    let Some((_, guard, borrow_unwind)) = unique_call(borrow) else {
        return false;
    };
    let Some((call, _, method_unwind)) = unique_call(method) else {
        return false;
    };
    // A failed borrow has no guard. A failed method has both temporaries.
    let mut exits = call.successors().map(|bb| (bb, false)).collect::<Vec<_>>();
    if let UnwindAction::Cleanup(block) = borrow_unwind {
        exits.push((block, true));
    }
    if exits.is_empty()
        || matches!(borrow_unwind, UnwindAction::Continue)
        || matches!(method_unwind, UnwindAction::Continue)
    {
        return false;
    }
    // Follow each exit up to the owner's drop. Shared cleanup suffixes
    // are common, but a cycle cannot prove eventual release.
    for (mut block, mut dropped) in exits {
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(block) {
                return false;
            }
            match &body.basic_blocks[block].terminator().kind {
                Term::Drop { place, target, .. } if place.as_local() == Some(guard) && !dropped => {
                    dropped = true;
                    block = *target;
                }
                Term::Drop { place, .. } if place.as_local() == Some(owner) && dropped => break,
                Term::Goto { target } => block = *target,
                _ => return false,
            }
        }
    }
    true
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn thread_owner_method(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let mut guard = receiver;
        let mut fields = Vec::new();
        while let E::Field(base, _) = guard.kind {
            if guard.hir_id != receiver.hir_id && !self.check.expr_adjustments(guard).is_empty() {
                return Ok(None);
            }
            fields.push(self.check.field_index(guard.hir_id).as_usize());
            guard = base;
        }
        let E::MethodCall(_, handle, [], _) = guard.kind else {
            return Ok(None);
        };
        let E::Call(_, []) = handle.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(call.hir_id) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let target = self.check.expr_ty_adjusted(receiver);
        let ty::Ref(_, inner, hir::Mutability::Not) = *target.kind() else {
            return Ok(None);
        };
        let Some(imp) = tcx.impl_of_assoc(method) else {
            return Ok(None);
        };
        if tcx.trait_of_assoc(method).is_some()
            || tcx.generics_of(method).count() != 0
            || tcx.type_of(imp).skip_binder() != inner
            || track_caller(tcx, method)
            || !resolves(tcx, self.check.raw, call.hir_id, method)
            || (!fields.is_empty()
                && (self.check.expr_ty(receiver) != inner
                    || !builtin_reborrow(self.check.expr_adjustments(receiver))))
        {
            return Ok(None);
        }
        fields.reverse();
        self.thread_projection(call, guard, Some((method, fields)))
    }

    pub(in crate::lower) fn thread_owner_field(
        &mut self,
        field: &'tcx Expr<'tcx>,
        guard: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        self.thread_projection(field, guard, None)
    }

    fn thread_projection(
        &mut self,
        read: &'tcx Expr<'tcx>,
        guard: &'tcx Expr<'tcx>,
        operation: Option<(DefId, Vec<usize>)>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, handle, [], _) = guard.kind else {
            return Ok(None);
        };
        let E::Call(callee, []) = handle.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = callee.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, callee.hir_id) else {
            return Ok(None);
        };
        let key = Key::original(id);
        let Some(function) = self.program.functions.get(&key) else {
            return Ok(None);
        };
        let (owner, suffix) = if let Some(load) = &function.thread_load {
            if !load.projectable() {
                return Ok(None);
            }
            (
                function.output.clone(),
                format!("Key{}", load.key.index.as_u32()),
            )
        } else if let Some(ticket) = &function.imported_thread_ticket {
            (
                ticket.clone(),
                format!("From{}_{}", id.krate.as_u32(), id.index.as_u32()),
            )
        } else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let types = &self.program.types;
        let value = self.check.expr_ty(read);
        let body = tcx.hir_body_owned_by(self.id.expect_local());
        let source = direct_tail(body.value).and_then(|e| {
            crate::types::views::scalar_source(tcx, self.check.raw, e, |e| e.hir_id == read.hir_id)
        });
        let payload =
            types.rc_guard_payload(self.check.raw, guard, self.check.expr_ty(handle), "borrow");
        let direct = operation
            .as_ref()
            .is_some_and(|(_, fields)| fields.is_empty());
        let adjusted = self.check.expr_ty_adjusted(guard);
        let target = if direct {
            adjusted.peel_refs()
        } else {
            adjusted
        };
        if source.is_none()
            || payload != Some(target)
            || !target.ty_adt_def().is_some_and(|def| def.is_struct())
            || !(scalar(value) || value.is_floating_point())
            || !self.check.expr_adjustments(read).is_empty()
            || !function.params.is_empty()
            || tcx.generics_of(id).count() != 0
            || track_caller(tcx, id)
            || !resolves(tcx, self.check.raw, callee.hir_id, id)
        {
            return Err("unproved temporary thread-local owner projection".into());
        }
        let (service, method) = if let Some((method, fields)) = operation {
            let borrow = self
                .check
                .type_dependent_def_id(guard.hir_id)
                .ok_or("unresolved guard")?;
            if !resolves(tcx, self.check.raw, guard.hir_id, borrow)
                || !releases_in_order(tcx, self.id, id, borrow, method)
            {
                return Err("unproven temporary guard cleanup".into());
            }
            let mut service = format!(
                "BaThreadCall{}_{}",
                method.krate.as_u32(),
                method.index.as_u32()
            );
            for index in fields {
                service.push_str(&format!("At{index}"));
            }
            (
                format!("{service}{suffix}"),
                format!("invoke_{}", tcx.item_name(method)),
            )
        } else {
            let E::Field(_, name) = read.kind else {
                unreachable!()
            };
            let index = self.check.field_index(read.hir_id);
            (
                format!("BaThreadField{}{suffix}", index.as_usize()),
                format!("read_{}", name.name),
            )
        };
        if self.unique_local(service.clone()) != service {
            return Err("thread-local projection service name collision".into());
        }
        let result = self.ty(value)?;
        let decl = format!(
            "pub service {service} {{\n    fn {method}(move owner: {owner}) -> Option<{result}>;\n}}"
        );
        types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(decl);
        self.effects.needs.insert(service.clone());
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![],
        });
        let projected = self.unique_local("baProjected".into());
        Ok(Some(format!(
            "match {service}.{method}(move {}()) {{ .Some({projected}) => {projected}, .None => {{ assert false }} }}",
            function.name
        )))
    }
}
