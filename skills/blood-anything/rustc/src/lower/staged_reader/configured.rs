//! Some adapters keep a raw generic source in the state view. The options
//! are cloned before the source is moved into the dependency constructor.
use super::*;

pub(super) struct Transfer {
    pub call: Id,
    pub token: Id,
    pub options: String,
    pub service: String,
}

pub(super) fn transfer<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    call: &'tcx Expr<'tcx>,
    root: Id,
    source: Id,
    reader: Ty<'tcx>,
) -> Option<(Transfer, String)> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let E::MethodCall(_, cloned, [arg], _) = call.kind else {
        return None;
    };
    let E::MethodCall(_, field, [], _) = cloned.kind else {
        return None;
    };
    let E::Field(base, options) = field.kind else {
        return None;
    };
    let options_ty = check.expr_ty(field);
    let config = options_ty.ty_adt_def()?;
    let method = check.type_dependent_def_id(call.hir_id)?;
    let clone = check.type_dependent_def_id(cloned.hir_id)?;
    let resolve = |method, site| {
        let inst = ty::Instance::try_resolve(tcx, env, method, check.node_args(site)).ok()??;
        if let ty::InstanceKind::Item(id) = inst.def {
            Some(id)
        } else {
            None
        }
    };
    let clone_impl = resolve(clone, cloned.hir_id)?;
    if loan_path_local(check, base)? != root
        || loan_path_local(check, arg)? != source
        || !check.expr_ty(arg).is_param(0)
        || !check.expr_adjustments(arg).is_empty()
        || !check.expr_adjustments(cloned).is_empty()
        || !check.expr_adjustments(call).is_empty()
        || !builtin_reborrow(check.expr_adjustments(field))
        || check.expr_ty(cloned) != options_ty
        || !tcx.is_lang_item(clone, crate::LangItem::CloneFn)
        || clone_impl.krate != config.did().krate
        || config.did().is_local()
        || options_ty.has_non_region_param()
        || !options_ty.is_freeze(tcx, env)
        || options_ty.needs_drop(tcx, env)
        || method.krate != config.did().krate
        || method.krate != reader.ty_adt_def()?.did().krate
        || resolve(method, call.hir_id)? != method
        || tcx.trait_of_assoc(method).is_some()
        || !tcx.visibility(method).is_public()
        || track_caller(tcx, method)
        || track_caller(tcx, clone_impl)
        || tcx.generics_of(method).count() != 1
        || tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder()
            .safety()
            .is_unsafe()
    {
        return None;
    }
    let (_, error) = result_parts(tcx, check.expr_ty(call))?;
    if error.has_non_region_param() || types.borrowed(error) {
        return None;
    }
    let config = types.blood(options_ty).ok()?;
    let error = types.blood(error).ok()?;
    let service = format!("BaReader_{}", types.external_name(method));
    let declaration = format!(
        "pub service {service} {{\n    fn duplicate(options: {config}) -> {config} from {{}};\n    fn invoke(move options: {config}, token: u64) -> std.Result<u64, {error}> from {{}};\n}}"
    );
    Some((
        Transfer {
            call: call.hir_id,
            token: source,
            options: ident(options),
            service,
        },
        declaration,
    ))
}

