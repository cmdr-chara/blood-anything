// A generic container need not lend its own storage: AsMut may run user code
// or select another place. In Blood a trait operation also loses write access
// to its result. Bind the container to Rust's standard Vec<E> implementation
// while keeping E generic, and lower the body with that same substitution.
use super::*;
use rustc_span::sym;

pub struct FieldSlice<'tcx> {
    pub args: ty::GenericArgsRef<'tcx>,
    pub container: usize,
    pub result: ViewResult,
    pub borrow: hir::HirId,
}

pub enum ViewResult {
    Slice,
    Holder(hir::HirId),
    Indexed(hir::HirId),
}

impl<'tcx> FieldSlice<'tcx> {
    pub fn constructor(&self) -> Option<hir::HirId> {
        match self.result {
            ViewResult::Holder(site) => Some(site),
            _ => None,
        }
    }

    pub fn element(&self, types: &Types<'tcx>, args: ty::GenericArgsRef<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, params) = *args.get(self.container)?.as_type()?.kind() else {
            return None;
        };
        if !types.tcx.is_diagnostic_item(sym::Vec, def.did()) || !types.global_allocator(params) {
            return None;
        }
        // The receiver and element are the only two type parameters.
        let element = args.get(1 - self.container)?.as_type()?;
        (params.type_at(0) == element).then_some(element)
    }

    pub fn output_type(&self, types: &Types<'tcx>, output: Ty<'tcx>) -> Code {
        if self.constructor().is_none() {
            return types.blood(output);
        }
        let ty::Adt(def, args) = *output.kind() else {
            return Err("expected slice holder".into());
        };
        Ok(format!(
            "{}<{}>",
            types.name(def.did())?,
            types.blood(args.type_at(0))?
        ))
    }
}

// The match discriminant can compute the index and have effects. Keep it
// in ordinary match lowering. Only the successful arm lends an element.
fn lookup_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    tail: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let lookup = if let E::Match(head, arms, hir::MatchSource::Normal) = tail.kind {
        let ty::Adt(option, args) = *check.expr_ty(head).kind() else {
            return None;
        };
        if !tcx.is_lang_item(option.did(), crate::LangItem::Option)
            || !args.type_at(0).is_usize()
            || arms.len() != 2
            || arms.iter().any(|arm| arm.guard.is_some())
        {
            return None;
        }
        let absent = arms
            .iter()
            .position(|arm| loan_option_none(tcx, check, arm.body))?;
        arms[1 - absent].body
    } else {
        tail
    };
    let E::MethodCall(_, source, [index], _) = lookup.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(lookup.hir_id)?;
    (inherent_slice_method(tcx, method, &["get_mut"]) && check.expr_ty(index).is_usize())
        .then_some(source)
}

pub(super) fn prove<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let id = key.id;
    if !id.is_local() || tcx.generics_of(id).count() != 2 || tcx.trait_of_assoc(id).is_some() {
        return None;
    }
    let sig = tcx
        .fn_sig(id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let [input, rest @ ..] = sig.inputs() else {
        return None;
    };
    if !rest.iter().all(|ty| ty.is_integral()) {
        return None;
    }
    let ty::Ref(region, owner, mode) = *input.kind() else {
        return None;
    };
    let ty::Adt(owner_def, owner_args) = *owner.kind() else {
        return None;
    };
    if !owner_def.is_struct() || !owner_def.did().is_local() || owner_def.has_dtor(tcx) {
        return None;
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let PatKind::Binding(_, binding, _, None) = body.params.first()?.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    let tail = block.expr?;
    let check = tcx.typeck_body(body.id());
    let (view, expr, result) = match *sig.output().kind() {
        ty::Ref(..) => (sig.output(), tail, ViewResult::Slice),
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && crate::types::mutable_unit(args.type_at(0)) =>
        {
            let source = lookup_source(tcx, check, tail)?;
            (args.type_at(0), source, ViewResult::Indexed(binding))
        }
        ty::Adt(def, args) if def == owner_def && args.len() == 1 => {
            let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
                return None;
            };
            let mut payload = None;
            for field in def.all_fields() {
                let value = fields.iter().find(|f| f.ident.name == field.name)?.expr;
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                if matches!(ty.kind(), ty::Param(_)) {
                    if payload.is_some() {
                        return None;
                    }
                    payload = Some(value);
                } else if !matches!(value.kind, E::Field(base, _) if loan_path_local(check, base) == Some(binding))
                    || ty.has_non_region_param()
                    || !types.cloneable_data(ty)
                    || !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
                {
                    return None;
                }
            }
            (
                args[0].as_type()?,
                payload?,
                ViewResult::Holder(tail.hir_id),
            )
        }
        _ => return None,
    };
    let ty::Ref(out_region, target, out_mode) = *view.kind() else {
        return None;
    };
    let (element, target) = match result {
        ViewResult::Indexed(_) => (target, Ty::new_slice(tcx, target)),
        _ if let ty::Slice(element) = *target.kind() => (element, target),
        _ => return None,
    };
    if out_region != region || mode != out_mode || !matches!(element.kind(), ty::Param(_)) {
        return None;
    }
    let E::MethodCall(_, receiver, [], _) = expr.kind else {
        return None;
    };
    let E::Field(base, _) = receiver.kind else {
        return None;
    };
    let ty::Param(container) = *check.expr_ty(receiver).kind() else {
        return None;
    };
    if owner_args.len() != 1
        || owner_args[0].as_type()? != check.expr_ty(receiver)
        || element == check.expr_ty(receiver)
        || check.expr_ty_adjusted(receiver).peel_refs() != check.expr_ty(receiver)
    {
        return None;
    }
    let tr = tcx.trait_of_assoc(check.type_dependent_def_id(expr.hir_id)?)?;
    let expected = if mode == hir::Mutability::Mut {
        sym::AsMut
    } else {
        sym::AsRef
    };
    if !tcx.is_diagnostic_item(expected, tr)
        || loan_path_local(check, base) != Some(binding)
        || check.expr_ty(base).peel_refs() != check.expr_ty_adjusted(base).peel_refs()
        || check.expr_ty(expr).peel_refs() != target
    {
        return None;
    }
    let index = container.index as usize;
    // The partial instantiation must satisfy *every* Rust obligation.
    // Vec<T> implements AsRef<[T]> and AsMut<[T]> for all sized T.
    for clause in tcx.param_env(id).caller_bounds() {
        let bound = clause.as_trait_clause()?.skip_binder();
        if tcx.is_lang_item(bound.def_id(), crate::LangItem::Sized) {
            continue;
        }
        if bound.def_id() != tr
            || bound.self_ty() != check.expr_ty(receiver)
            || bound.trait_ref.args.type_at(1) != target
        {
            return None;
        }
    }
    let mut args = key
        .args
        .unwrap_or_else(|| ty::GenericArgs::identity_for_item(tcx, id));
    if key.args.is_none() {
        let vec_id = tcx.get_diagnostic_item(sym::Vec)?;
        let allocator = tcx.generics_of(vec_id).param_at(1, tcx);
        let global = tcx
            .type_of(allocator.def_id)
            .instantiate_identity()
            .skip_normalization();
        let vector_args = tcx.mk_args(&[element.into(), global.into()]);
        let mut substituted = args.to_vec();
        substituted[index] = Ty::new_adt(tcx, tcx.adt_def(vec_id), vector_args).into();
        args = tcx.mk_args(&substituted);
    }
    let view = FieldSlice {
        args,
        container: index,
        result,
        borrow: expr.hir_id,
    };
    view.element(types, args)?;
    Some(view)
}
