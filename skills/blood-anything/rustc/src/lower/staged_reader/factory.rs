//! Construct the full adapter. The provider consumes a raw source token and
//! returns a fresh configured source token. No reader exists at this point.
use super::*;

pub(super) struct Factory {
    pub output: String,
    create: Option<(Id, String)>,
    finish: Option<(Id, Id, String, Vec<(String, Id)>)>,
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let owner = sig.output();
    let ty::Adt(record, params) = *owner.kind() else {
        return None;
    };
    let [source, rest @ ..] = sig.inputs() else {
        return None;
    };
    let id = body.value.hir_id.owner.def_id.to_def_id();
    if !source.is_param(0)
        || params.len() != 1
        || params[0].as_type()? != *source
        || !record.did().is_local()
        || !record.is_struct()
        || record.has_dtor(tcx)
        || record.repr().packed()
        || !types.is_partial_view(owner)
        || tcx.def_kind(id) != DefKind::AssocFn
        || tcx.trait_of_assoc(id).is_some()
        || tcx.generics_of(id).count() != 1
        || track_caller(tcx, id)
        || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
        || tcx
            .type_of(tcx.impl_of_assoc(id)?)
            .instantiate_identity()
            .skip_normalization()
            != owner
    {
        return None;
    }
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    if result_exits(body.value)
        .iter()
        .any(|&site| site != tail.hir_id && site != body.value.hir_id)
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let PatKind::Binding(hir::BindingMode::NONE, raw, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let uses = ceded::sites(tcx, body, raw);
    let [input] = uses.as_slice() else {
        return None;
    };
    if ceded::captured(tcx, input.hir_id, raw) || !check.expr_adjustments(input).is_empty() {
        return None;
    }
    let mut plan = StagedReader::new("u64".into());
    let output = format!("BaStaged_{}", types.external_name(record.did()));
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    // A one-argument delegating constructor must call the proven two-argument
    // initializer directly. Its second argument is lowered as ordinary Rust.
    if rest.is_empty() {
        let E::Call(fun, [arg, options]) = tail.kind else {
            return None;
        };
        let ty::FnDef(callee, inst) = *check.expr_ty(fun).kind() else {
            return None;
        };
        if !block.stmts.is_empty()
            || !matches!(fun.kind, E::Path(_))
            || arg.hir_id != input.hir_id
            || !check.expr_adjustments(tail).is_empty()
            || !check.expr_adjustments(options).is_empty()
            || !matches!(ty::Instance::try_resolve(tcx, env, callee, inst.skip_binder()).ok()??.def,
                ty::InstanceKind::Item(target) if target == callee)
        {
            return None;
        }
        let inner = tcx.hir_maybe_body_owned_by(callee.as_local()?)?;
        let signature = normalized_signature(tcx, Key::original(callee)).ok()?;
        if signature.inputs().len() != 2
            || signature.output() != owner
            || signature.inputs()[1] != check.expr_ty(options)
            || prove(types, inner, signature)?.factory?.output != output
        {
            return None;
        }
        plan.whole.insert(arg.hir_id);
        plan.factory = Some(Factory {
            output,
            create: None,
            finish: None,
        });
        return Some(plan);
    }
    let [settings] = rest else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, settings_id, _, None) = body.params[1].pat.kind
    else {
        return None;
    };
    let view = types.views.get(&record.did())?;
    let mut hidden = Vec::new();
    for field in record.all_fields() {
        let t = field.ty(tcx, params).skip_normalization();
        if view.fields.contains_key(&field.name) {
            if types.borrowed(t)
                || t.has_non_region_param()
                || types.is_partial_view(t)
                || types.has_observable_drop(t, env)
                || types.blood(t).is_err()
            {
                return None;
            }
        } else {
            let item = types.option_payload(t)?;
            let ty::Adt(dep, args) = *item.kind() else {
                return None;
            };
            if args != params || dep.did().is_local() || !dep.is_struct() {
                return None;
            }
            hidden.push(item);
        }
    }
    let [decoder, reader] = *hidden.as_slice() else {
        return None;
    };
    let dep = decoder.ty_adt_def()?.did().krate;
    if reader == decoder || reader.ty_adt_def()?.did().krate != dep {
        return None;
    }
    let [prelude @ .., start, setup] = block.stmts else {
        return None;
    };
    for stmt in prelude {
        let StmtKind::Let(local) = stmt.kind else {
            return None;
        };
        if local.els.is_some()
            || !check.expr_ty(local.init?).is_integral()
            || !matches!(
                local.pat.kind,
                PatKind::Binding(hir::BindingMode::NONE, _, _, None)
            )
        {
            return None;
        }
    }
    let StmtKind::Let(local) = start.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, slot, _, None) = local.pat.kind else {
        return None;
    };
    let init = local.init?;
    let E::Call(fun, [raw_arg, config]) = init.kind else {
        return None;
    };
    let ty::FnDef(create, args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let ty::Adt(config_def, config_args) = *check.expr_ty(config).kind() else {
        return None;
    };
    let StmtKind::Semi(update) = setup.kind else {
        return None;
    };
    let E::MethodCall(_, recv, [setting], _) = update.kind else {
        return None;
    };
    if local.els.is_some()
        || raw_arg.hir_id != input.hir_id
        || !matches!(fun.kind, E::Path(_))
        || !matches!(config.kind, E::Struct(_, _, hir::StructTailExpr::None))
        || config_def.did().krate != dep
        || !config_def.is_struct()
        || !config_args.is_empty()
        || !config_def
            .all_fields()
            .all(|f| f.ty(tcx, config_args).skip_normalization().is_integral())
        || !types.is_copy(check.expr_ty(config))
        || !check.expr_adjustments(config).is_empty()
        || !check.expr_adjustments(init).is_empty()
        || check.expr_ty(init) != decoder
        || args.skip_binder() != params
        || create.krate != dep
        || tcx.def_kind(create) != DefKind::AssocFn
        || tcx.trait_of_assoc(create).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(create)?)
            .instantiate_identity()
            .skip_normalization()
            != decoder
        || !tcx.visibility(create).is_public()
        || track_caller(tcx, create)
        || tcx.fn_sig(create).skip_binder().safety().is_unsafe()
        || !matches!(ty::Instance::try_resolve(tcx, env, create, args.skip_binder()).ok()??.def,
            ty::InstanceKind::Item(target) if target == create)
        || loan_path_local(check, recv)? != slot
        || !builtin_reborrow(check.expr_adjustments(recv))
        || !matches!(check.expr_ty_adjusted(recv).kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == decoder)
        || !check.expr_ty(update).is_unit()
        || !check.expr_ty(setting).is_bool()
        || !matches!(setting.kind, E::Lit(_))
        || !check.expr_adjustments(setting).is_empty()
        || ceded::sites(tcx, body, slot).len() != 2
    {
        return None;
    }
    let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
        return None;
    };
    let mut visible = Vec::new();
    let mut moved = false;
    for field in fields {
        let expr = field.expr;
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        if view.fields.contains_key(&field.ident.name) {
            if !matches!(expr.kind, E::Path(_)) {
                return None;
            }
            if loan_path_local(check, expr) == Some(settings_id) && check.expr_ty(expr) == *settings
            {
                moved = true;
            } else if !types.is_copy(check.expr_ty(expr)) {
                return None;
            }
            visible.push((ident(field.ident), expr.hir_id));
        } else if types.option_payload(check.expr_ty(expr))? == decoder {
            let E::Call(some, [token]) = expr.kind else {
                return None;
            };
            let ty::FnDef(ctor, _) = *check.expr_ty(some).kind() else {
                return None;
            };
            if !matches!(some.kind, E::Path(_))
                || !matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
                || !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
                || loan_path_local(check, token)? != slot
                || !check.expr_adjustments(token).is_empty()
            {
                return None;
            }
        } else if !crate::program::loan_option_none(tcx, check, expr) {
            return None;
        }
    }
    if !moved || check.expr_ty(tail) != owner || !check.expr_adjustments(tail).is_empty() {
        return None;
    }
    let (setter, setter_decl) = dependency_call(types, body, recv, update, Receiver::Borrow)?;
    let service = format!("BaReader_{}", types.external_name(create));
    let config = types.blood(check.expr_ty(config)).ok()?;
    let state = types.partial_view_type(owner).ok()?;
    for (name, decl) in [
        (
            output.clone(),
            format!(
                "pub struct {output} {{ state: {state}, source: Option<u64>, reader: Option<u64> }}"
            ),
        ),
        (
            service.clone(),
            format!(
                "pub service {service} {{\n    fn invoke(move raw: u64, config: {config}) -> u64 from {{}};\n}}"
            ),
        ),
        (setter.clone(), setter_decl),
    ] {
        if types
            .witness_declarations
            .borrow_mut()
            .entry(name)
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return None;
        }
    }
    plan.steps
        .insert(start.hir_id, Step::Create(slot, init.hir_id));
    plan.calls.insert(update.hir_id, (setter, Receiver::Borrow));
    plan.factory = Some(Factory {
        output,
        create: Some((init.hir_id, service)),
        finish: Some((tail.hir_id, slot, state, visible)),
    });
    Some(plan)
}

impl Factory {
    pub(super) fn expr<'tcx>(
        &self,
        lower: &mut Lower<'_, 'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        if let Some((id, service)) = &self.create
            && *id == expr.hir_id
            && let E::Call(_, [_, config]) = expr.kind
        {
            lower.effects.needs.insert(service.clone());
            let raw = &lower.program.functions[&lower.key].params[0].0;
            return Some(
                lower
                    .expr(config)
                    .map(|config| format!("{service}.invoke(move {raw}, {config})")),
            );
        }
        let (tail, slot, state, fields) = self.finish.as_ref()?;
        if *tail != expr.hir_id {
            return None;
        }
        Some((|| {
            let token = lower.local_name(*slot);
            let mut values = Vec::new();
            for (name, field) in fields {
                let value = lower.expr(lower.tcx.hir_expect_expr(*field))?;
                values.push(format!("{name}: {value}"));
            }
            Ok(format!(
                "{} {{ state: {state} {{ {} }}, source: .Some({token}), reader: .None }}",
                self.output,
                values.join(", ")
            ))
        })())
    }
}