// Keep the Rust helper as a local Blood function. Its sole input is the
// borrowed token, and every observation is a checked dependency operation.
pub(super) fn projection<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, target, hir::Mutability::Not) = *input.kind() else {
        return None;
    };
    let ty::Adt(dep, args) = *target.kind() else {
        return None;
    };
    let method = body.value.hir_id.owner.def_id.to_def_id();
    if dep.did().is_local()
        || !dep.is_struct()
        || args.len() != 1
        || !args.types().next()?.is_param(0)
        || tcx.def_kind(method) != DefKind::AssocFn
        || tcx.trait_of_assoc(method).is_some()
        || tcx.generics_of(method).count() != 1
        || types.borrowed(sig.output())
        || sig.output().has_non_region_param()
    {
        return None;
    }
    let owner = tcx
        .type_of(tcx.impl_of_assoc(method)?)
        .instantiate_identity()
        .skip_normalization();
    let ty::Adt(record, params) = *owner.kind() else {
        return None;
    };
    if args != params {
        return None;
    }
    if !types.is_partial_view(owner)
        || !record.did().is_local()
        || !record.is_struct()
        || !record.all_fields().any(|field| {
            !types.views[&record.did()].fields.contains_key(&field.name)
                && types.option_payload(field.ty(tcx, args).skip_normalization()) == Some(target)
        })
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let mut plan = StagedReader {
        input: "u64".into(),
        projection: Some(method),
        ..Default::default()
    };
    let check = tcx.typeck_body(body.id());
    for site in ceded::sites(tcx, body, root) {
        let call = parent(tcx, site.hir_id)?;
        if site.hir_id.owner != body.value.hir_id.owner
            || !builtin_reborrow(check.expr_adjustments(site))
            || !types.is_copy(check.expr_ty(call))
            || types.borrowed(check.expr_ty(call))
            || !matches!(call.kind, E::MethodCall(_, _, [], _))
        {
            return None;
        }
        let (name, decl) = dependency_call(types, body, site, call, Receiver::Borrow)?;
        if types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return None;
        }
        plan.calls.insert(call.hir_id, (name, Receiver::Borrow));
    }
    (!plan.calls.is_empty()).then_some(plan)
}

// Option<&[u8]>::map(Vec::from) observes only the bytes. A provider returns
// that owned snapshot, including the distinction between absent and empty.
pub(super) fn snapshot<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    site: &'tcx Expr<'tcx>,
    call: &'tcx Expr<'tcx>,
) -> Option<(Id, String, String)> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let map = parent(tcx, call.hir_id)?;
    let E::MethodCall(_, recv, [func], _) = map.kind else {
        return None;
    };
    let ty::FnDef(from, _) = *check.expr_ty(func).kind() else {
        return None;
    };
    let method = check.type_dependent_def_id(map.hir_id)?;
    let ty::Ref(_, slice, hir::Mutability::Not) =
        *types.option_payload(check.expr_ty(call))?.kind()
    else {
        return None;
    };
    let vec = types.option_payload(check.expr_ty(map))?;
    if recv.hir_id != call.hir_id
        || !types.is_option_method(method)
        || tcx.item_name(method).as_str() != "map"
        || !matches!(func.kind, E::Path(_))
        || !tcx.is_diagnostic_item(sym::From, tcx.trait_of_assoc(from)?)
        || !matches!(slice.kind(), ty::Slice(u) if *u == tcx.types.u8)
        || types.vec_element(vec)? != tcx.types.u8
        || !matches!(call.kind, E::MethodCall(_, _, [], _))
    {
        return None;
    }
    let (name, decl) = dependency_call(types, body, site, call, Receiver::CopyBytes)?;
    Some((map.hir_id, name, decl))
}

// The empty reader slot is already handled by normal partial construction.
// Expose only the two dependency primitives in a configuration prelude.
// All arguments and fields, including moving the source, lower normally.
pub(super) struct Initialization {
    start: Id,
    setup: Id,
    create: String,
    update: String,
}

