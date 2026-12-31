// Keep the full relation for a nested receiver whose trait argument is
// the intermediate type: trait Family { type State: Step<Self>; }.
// Step::Output is a separate Blood parameter, fixed by the same witness.
use super::*;

pub(crate) fn output<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    receiver: Ty<'tcx>,
    argument: Ty<'tcx>,
) -> Option<DefId> {
    let (path, index) = NestedProjection::from_type(receiver)?;
    let ty::Alias(_, alias) = receiver.kind() else {
        return None;
    };
    if path.prefix.is_some()
        || ![path.first, path.second, owner]
            .iter()
            .all(|d| d.is_local())
        || alias.args.type_at(0) != argument
        || tcx.generics_of(owner).count() != 2
        || !crate::types::encodes_trait_type_parameters(tcx, owner)
        || !projection_copy(tcx, path.second)
    {
        return None;
    }
    let [item] = *associated_types(tcx, owner).as_slice() else {
        return None;
    };
    if tcx.parent(item) != owner || !projection_copy(tcx, item) {
        return None;
    }
    // A second instance of the same trait on this type could pick a
    // different output. Blood can dispatch only one row for this receiver.
    let mut bounds = tcx
        .explicit_item_bounds(path.second)
        .iter_instantiated_copied(tcx, alias.args)
        .filter_map(|clause| clause.skip_norm_wip().0.as_trait_clause()?.no_bound_vars())
        .filter(|clause| clause.def_id() == owner);
    let bound = bounds.next()?;
    (bounds.next().is_none()
        && bound.polarity == ty::ClausePolarity::Positive
        && NestedProjection::from_type(bound.self_ty()) == Some((path, index))
        && bound.trait_ref.args[1].as_type() == Some(argument))
    .then_some(item)
}

impl<'tcx> Function<'tcx> {
    pub(super) fn declare_linked_projection(
        &mut self,
        types: &Types<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
        path: NestedProjection,
        owner: DefId,
    ) -> Result<(), String> {
        let tcx = types.tcx;
        let error = "unsupported linked associated type";
        let receiver = path.resolve(tcx, id, param).ok_or(error)?;
        let ty::Alias(_, alias) = receiver.kind() else {
            return Err(error.into());
        };
        let argument = alias.args.type_at(0);
        let item = output(tcx, owner, receiver, argument).ok_or(error)?;
        let term = Ty::new_projection(tcx, ty::IsRigid::No, item, [receiver, argument]);
        let normal = tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(tcx, id),
                ty::Unnormalized::new_wip(term),
            )
            .map_err(|_| error)?;
        if !matches!(normal.kind(), ty::Alias(_, projection)
            if projection.kind == (ty::AliasTyKind::Projection { def_id: item })
                && projection.args[0].as_type() == Some(receiver)
                && projection.args[1].as_type() == Some(argument))
        {
            return Err(error.into());
        }
        self.declare_nested_projection(
            tcx,
            param,
            NestedProjection {
                owner: None,
                ..path
            },
        )?;
        let intermediate = path.first_name(tcx, param);
        let name = projection_name(tcx, &intermediate, path.second);
        let value = projection_name(tcx, &name, item);
        if self
            .generics
            .iter()
            .any(|g| g.split(':').next() == Some(&value))
            || self.nested_projections.contains_key(&normal)
        {
            return Err(error.into());
        }
        ensure_generic_bound(
            &mut self.generics,
            &name,
            &format!("{}<{intermediate}, {value}>", trait_name(tcx, owner)),
        );
        self.nested_traits.insert(owner);
        self.generics.push(format!("{value}: Copy"));
        self.projection_copies.insert(value.clone());
        self.nested_projections.insert(normal, (None, value));
        types
            .nested_projections
            .replace(self.nested_projections.clone());
        Ok(())
    }
}

impl<'tcx> Key<'tcx> {
    pub(crate) fn scalar_fallback(self) -> bool {
        self.args.is_some_and(|args| {
            matches!(args.as_slice(), [input, scalar, tail @ ..]
            if input.as_type().is_some_and(|t| t.is_param(0))
                && scalar.as_type().is_some_and(|t| t.is_numeric() && !wide_int(t))
                && tail.iter().all(|arg| arg.as_const().is_some() && !arg.has_non_region_param()))
        })
    }
}

// A fixed scalar implementation of Step<X> cannot be supplied by a
// single Blood impl for every X. Specialize that parameter (and fixed
// consts) only, leaving the input type in the callee's parameter space.
pub(crate) fn fallback<'tcx>(
    tcx: TyCtxt<'tcx>,
    caller: Key<'tcx>,
    function: &Function<'tcx>,
    target: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<Key<'tcx>> {
    use rustc_infer::infer::TyCtxtInferExt;
    use rustc_infer::traits::Obligation;
    use rustc_middle::traits::ObligationCause;
    use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

    let [input, scalar, tail @ ..] = args.as_slice() else {
        return None;
    };
    let input = input.as_type()?;
    let scalar = scalar.as_type()?;
    if !matches!(input.kind(), ty::Param(_) | ty::Alias(..))
        || !input.has_non_region_param()
        || input.has_escaping_bound_vars()
        || !scalar.is_numeric()
        || wide_int(scalar)
        || tail
            .iter()
            .any(|arg| arg.as_const().is_none() || arg.has_non_region_param())
        || args.len() != tcx.generics_of(target).count()
        || target == caller.id
        || tcx.generics_of(target).parent_count != 0
    {
        return None;
    }
    let identity = ty::GenericArgs::identity_for_item(tcx, target);
    let mut mixed = args.to_vec();
    mixed[0] = identity[0];
    let site = tcx.mk_args(&mixed);
    let clauses = tcx.clauses_of(target).instantiate(tcx, site);
    let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
    let mut linked = false;
    for (clause, _) in clauses.into_iter() {
        let clause = clause.skip_normalization();
        if let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars())
            && bound.def_id().is_local()
            && bound.self_ty() == scalar
            && bound.trait_ref.args.len() == 2
            && bound.trait_ref.args[1].has_non_region_param()
            && (function
                .nested_projections
                .values()
                .any(|(owner, _)| *owner == Some(bound.def_id()))
                || caller.scalar_fallback() && caller.args?.type_at(1) == scalar)
        {
            linked = true;
        }
        let obligation =
            Obligation::new(tcx, ObligationCause::dummy(), tcx.param_env(target), clause);
        if !infcx.predicate_must_hold_modulo_regions(&obligation) {
            return None;
        }
    }
    linked.then_some(Key {
        id: target,
        args: Some(site),
        array_views: 0,
    })
}
