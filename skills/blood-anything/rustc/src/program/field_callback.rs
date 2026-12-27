use super::*;

// A stored callback is a value of F, not a function pointer. Dispatch on
// that value, borrowing its actual slot for FnMut. The input modes are
// part of the witness identity since references erase in Blood.
pub(crate) fn witness<'tcx>(
    tcx: TyCtxt<'tcx>,
    reference: ty::TraitRef<'tcx>,
) -> Option<(String, bool, &'tcx ty::List<Ty<'tcx>>)> {
    let mutable = match tcx.fn_trait_kind_from_def_id(reference.def_id)? {
        ty::ClosureKind::Fn => false,
        ty::ClosureKind::FnMut => true,
        ty::ClosureKind::FnOnce => return None,
    };
    let ty::Tuple(inputs) = *reference.args.type_at(1).kind() else {
        return None;
    };
    let mut name = if mutable { "BaFnMut" } else { "BaFn" }.to_string();
    for input in inputs {
        name.push(match input.kind() {
            ty::Ref(_, _, hir::Mutability::Mut) => 'M',
            ty::Ref(..) => 'R',
            _ => 'V',
        });
    }
    Some((name, mutable, inputs))
}

pub(super) fn bound<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    reference: ty::TraitRef<'tcx>,
    heads: &[String],
) -> Option<String> {
    let tcx = types.tcx;
    let (name, mutable, inputs) = witness(tcx, reference)?;
    let output = tcx.param_env(id).caller_bounds().find_map(|clause| {
        let projection = tcx.instantiate_bound_regions_with_erased(clause.as_projection_clause()?);
        let term = projection.projection_term;
        (tcx.is_lang_item(tcx.parent(projection.def_id()), crate::LangItem::FnOnce)
            && tcx.erase_and_anonymize_regions(term.args)
                == tcx.erase_and_anonymize_regions(reference.args))
        .then(|| projection.term.as_type())?
    })?;
    if types.borrowed(output) || result_parts(tcx, output).is_some() {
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
    let receiver = if mutable {
        "mut this: Self"
    } else {
        "this: Self"
    };
    let mut params = vec![receiver.to_string()];
    let mut formals = Vec::new();
    let mut args = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        let (mode, ty) = match input.kind() {
            ty::Ref(_, inner, hir::Mutability::Mut) => ("mut ", *inner),
            ty::Ref(_, inner, _) => ("", *inner),
            _ if mutable => ("move ", input),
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
