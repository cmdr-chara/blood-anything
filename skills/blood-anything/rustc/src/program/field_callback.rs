use super::*;

// Normalization annotates projection aliases with a rigidity flag: rigid in
// the caller's own bounds, still normalizable in a use-site instantiation.
// The flag does not change the type identity, so comparisons of the same
// projection across the two spellings must ignore it, recursively through
// the tuple arguments of the fn traits.
fn rigid_blind_ty_eq<'tcx>(left: Ty<'tcx>, right: Ty<'tcx>) -> bool {
    match (left.kind(), right.kind()) {
        (ty::Alias(_, l), ty::Alias(_, r)) => {
            l.kind == r.kind
                && rigid_blind_args_eq(l.args, r.args)
        }
        (ty::Tuple(l), ty::Tuple(r)) => {
            l.len() == r.len()
                && l.iter().zip(r.iter()).all(|(l, r)| rigid_blind_ty_eq(l, r))
        }
        _ => left == right,
    }
}

fn rigid_blind_args_eq<'tcx>(
    left: ty::GenericArgsRef<'tcx>,
    right: ty::GenericArgsRef<'tcx>,
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right.iter()).all(|(l, r)| {
            match (l.as_type(), r.as_type()) {
                (Some(lt), Some(rt)) => rigid_blind_ty_eq(lt, rt),
                _ => l == r,
            }
        })
}


// Dispatch on F, borrowing its slot for FnMut and consuming it for FnOnce.
// Input modes are part of the witness identity since references erase in Blood.
pub(crate) fn witness<'tcx>(
    tcx: TyCtxt<'tcx>,
    reference: ty::TraitRef<'tcx>,
) -> Option<(String, ty::ClosureKind, &'tcx ty::List<Ty<'tcx>>)> {
    let kind = tcx.fn_trait_kind_from_def_id(reference.def_id)?;
    let mut name = match kind {
        ty::ClosureKind::Fn => "BaFn",
        ty::ClosureKind::FnMut => "BaFnMut",
        ty::ClosureKind::FnOnce => "BaFnOnce",
    }
    .to_string();
    let ty::Tuple(inputs) = *reference.args.type_at(1).kind() else {
        return None;
    };
    for input in inputs {
        name.push(match input.kind() {
            ty::Ref(_, _, hir::Mutability::Mut) => 'M',
            ty::Ref(..) => 'R',
            _ => 'V',
        });
    }
    Some((name, kind, inputs))
}

pub(super) fn bound<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    reference: ty::TraitRef<'tcx>,
    heads: &[String],
) -> Option<String> {
    let tcx = types.tcx;
    let (name, kind, inputs) = witness(tcx, reference)?;
    let output = tcx.param_env(id).caller_bounds().find_map(|clause| {
        let projection = tcx.instantiate_bound_regions_with_erased(clause.as_projection_clause()?);
        let term = projection.projection_term;
        (tcx.is_lang_item(tcx.parent(projection.def_id()), crate::LangItem::FnOnce)
            && rigid_blind_args_eq(
                tcx.erase_and_anonymize_regions(term.args),
                tcx.erase_and_anonymize_regions(reference.args),
            ))
        .then(|| projection.term.as_type())?
    })?;
    if types.borrowed(output) {
        return None;
    }
    let render = |ty: Ty<'tcx>| {
        if ty.is_ref() || wide_int(ty) || ty.has_escaping_bound_vars() {
            return None;
        }
        let text = propagation_type_string(tcx, types, ty).ok()?;
        for arg in ty.walk().filter_map(|arg| arg.as_type()) {
            if matches!(arg.kind(), ty::Param(_) | ty::Alias(..))
                && !heads.contains(&propagation_type_string(tcx, types, arg).ok()?)
            {
                return None;
            }
        }
        Some(text)
    };
    let receiver = match kind {
        ty::ClosureKind::Fn => "this: Self",
        ty::ClosureKind::FnMut => "mut this: Self",
        ty::ClosureKind::FnOnce => "move this: Self",
    };
    let mut params = vec![receiver.to_string()];
    let mut formals = Vec::new();
    let mut args = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        let (mode, ty) = match input.kind() {
            ty::Ref(_, inner, hir::Mutability::Mut) => ("mut ", *inner),
            ty::Ref(_, inner, _) => ("", *inner),
            _ if kind != ty::ClosureKind::Fn => ("move ", input),
            _ => ("", input),
        };
        args.push(render(ty)?);
        formals.push(format!("A{i}"));
        params.push(format!("{mode}arg{i}: A{i}"));
    }
    args.push(render(output)?);
    formals.push("R".into());
    types
        .witness_declarations
        .borrow_mut()
        .entry(name.clone())
        .or_insert_with(|| {
            format!(
                "pub trait {name}<{}> {{ fn invoke({}) -> R }}",
                formals.join(", "),
                params.join(", ")
            )
        });
    Some(format!("{name}<{}>", args.join(", ")))
}
