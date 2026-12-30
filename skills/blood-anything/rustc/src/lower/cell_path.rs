//! Resolve a field reached by projections, builtin dereferences and standard Rc dereferences.
use super::dynamic_field::identity;
use super::rc_dispatch::parameter;
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;
use rustc_middle::mir::{TerminatorKind as Term, UnwindAction};

#[derive(PartialEq)]
pub(crate) struct CellPath {
    root: DefId,
    fields: Vec<DefId>,
}

// rustc inserts Unsize for some moves of dyn objects that only change
// lifetimes. Reject changes to the pointee, metadata or allocator.
pub(super) fn unchanged<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'_>,
) -> bool {
    match check.expr_adjustments(expr) {
        [] => true,
        [adj]
            if matches!(
                adj.kind,
                Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
            ) =>
        {
            tcx.erase_and_anonymize_regions(check.expr_ty(expr))
                == tcx.erase_and_anonymize_regions(adj.target)
        }
        _ => false,
    }
}

fn field_path<'tcx>(
    types: &Types<'tcx>,
    body: &hir::Body<'tcx>,
    check: &TypeckResults<'tcx>,
    mut place: &'tcx Expr<'tcx>,
) -> Option<Vec<DefId>> {
    let mut fields = Vec::new();
    while let E::Field(base, _) = place.kind {
        let owner = check.expr_ty_adjusted(base);
        let def = owner.ty_adt_def()?;
        if !def.is_struct() {
            return None;
        }
        let mut current = check.expr_ty(base);
        for adj in check.expr_adjustments(base) {
            current = match (&adj.kind, *current.kind()) {
                (Adjust::Deref(DerefAdjustKind::Builtin), ty::Ref(_, t, _)) => t,
                (Adjust::Deref(DerefAdjustKind::Overloaded(op)), _)
                    if op.mutbl == hir::Mutability::Not =>
                {
                    types.rc_target(current)?
                }
                _ => return None,
            };
            if current != adj.target {
                return None;
            }
        }
        fields.push(def.non_enum_variant().fields[check.field_index(place.hir_id)].did);
        place = base;
    }
    if fields.is_empty() || parameter(body, place) != Some(0) {
        return None;
    }
    fields.reverse();
    Some(fields)
}

impl CellPath {
    // An inherent accessor can return the exact RefCell guard by value.
    pub(super) fn via<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        guard: &'tcx Expr<'tcx>,
        method: &str,
    ) -> Option<(CellPath, Ty<'tcx>)> {
        if let Some(proof) = CellPath::prove(types, body, guard, method) {
            return Some(proof);
        }
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let E::MethodCall(_, base, [], _) = guard.kind else {
            return None;
        };
        let id = check.type_dependent_def_id(guard.hir_id)?;
        if tcx.trait_of_assoc(id).is_some()
            || track_caller(tcx, id)
            || parameter(body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(base))
                != tcx.erase_and_anonymize_regions(check.expr_ty(base))
        {
            return None;
        }
        let getter = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let tail = direct_tail(getter.value)?;
        let inner = tcx.typeck_body(getter.id());
        if !inner.expr_adjustments(tail).is_empty()
            || tcx.erase_and_anonymize_regions(inner.expr_ty(tail))
                != tcx.erase_and_anonymize_regions(check.expr_ty(guard))
        {
            return None;
        }
        CellPath::prove(types, getter, tail, method)
    }

    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        guard: &'tcx Expr<'tcx>,
        method: &str,
    ) -> Option<(Self, Ty<'tcx>)> {
        let check = types.tcx.typeck_body(body.id());
        let E::MethodCall(_, place, [], _) = guard.kind else {
            return None;
        };
        let (path, cell) = Self::resolve(types, body, place)?;
        let payload = types.cell_guard_payload(check, guard, cell, method)?;
        Some((path, payload))
    }

    pub(super) fn field<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        place: &'tcx Expr<'tcx>,
    ) -> Option<Self> {
        Self::project(types, body, place, hir::Mutability::Not)
    }

    pub(super) fn project<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        place: &'tcx Expr<'tcx>,
        mode: hir::Mutability,
    ) -> Option<Self> {
        let check = types.tcx.typeck_body(body.id());
        let ty::Ref(_, owner, actual) = *check.pat_ty(body.params.first()?.pat).kind() else {
            return None;
        };
        let ty::Adt(def, params) = *owner.kind() else {
            return None;
        };
        if actual != mode
            || !def.is_struct()
            || !def.did().is_local()
            || params.types().next().is_some()
            || params.consts().next().is_some()
        {
            return None;
        }
        let fields = field_path(types, body, check, place)?;
        Some(Self {
            root: def.did(),
            fields,
        })
    }

    pub(super) fn resolve<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        place: &'tcx Expr<'tcx>,
    ) -> Option<(Self, Ty<'tcx>)> {
        let path = Self::field(types, body, place)?;
        let check = types.tcx.typeck_body(body.id());
        let handle = check.expr_ty(place).peel_refs();
        let cell = types.rc_target(handle).unwrap_or(handle);
        if !matches!(*check.expr_ty_adjusted(place).kind(),ty::Ref(_,t,hir::Mutability::Not) if t==cell)
        {
            return None;
        }
        Some((path, cell))
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        let name = format!("BaSharedInput{}", identity(self.root));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn name(&self) -> String {
        self.fields
            .iter()
            .map(|&id| identity(id))
            .collect::<Vec<_>>()
            .join("Via")
    }

    pub(super) fn describe(&self, tcx: TyCtxt<'_>) -> String {
        self.fields
            .iter()
            .map(|&id| tcx.def_path_str(id))
            .collect::<Vec<_>>()
            .join(" -> ")
    }
}

// The HIR proves there are no sibling effects. Check every normal and
// unwinding exit of the operation using MIR locals, not block numbers.
pub(super) fn releases_in_order(
    tcx: TyCtxt<'_>,
    id: DefId,
    getter: Option<DefId>,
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
    let owner = match getter {
        Some(id) => match unique_call(id) {
            Some((_, local, _)) => Some(local),
            None => return false,
        },
        None => None,
    };
    let Some((_, guard, borrow_unwind)) = unique_call(borrow) else {
        return false;
    };
    let Some((call, _, method_unwind)) = unique_call(method) else {
        return false;
    };
    // A failed borrow has no guard. Only a temporary owner needs cleanup
    // at that point. Both method exits must first release the guard.
    let mut exits = call.successors().map(|bb| (bb, false)).collect::<Vec<_>>();
    if owner.is_some()
        && let UnwindAction::Cleanup(block) = borrow_unwind
    {
        exits.push((block, true));
    }
    if exits.is_empty()
        || owner.is_some() && matches!(borrow_unwind, UnwindAction::Continue)
        || matches!(method_unwind, UnwindAction::Continue)
    {
        return false;
    }
    // Follow each exit until the last required drop. Shared cleanup suffixes
    // are common, but a cycle cannot prove eventual release.
    for (mut block, mut dropped) in exits {
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(block) {
                return false;
            }
            match &body.basic_blocks[block].terminator().kind {
                Term::Drop { place, target, .. } if place.as_local() == Some(guard) && !dropped => {
                    if owner.is_none() {
                        break;
                    }
                    dropped = true;
                    block = *target;
                }
                Term::Drop { place, .. } if dropped && place.as_local() == owner => break,
                Term::Goto { target } => block = *target,
                _ => return false,
            }
        }
    }
    true
}
