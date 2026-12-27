// A generic container need not lend its own storage: AsMut may run user code
// or select another place. In Blood a trait operation also loses write access
// to its result. Bind the container to Rust's standard Vec<E> implementation
// while keeping E generic, and lower the body with that same substitution.
use super::*;
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_span::sym;

pub struct FieldSlice<'tcx> {
    pub args: ty::GenericArgsRef<'tcx>,
    pub container: usize,
    pub element: Ty<'tcx>,
    pub result: ViewResult,
    pub borrow: hir::HirId,
}

pub enum ViewResult {
    Slice,
    Holder(hir::HirId),
    Fallible { holders: Vec<hir::HirId> },
    Indexed(hir::HirId),
}

impl<'tcx> FieldSlice<'tcx> {
    pub fn fallible(&self) -> bool {
        matches!(self.result, ViewResult::Fallible { .. })
    }

    pub fn nested_holder(&self, site: hir::HirId) -> bool {
        matches!(&self.result, ViewResult::Fallible { holders } if holders.contains(&site))
    }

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
        let element = match self.element.kind() {
            ty::Param(param) => args.get(param.index as usize)?.as_type()?,
            // A concrete call to a generic view needs the projected
            // element for its own arguments before selecting an instance.
            _ if args == self.args => self.element,
            ty::Alias(..) if !args.has_non_region_param() => types
                .tcx
                .try_normalize_erasing_regions(
                    ty::TypingEnv::fully_monomorphized(),
                    ty::EarlyBinder::bind(types.tcx, self.element).instantiate(types.tcx, args),
                )
                .ok()?,
            _ => return None,
        };
        (params.type_at(0) == element).then_some(element)
    }

    pub fn output_type(&self, types: &Types<'tcx>, output: Ty<'tcx>) -> Code {
        if self.fallible()
            && let Some((value, error)) = result_parts(types.tcx, output)
        {
            return Ok(format!(
                "std.Result<{}, {}>",
                self.output_type(types, value)?,
                types.blood(error)?
            ));
        }
        if self.constructor().is_none() && !self.fallible() {
            return types.blood(output);
        }
        let ty::Adt(def, args) = *output.kind() else {
            return Err("expected slice holder".into());
        };
        let params = args
            .types()
            .map(|ty| types.blood(ty))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{}<{}>", types.name(def.did())?, params.join(", ")))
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

// Follow an immutable local binding to its initializer and check that
// all exits before the tail are empty or carry only an owned error.
fn local_slice_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    base: &'tcx hir::Expr<'tcx>,
    fallible: bool,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    use hir::intravisit::Visitor;
    struct Exits<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        fallible: bool,
        other: bool,
    }
    impl<'tcx> Visitor<'tcx> for Exits<'_, 'tcx> {
        fn visit_expr(&mut self, e: &'tcx hir::Expr<'tcx>) {
            match e.kind {
                E::Ret(Some(value)) if self.fallible => {
                    if let E::Call(fun, [error]) = value.kind
                        && let ty::FnDef(ctor, _) = *self.check.expr_ty(fun).kind()
                        && matches!(self.tcx.def_kind(ctor), DefKind::Ctor(..))
                        && self
                            .tcx
                            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultErr)
                    {
                        self.visit_expr(error);
                    } else {
                        self.other = true;
                    }
                }
                E::Ret(Some(value)) => self.other |= !loan_option_none(self.tcx, self.check, value),
                E::Match(head, _, hir::MatchSource::TryDesugar(_)) => {
                    // The ordinary Option ? path returns only None.
                    let E::Call(_, [operand]) = head.kind else {
                        self.other = true;
                        return;
                    };
                    self.other |= !self.check.expr_ty(operand).ty_adt_def().is_some_and(|def| {
                        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    });
                    self.visit_expr(operand);
                }
                _ => hir::intravisit::walk_expr(self, e),
            }
        }
    }
    let local = loan_path_local(check, base)?;
    let mut exits = Exits {
        tcx,
        check,
        fallible,
        other: false,
    };
    exits.visit_block(block);
    if exits.other {
        return None;
    }
    block.stmts.iter().find_map(|stmt| {
        let hir::StmtKind::Let(binding) = stmt.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = binding.pat.kind else {
            return None;
        };
        let init = binding.init?;
        (local == key
            && check.expr_ty(init) == check.expr_ty(base)
            && check.expr_ty(base).peel_refs().is_slice())
        .then_some(init)
    })
}

