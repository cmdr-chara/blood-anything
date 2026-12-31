//! The host consumes the input token on both exits. Only the successful
//! dependency constructor yields a new token for the local record.
use super::*;

pub(super) struct Factory {
    pub output: String,
    create: Id,
    service: String,
    record: Id,
    slot: Id,
    state: String,
    visible: Vec<(String, Id)>,
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<OptionalReader> {
    let tcx = types.tcx;
    let [source] = sig.inputs() else { return None };
    if !source.is_param(0) {
        return None;
    }
    let (owner, error) = result_parts(tcx, sig.output())?;
    let ty::Adt(record, params) = *owner.kind() else {
        return None;
    };
    let id = body.value.hir_id.owner.def_id.to_def_id();
    if params.len() != 1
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
    let [start] = block.stmts else { return None };
    let StmtKind::Let(local) = start.kind else {
        return None;
    };
    let PatKind::Binding(BindingMode::NONE, raw, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let PatKind::Binding(BindingMode::NONE, slot, _, None) = local.pat.kind else {
        return None;
    };
    let init = local.init?;
    let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind else {
        return None;
    };
    let E::Call(_, [mapped]) = head.kind else {
        return None;
    };
    let E::MethodCall(_, call, [mapper], _) = mapped.kind else {
        return None;
    };
    let E::Call(fun, [arg]) = call.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(create, args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let (decoder, dep_error) = result_parts(tcx, check.expr_ty(call))?;
    let method = check.type_dependent_def_id(mapped.hir_id)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    if local.els.is_some()
        || !reader(tcx, decoder)
        || !dependency(tcx, dep_error.ty_adt_def()?.did(), "tiff::TiffError")
        || check.expr_ty(init) != decoder
        || check.node_type(slot) != decoder
        || result_parts(tcx, check.expr_ty(mapped))? != (decoder, error)
        || tcx.trait_of_assoc(method).is_some()
        || tcx.item_name(method).as_str() != "map_err"
        || method.krate != check.expr_ty(call).ty_adt_def()?.did().krate
        || !matches!(mapper.kind, E::Path(_))
        || !matches!(check.expr_ty(mapper).kind(),ty::FnDef(mapper,_) if mapper.is_local())
        || !matches!(fun.kind, E::Path(_))
        || loan_path_local(check, arg)? != raw
        || [arg, call, mapped, init, mapper]
            .iter()
            .any(|e| !check.expr_adjustments(e).is_empty())
        || [slot, raw]
            .iter()
            .any(|&key| ceded::sites(tcx, body, key).len() != 1)
        || args.skip_binder() != params
        || create.krate != decoder.ty_adt_def()?.did().krate
        || tcx.def_kind(create) != DefKind::AssocFn
        || tcx.item_name(create).as_str() != "new"
        || tcx.trait_of_assoc(create).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(create)?)
            .instantiate(tcx, args.skip_binder())
            .skip_normalization()
            != decoder
        || !tcx.visibility(create).is_public()
        || track_caller(tcx, create)
        || tcx.fn_sig(create).skip_binder().safety().is_unsafe()
        || !matches!(ty::Instance::try_resolve(tcx,env,create,args.skip_binder()).ok()??.def,
          ty::InstanceKind::Item(found) if found==create)
    {
        return None;
    }

    let tail = block.expr?;
    let E::Call(ok, [value]) = tail.kind else {
        return None;
    };
    let E::Struct(_, fields, hir::StructTailExpr::None) = value.kind else {
        return None;
    };
    let ctor = |expr: &Expr<'tcx>, item| {
        matches!(expr.kind, E::Path(_))
            && matches!(*check.expr_ty(expr).kind(),ty::FnDef(id,_) if matches!(tcx.def_kind(id),DefKind::Ctor(..))
                 && tcx.is_lang_item(tcx.parent(id),item))
    };
    if !ctor(ok, crate::LangItem::ResultOk)
        || check.expr_ty(value) != owner
        || !check.expr_adjustments(value).is_empty()
    {
        return None;
    }
    let view = types.views.get(&record.did())?;
    let mut visible = Vec::new();
    let mut stored = false;
    for field in fields {
        let expr = field.expr;
        let t = check.expr_ty(expr);
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        if view.fields.contains_key(&field.ident.name) {
            // No exits between acquiring the decoder and installing it.
            if t.has_non_region_param()
                || types.borrowed(t)
                || types.is_partial_view(t)
                || types.has_observable_drop(t, env)
                || types.blood(t).is_err()
                || !matches!(expr.kind, E::Path(_) | E::Call(..))
                || !result_exits(expr).iter().all(|&id| id == expr.hir_id)
            {
                return None;
            }
            visible.push((ident(field.ident), expr.hir_id));
        } else {
            let E::Call(some, [token]) = expr.kind else {
                return None;
            };
            if stored
                || types.option_payload(t)? != decoder
                || !ctor(some, crate::LangItem::OptionSome)
                || loan_path_local(check, token)? != slot
                || !check.expr_adjustments(token).is_empty()
            {
                return None;
            }
            stored = true;
        }
    }
    if !stored {
        return None;
    }
    let output = format!("BaOptional_{}", types.external_name(record.did()));
    let service = format!("BaReader_{}", types.external_name(create));
    let state = types.partial_view_type(owner).ok()?;
    let fail = types.blood(dep_error).ok()?;
    for (name, decl) in [
        (
            output.clone(),
            format!("pub struct {output} {{ state: {state}, reader: Option<u64> }}"),
        ),
        (
            service.clone(),
            format!(
                "pub service {service} {{\n    fn invoke(move raw: u64) -> std.Result<u64, {fail}> from {{}};\n}}"
            ),
        ),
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
    let mut plan = OptionalReader {
        input: "u64".into(),
        ..Default::default()
    };
    plan.steps.insert(local.hir_id, slot);
    plan.factory = Some(Factory {
        output,
        create: call.hir_id,
        service,
        record: value.hir_id,
        slot,
        state,
        visible,
    });
    Some(plan)
}

impl Factory {
    pub(super) fn expr<'tcx>(
        &self,
        lower: &mut Lower<'_, 'tcx>,
        e: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        if self.create == e.hir_id {
            lower.std_results.insert(e.hir_id);
            lower.effects.needs.insert(self.service.clone());
            let raw = &lower.program.functions[&lower.key].params[0].0;
            return Some(Ok(format!("{}.invoke(move {raw})", self.service)));
        }
        if self.record != e.hir_id {
            return None;
        }
        Some((|| {
            let token = lower.local_name(self.slot);
            let mut fields = Vec::new();
            for (name, expr) in &self.visible {
                let value = lower.expr(lower.tcx.hir_expect_expr(*expr))?;
                fields.push(format!("{name}: {value}"));
            }
            Ok(format!(
                "{} {{ state: {} {{ {} }}, reader: .Some({token}) }}",
                self.output,
                self.state,
                fields.join(", ")
            ))
        })())
    }
}