pub(super) fn initialization<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let [source] = sig.inputs() else { return None };
    if !source.is_param(0) {
        return None;
    }
    let (owner, _) = result_parts(tcx, sig.output())?;
    let ty::Adt(record, params) = *owner.kind() else {
        return None;
    };
    if !record.did().is_local()
        || !record.is_struct()
        || !types.is_partial_view(owner)
        || params.len() != 1
        || params[0].as_type()? != *source
        || record.has_dtor(tcx)
        || record.repr().packed()
    {
        return None;
    }
    let view = types.views.get(&record.did())?;
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let [a, b] = block.stmts else {
        return None;
    };
    let StmtKind::Let(local) = a.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind else {
        return None;
    };
    let start = local.init?;
    let E::Call(fun, []) = start.kind else {
        return None;
    };
    let StmtKind::Semi(setup) = b.kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [arg], _) = setup.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(create, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let update = check.type_dependent_def_id(setup.hir_id)?;
    let options = check.expr_ty(start);
    let config = options.ty_adt_def()?;
    let mode = check.expr_ty(arg);
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let mut hidden = record
        .all_fields()
        .filter(|f| !view.fields.contains_key(&f.name));
    let reader = types.option_payload(hidden.next()?.ty(tcx, params).skip_normalization())?;
    let ty::Adt(dep, args) = *reader.kind() else {
        return None;
    };
    if hidden.next().is_some()
        || dep.did().is_local()
        || !dep.is_struct()
        || args != params
        || config.did().krate != dep.did().krate
        || config.has_dtor(tcx)
        || !record
            .all_fields()
            .any(|f| f.ty(tcx, params).skip_normalization() == options)
        || !record
            .all_fields()
            .any(|f| types.option_payload(f.ty(tcx, params).skip_normalization()) == Some(*source))
        || !matches!(fun.kind, E::Path(_))
        || loan_path_local(check, receiver)? != key
        || check.expr_ty(receiver) != options
        || !matches!(check.expr_ty_adjusted(receiver).kind(),ty::Ref(_,t,hir::Mutability::Mut) if *t == options)
        || !builtin_reborrow(check.expr_adjustments(receiver))
        || !check.expr_ty(setup).is_unit()
        || !check.expr_adjustments(arg).is_empty()
        || !check.expr_adjustments(start).is_empty()
        || options.has_non_region_param()
        || types.borrowed(options)
        || !options.is_freeze(tcx, env)
        || options.needs_drop(tcx, env)
        || !matches!(arg.kind, E::Path(_))
        || !types.is_copy(mode)
        || types.borrowed(mode)
        || mode.has_non_region_param()
        || mode.ty_adt_def()?.did().krate != dep.did().krate
    {
        return None;
    }
    for id in [create, update] {
        if id.krate != dep.did().krate
            || tcx.def_kind(id) != DefKind::AssocFn
            || tcx.trait_of_assoc(id).is_some()
            || !tcx.visibility(id).is_public()
            || track_caller(tcx, id)
            || tcx.generics_of(id).count() != 0
            || tcx
                .type_of(tcx.impl_of_assoc(id)?)
                .instantiate_identity()
                .skip_normalization()
                != options
            || tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_normalization()
                .skip_binder()
                .safety()
                .is_unsafe()
            || !matches!(ty::Instance::try_resolve(tcx,env,id,ty::GenericArgs::empty()).ok()??.def,
                ty::InstanceKind::Item(resolved) if resolved == id)
        {
            return None;
        }
    }
    let create = format!("BaReader_{}", types.external_name(create));
    let update = format!("BaReader_{}", types.external_name(update));
    let options = types.blood(options).ok()?;
    let mode = types.blood(mode).ok()?;
    for (name, signature) in [
        (&create, format!("() -> {options}")),
        (
            &update,
            format!("(mut options: {options}, mode: {mode}) -> ()"),
        ),
    ] {
        let decl = format!("pub service {name} {{\n    fn invoke{signature} from {{}};\n}}");
        if types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return None;
        }
    }
    Some(StagedReader {
        input: types.blood(*source).ok()?,
        initialization: Some(Initialization {
            start: start.hir_id,
            setup: setup.hir_id,
            create,
            update,
        }),
        ..Default::default()
    })
}

impl Initialization {
    pub(super) fn expr<'tcx>(
        &self,
        lower: &mut Lower<'_, 'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        if self.start == expr.hir_id {
            lower.effects.needs.insert(self.create.clone());
            return Some(Ok(format!("{}.invoke()", self.create)));
        }
        if self.setup == expr.hir_id
            && let E::MethodCall(_, receiver, [mode], _) = expr.kind
        {
            lower.effects.needs.insert(self.update.clone());
            let options = lower.local_name(lower.expr_local(receiver)?);
            return Some(
                lower
                    .expr(mode)
                    .map(|m| format!("{}.invoke(mut {options}, {m})", self.update)),
            );
        }
        None
    }
}