fn optional_slice_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let E::Call(fun, [arg]) = block.expr?.kind else {
        return None;
    };
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) {
        return None;
    }
    let base = range_source(tcx, check, arg)?;
    local_slice_source(tcx, check, block, base, false)
}

fn range_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    arg: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let E::AddrOf(hir::BorrowKind::Ref, _, place) = arg.kind else {
        return None;
    };
    let E::Index(base, range, _) = place.kind else {
        return None;
    };
    let def = check.expr_ty(range).ty_adt_def()?;
    if ![
        crate::LangItem::Range,
        crate::LangItem::RangeTo,
        crate::LangItem::RangeFrom,
    ]
    .iter()
    .any(|&item| tcx.is_lang_item(def.did(), item))
    {
        return None;
    }
    Some(base)
}

// Every segment must be a direct field, including nested wrappers.
// An overloaded dereference may run code or redirect to other storage.
fn field_of<'tcx>(
    check: &TypeckResults<'tcx>,
    mut place: &'tcx hir::Expr<'tcx>,
    root: hir::HirId,
) -> bool {
    while let hir::ExprKind::Field(parent, _) = place.kind {
        if !check
            .expr_adjustments(parent)
            .iter()
            .all(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
            || !check
                .expr_ty(parent)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| def.is_struct() && def.did().is_local())
        {
            return false;
        }
        place = parent;
    }
    loan_path_local(check, place) == Some(root)
}

// Follow the unique loan through Ok(Outer { inner: Inner { ... } }).
// Every layer holds the same mutable slice parameter. Metadata and
// errors must be owned Copy values, independent of the loan.
fn fallible_holder<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    value: Ty<'tcx>,
    error: Ty<'tcx>,
) -> Option<(Ty<'tcx>, &'tcx hir::Expr<'tcx>, ViewResult)> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let owned = |ty| {
        !types.borrowed(ty)
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
    };
    let ty::Adt(_, args) = *value.kind() else {
        return None;
    };
    let view = args.types().next()?;
    if !crate::types::mutable_slice(view) || !owned(error) {
        return None;
    }
    let E::Call(fun, [arg]) = block.expr?.kind else {
        return None;
    };
    let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    if !matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
        || !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::ResultOk)
    {
        return None;
    }
    let mut holders = Vec::new();
    let mut current = arg;
    while let E::Struct(_, fields, hir::StructTailExpr::None) = current.kind {
        let ty::Adt(def, args) = *check.expr_ty(current).kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || def.has_dtor(tcx)
            || args.types().count() != args.len()
            || !crate::types::mutable_slice(args.types().next()?)
            || !args.types().skip(1).all(owned)
        {
            return None;
        }
        let mut payload = None;
        for field in fields {
            let ty = check.expr_ty_adjusted(field.expr);
            if types.borrowed(ty) {
                if payload.replace(field.expr).is_some() {
                    return None;
                }
            } else if !owned(ty) {
                return None;
            }
        }
        holders.push(current.hir_id);
        current = payload?;
    }
    if holders.is_empty() || !crate::types::mutable_slice(check.expr_ty(current)) {
        return None;
    }
    let init = local_slice_source(tcx, check, block, current, true)?;
    Some((view, init, ViewResult::Fallible { holders }))
}

