//! Forward remaining Vec elements and an optional projection to a proved
//! entry reduction. Keep the RandomState constructor at the call site so
//! even an empty input advances the caller's key stream exactly once.
use super::*;

pub(crate) struct Forward<'tcx> {
    callee: DefId,
    seed: &'tcx Expr<'tcx>,
    reduction: Box<EntryFold<'tcx>>,
}

impl<'tcx> Forward<'tcx> {
    pub(super) fn signature(&self, f: &mut Function<'_>) {
        self.reduction.signature(f);
        f.params.pop();
        f.owned.remove(&f.params.len());
    }

    pub(super) fn render(&self, program: &Program<'tcx>, lower: &mut Lower<'_, 'tcx>) -> Code {
        let target = Key::original(self.callee);
        let f = program
            .functions
            .get(&target)
            .ok_or("missing entry reduction")?;
        let receiver = match f.entry_fold {
            Some(EntryFold::Build(_)) => "move items",
            Some(EntryFold::AllInserted(_)) => "mut items",
            _ => return Err("unproved entry reduction".into()),
        };
        let mut params = vec![receiver];
        let mut origins = vec![Some(0)];
        if f.params.len() == 3 {
            params.push("project");
            origins.push(Some(1));
        }
        let state = lower.expr(self.seed)?;
        origins.push(None);
        lower.calls.push(Call {
            target,
            handles_error: false,
            origins,
        });
        let args = f
            .generics
            .iter()
            .map(|g| g.split(':').next().unwrap())
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!(
            "{{ {}<{args}>({}, move {state}) }}",
            f.name,
            params.join(", ")
        ))
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Forward<'tcx>> {
    let tcx = types.tcx;
    if !(1..=2).contains(&sig.inputs().len())
        || !matches!(sig.inputs()[0].peel_refs().kind(), ty::Param(_))
        || (sig.output() != tcx.types.bool
            && !tcx.is_diagnostic_item(sym::HashMap, sig.output().ty_adt_def()?.did()))
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(key.id.as_local()?);
    let tail = direct_tail(body.value)?;
    let check = tcx.typeck_body(body.id());
    let (callee, substs, forwarded, seed) = match tail.kind {
        E::Call(fun, [forwarded @ .., seed]) if matches!(fun.kind, E::Path(_)) => {
            let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
                return None;
            };
            if tcx.def_kind(id) != DefKind::Fn {
                return None;
            }
            (
                id,
                args.skip_binder(),
                forwarded.iter().collect::<Vec<_>>(),
                seed,
            )
        }
        E::MethodCall(_, recv, [forwarded @ .., seed], _) => {
            let id = check.type_dependent_def_id(tail.hir_id)?;
            let tr = tcx.trait_of_assoc(id)?;
            // A trait call on Self can use the default body only if the
            // sole blanket implementation has no overrides.
            if !tr.is_local()
                || Some(tr) != tcx.trait_of_assoc(key.id)
                || !crate::types::unique_blanket_trait(tcx, tr)
                || !tcx
                    .impl_item_implementor_ids(tcx.all_impls(tr).next()?)
                    .is_empty()
            {
                return None;
            }
            let inputs = std::iter::once(recv).chain(forwarded).collect::<Vec<_>>();
            (id, check.node_args(tail.hir_id), inputs, seed)
        }
        _ => return None,
    };
    let E::Call(fun, []) = seed.kind else {
        return None;
    };
    let ty::FnDef(new, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let state = check.expr_ty(seed);
    let identity = ty::GenericArgs::identity_for_item(tcx, key.id);
    if !callee.is_local()
        || callee == key.id
        || tcx.hir_maybe_body_owned_by(callee.as_local()?).is_none()
        || !check.expr_adjustments(tail).is_empty()
        || !matches!(fun.kind, E::Path(_))
        || !check.expr_adjustments(seed).is_empty()
        || !types.standard_random_state(state)
        || tcx.item_name(new).as_str() != "new"
        || tcx.trait_of_assoc(new).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(new)?)
            .instantiate_identity()
            .skip_normalization()
            != state
        || substs.len() != identity.len() + 1
        || !substs.iter().take(identity.len()).eq(identity.iter())
        || substs.last()?.as_type()? != state
        || forwarded.len() != body.params.len()
    {
        return None;
    }
    for (index, (arg, param)) in forwarded.into_iter().zip(body.params).enumerate() {
        let adjustments = check.expr_adjustments(arg);
        if !matches!(arg.kind, E::Path(_))
            || local_path_binding(check, arg)? != by_value(param.pat)?
            || !(adjustments.is_empty()
                || (index == 0
                    && builtin_reborrow(adjustments)
                    && tcx.erase_and_anonymize_regions(check.expr_ty(arg))
                        == tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg))))
        {
            return None;
        }
    }
    let target = Key::original(callee);
    let callee_sig = normalized_signature(tcx, target).ok()?;
    if callee_sig.safety().is_unsafe()
        || track_caller(tcx, callee)
        || callee_sig.inputs().len() != body.params.len() + 1
        || !matches!(callee_sig.inputs().last()?.kind(), ty::Param(p) if p.index as usize == identity.len())
    {
        return None;
    }
    let reduction = explicit_state(types, target, callee_sig)?;
    if !matches!(reduction, EntryFold::Build(_) | EntryFold::AllInserted(_)) {
        return None;
    }
    Some(Forward {
        callee,
        seed,
        reduction: Box::new(reduction),
    })
}