// Recheck the bounds after replacing the container. A user-defined
// restriction on B, or a different Deref::Target, may exclude Vec<E>.
fn valid_substitution<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, args: ty::GenericArgsRef<'tcx>) -> bool {
    use rustc_infer::infer::TyCtxtInferExt;
    use rustc_infer::traits::Obligation;
    use rustc_middle::traits::ObligationCause;
    use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

    let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
    let env = tcx.param_env(id);
    env.caller_bounds().all(|clause| {
        if clause.as_trait_clause().is_none() && clause.as_projection_clause().is_none() {
            return false;
        }
        let bound = ty::EarlyBinder::bind(tcx, clause)
            .instantiate(tcx, args)
            .skip_normalization();
        let obligation = Obligation::new(tcx, ObligationCause::dummy(), env, bound.as_predicate());
        infcx.predicate_must_hold_modulo_regions(&obligation)
    })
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
    let tail = block.expr?;
    let check = tcx.typeck_body(body.id());
    let range = range_source(tcx, check, tail);
    // Metadata can be computed before the borrow. Keep its evaluation
    // in the ordinary statements path, with no competing live lender.
    let metadata = |stmt: &hir::Stmt<'tcx>| {
        let hir::StmtKind::Let(local) = stmt.kind else {
            return false;
        };
        let Some(value) = local.init else {
            return false;
        };
        local.els.is_none()
            && ((range.is_some() && check.expr_ty(value).is_usize())
                || matches!(value.kind, E::MethodCall(_, base, [], _)
                    if loan_path_local(check, base) == Some(binding)))
            && types.cloneable_data(check.expr_ty(value))
            && tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(tcx, id),
                check.expr_ty(value),
            )
    };
    let (view, expr, result) = match *sig.output().kind() {
        _ if let Some((value, error)) = result_parts(tcx, sig.output()) => {
            fallible_holder(types, id, check, block, value, error)?
        }
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && args.type_at(0).peel_refs().is_slice() =>
        {
            (
                args.type_at(0),
                optional_slice_source(tcx, check, block)?,
                ViewResult::Slice,
            )
        }
        _ if !block.stmts.iter().all(metadata) => return None,
        ty::Ref(..) => {
            use hir::intravisit::Visitor;
            let mut exits = HasReturn { found: false };
            exits.visit_block(block);
            if exits.found {
                return None;
            }
            (sig.output(), range.unwrap_or(tail), ViewResult::Slice)
        }
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && crate::types::mutable_unit(args.type_at(0)) =>
        {
            let source = lookup_source(tcx, check, tail)?;
            (args.type_at(0), source, ViewResult::Indexed(binding))
        }
        ty::Adt(def, args)
            if def.is_struct() && def.did().is_local() && !def.has_dtor(tcx) && args.len() == 1 =>
        {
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
                } else if !(matches!(value.kind, E::Field(base, _) if loan_path_local(check, base) == Some(binding))
                    || loan_path_local(check, value).is_some()
                    || loan_option_none(tcx, check, value))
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
    let target = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, id),
            ty::Unnormalized::new_wip(target),
        )
        .ok()?;
    let (element, target) = match result {
        ViewResult::Indexed(_) => (target, Ty::new_slice(tcx, target)),
        _ if let ty::Slice(element) = *target.kind() => (element, target),
        _ => return None,
    };
    if out_region != region || mode != out_mode {
        return None;
    }
    let receiver = match expr.kind {
        E::MethodCall(_, receiver, [], _) => {
            let tr = tcx.trait_of_assoc(check.type_dependent_def_id(expr.hir_id)?)?;
            let expected = if mode == hir::Mutability::Mut {
                sym::AsMut
            } else {
                sym::AsRef
            };
            if !tcx.is_diagnostic_item(expected, tr) || check.expr_ty(expr).peel_refs() != target {
                return None;
            }
            receiver
        }
        // Keep the shared Deref witness ABI. Exclusive indexing needs a
        // concrete lender, with the built-in range on its slice target.
        E::Field(..)
            if range.is_some()
                && mode == hir::Mutability::Mut
                && check.expr_ty_adjusted(expr).peel_refs() == target =>
        {
            expr
        }
        _ => return None,
    };
    if !matches!(receiver.kind, E::Field(..)) || !field_of(check, receiver, binding) {
        return None;
    }
    let ty::Param(container) = *check.expr_ty(receiver).kind() else {
        return None;
    };
    let index = container.index as usize;
    let element_param = match element.kind() {
        ty::Param(param) => *param,
        ty::Alias(_, alias)
            if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
                && alias.args.len() == 1
                && let ty::Param(p) = *alias.args.type_at(0).kind() =>
        {
            // Concrete shared holders already use the snapshot ABI.
            if key.args.is_some()
                && mode == hir::Mutability::Not
                && matches!(result, ViewResult::Holder(_))
            {
                return None;
            }
            p
        }
        _ => return None,
    };
    // Do not erase a deref chain. A Vec may borrow itself directly, or
    // dereference once to its own slice for the slice's AsRef/AsMut.
    let standard_receiver = match check.expr_adjustments(receiver) {
        [borrow] => matches!(borrow.kind, Adjust::Borrow(_)),
        [deref, borrow] => {
            matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                && deref.target == target
                && matches!(borrow.kind, Adjust::Borrow(_))
        }
        _ => false,
    };
    if !owner_args.types().any(|ty| ty == check.expr_ty(receiver))
        || element_param == container
        || !standard_receiver
    {
        return None;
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
        if !valid_substitution(tcx, id, args) {
            return None;
        }
    }
    let element = if key.args.is_some() && element.has_aliases() {
        tcx.try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, id),
            ty::EarlyBinder::bind(tcx, element).instantiate(tcx, args),
        )
        .ok()?
    } else {
        element
    };
    let view = FieldSlice {
        args,
        container: index,
        element,
        result,
        borrow: expr.hir_id,
    };
    view.element(types, args)?;
    Some(view)
}
