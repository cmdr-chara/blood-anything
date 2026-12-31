//! Transfer one opened adapter into a larger record. Keep the two tags
//! together with its state and expose the other fields as ordinary values.
//! An optional observation of that adapter can borrow the same inner field.
use super::*;

pub(super) struct Wrap {
    pub output: String,
    tail: Option<(Id, Vec<(String, Option<Id>)>)>,
}

impl Wrap {
    pub(super) fn expr<'tcx>(
        &self,
        lower: &mut Lower<'_, 'tcx>,
        e: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let (tail, fields) = self.tail.as_ref()?;
        if e.hir_id != *tail {
            return None;
        }
        Some((|| {
            let mut values = Vec::new();
            for (name, site) in fields {
                let value = match site {
                    None => lower.program.functions[&lower.key].params[0].0.clone(),
                    Some(site) => lower.expr(lower.tcx.hir_expect_expr(*site))?,
                };
                values.push(format!("{name}: {value}"));
            }
            Ok(format!("{} {{ {} }}", self.output, values.join(", ")))
        })())
    }
}

fn method<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    id: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<(&'tcx hir::Body<'tcx>, ty::FnSig<'tcx>)> {
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    if !id.is_local()
        || tcx.def_kind(id) != DefKind::AssocFn
        || tcx.trait_of_assoc(id).is_some()
        || track_caller(tcx, id)
        || tcx.generics_of(id).count() != 1
        || !args.types().next()?.is_param(0)
        || !matches!(ty::Instance::try_resolve(tcx, env, id, args).ok()??.def,
            ty::InstanceKind::Item(resolved) if resolved == id)
    {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    if sig.safety().is_unsafe() {
        return None;
    }
    Some((tcx.hir_maybe_body_owned_by(id.as_local()?)?, sig))
}

// Only an independently checked local producer can lend the reader. A
// token is used exclusively as a receiver of a resolved shared observation.
fn borrow<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    call: &'tcx Expr<'tcx>,
    key: Id,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let E::MethodCall(_, base, [], _) = call.kind else {
        return None;
    };
    let id = check.type_dependent_def_id(call.hir_id)?;
    let (nested, sig) = method(tcx, body, id, check.node_args(call.hir_id))?;
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, inner, hir::Mutability::Mut) = *input.kind() else {
        return None;
    };
    if inner != check.expr_ty(base)
        || !builtin_reborrow(check.expr_adjustments(base))
        || !check.expr_adjustments(call).is_empty()
        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(base)) != *input
    {
        return None;
    }
    let lender = StagedReader::direct(types, nested, sig)?;
    if !lender.lends() || lender.source_field.is_some() {
        return None;
    }
    let mut plan = StagedReader::new(lender.input);
    plan.whole.insert(base.hir_id);
    plan.loans.insert(base.hir_id);
    let mut declarations = Vec::new();
    for site in ceded::sites(tcx, body, key) {
        let observe = parent(tcx, site.hir_id)?;
        if ceded::captured(tcx, site.hir_id, key)
            || site.hir_id.owner != body.value.hir_id.owner
            || !builtin_reborrow(check.expr_adjustments(site))
            || !matches!(
                check.expr_ty_adjusted(site).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
            || !matches!(observe.kind, E::MethodCall(_, _, [], _))
            || !matches!(
                check.expr_ty(observe).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        {
            return None;
        }
        let (name, decl) = dependency_call(types, body, site, observe, Receiver::Borrow)?;
        declarations.push((name.clone(), decl));
        plan.calls.insert(observe.hir_id, (name, Receiver::Borrow));
    }
    if declarations.is_empty() {
        return None;
    }
    let mut existing = types.witness_declarations.borrow_mut();
    for (name, decl) in declarations {
        if existing.entry(name).or_insert_with(|| decl.clone()) != &decl {
            return None;
        }
    }
    Some(plan)
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let id = body.id().hir_id.owner.def_id.to_def_id();
    if sig.safety().is_unsafe()
        || tcx.generics_of(id).count() != 1
        || track_caller(tcx, id)
        || !types.is_partial_view(input.peel_refs())
    {
        return None;
    }
    if matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
        return optional(types, body, sig);
    }
    let (out, err) = result_parts(tcx, sig.output())?;
    if !types.is_partial_view(out) || types.error_needs_value(err) || input.is_ref() {
        return None;
    }
    if let Some(tail) = crate::program::direct_tail(body.value) {
        let check = tcx.typeck_body(body.id());
        let E::Call(fun, [arg]) = tail.kind else {
            return None;
        };
        let ty::FnDef(callee, args) = *check.expr_ty(fun).kind() else {
            return None;
        };
        let (nested, decl) = method(tcx, body, callee, args.skip_binder())?;
        let root = crate::program::entry_fold::by_value(body.params[0].pat)?;
        if !matches!(fun.kind, E::Path(_))
            || !check.expr_adjustments(tail).is_empty()
            || !check.expr_adjustments(arg).is_empty()
            || loan_path_local(check, arg)? != root
            || decl.inputs() != sig.inputs()
            || decl.output() != sig.output()
        {
            return None;
        }
        // Never follow a second delegation or a recursive call.
        let producer = wrap(types, nested, decl, out)?;
        let mut plan = StagedReader::new(producer.input);
        plan.whole.insert(arg.hir_id);
        plan.wrap = Some(Wrap {
            output: producer.wrap?.output,
            tail: None,
        });
        return Some(plan);
    }
    wrap(types, body, sig, out)
}

fn wrap<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    output: Ty<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let first = block.stmts.first()?;
    let StmtKind::Let(local) = first.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
        return None;
    };
    let init = local.init?;
    let call = question(init)?;
    let E::MethodCall(_, base, [], _) = call.kind else {
        return None;
    };
    let root = crate::program::entry_fold::by_value(body.params[0].pat)?;
    let result = block.expr?;
    let E::Call(fun, [literal]) = result.kind else {
        return None;
    };
    let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let E::Struct(_, fields, hir::StructTailExpr::None) = literal.kind else {
        return None;
    };
    let ty::Adt(def, args) = *output.kind() else {
        return None;
    };
    // No failure or alternate return after the reader has been obtained.
    // The opening operation itself takes care of releasing a failed token.
    let exits = result_exits(init);
    if local.els.is_some()
        || loan_path_local(check, base)? != root
        || result_parts(tcx, check.expr_ty(call))?.1 != result_parts(tcx, sig.output())?.1
        || !matches!(fun.kind, E::Path(_))
        || !matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
        || !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::ResultOk)
        || check.expr_ty(literal) != output
        || !check.expr_adjustments(literal).is_empty()
        || !check.expr_adjustments(result).is_empty()
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || def.repr().packed()
        || args.len() != 1
        || !args.type_at(0).is_param(0)
        || result_exits(body.value)
            .iter()
            .any(|id| *id != body.value.hir_id && *id != result.hir_id && !exits.contains(id))
    {
        return None;
    }
    let mut plan = borrow(types, body, call, key)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let mut moved = None;
    let mut members = Vec::new();
    let mut values = Vec::new();
    for field in fields {
        let expr = field.expr;
        let ty = check.expr_ty(expr);
        let name = ident(field.ident);
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        if loan_path_local(check, expr) == Some(root) {
            if moved.replace(expr.hir_id).is_some() || ty != sig.inputs()[0] {
                return None;
            }
            members.push(format!("{name}: {}", plan.input));
            values.push((name, None));
        } else {
            if types.borrowed(ty)
                || ty.has_non_region_param()
                || types.is_partial_view(ty)
                || types.has_observable_drop(ty, env)
            {
                return None;
            }
            members.push(format!("{name}: {}", types.blood(ty).ok()?));
            values.push((name, Some(expr.hir_id)));
        }
    }
    let moved = moved?;
    if ceded::sites(tcx, body, root).iter().any(|e| {
        ceded::captured(tcx, e.hir_id, root) || (e.hir_id != base.hir_id && e.hir_id != moved)
    }) {
        return None;
    }
    let output = format!("BaStaged_{}", types.external_name(def.did()));
    let declaration = format!("pub struct {output} {{ {} }}", members.join(", "));
    if types
        .witness_declarations
        .borrow_mut()
        .entry(output.clone())
        .or_insert_with(|| declaration.clone())
        != &declaration
    {
        return None;
    }
    plan.steps
        .insert(first.hir_id, Step::Borrow(key, init.hir_id));
    plan.wrap = Some(Wrap {
        output,
        tail: Some((result.hir_id, values)),
    });
    Some(plan)
}

// The only access to the receiver is through its direct field. Discard
// the error on exactly the original None path. A shared getter's Copy
// result is an immutable snapshot anchored to the live reader.
fn optional<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<StagedReader> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let out = types.option_payload(sig.output())?;
    let ty::Adt(owner, args) = *sig.inputs()[0].peel_refs().kind() else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let first = block.stmts.first()?;
    let StmtKind::Let(local) = first.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, count, _, None) = local.pat.kind else {
        return None;
    };
    let E::If(cond, yes, Some(no)) = local.init?.kind else {
        return None;
    };
    let E::Let(condition) = cond.kind else {
        return None;
    };
    let PatKind::TupleStruct(ref ctor, [binding], _) = condition.pat.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ok) = check.qpath_res(ctor, condition.pat.hir_id) else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = binding.kind else {
        return None;
    };
    let call = condition.init;
    let E::MethodCall(_, field, [], _) = call.kind else {
        return None;
    };
    let E::Field(base, _) = field.kind else {
        return None;
    };
    let root = crate::program::entry_fold::by_value(body.params[0].pat)?;
    let E::Block(negative, None) = no.kind else {
        return None;
    };
    let no = match (negative.expr, negative.stmts) {
        (Some(tail), []) => tail,
        (None, [s]) if let StmtKind::Semi(ret) = s.kind => ret,
        _ => return None,
    };
    let E::Ret(Some(none)) = no.kind else {
        return None;
    };
    let getter = crate::program::direct_tail(yes)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let (read, _) = crate::program::shared_dependency_getter(types, check, env, getter)?;
    let value = types.option_payload(check.expr_ty(getter))?;
    let ty::Ref(_, payload, hir::Mutability::Not) = *value.kind() else {
        return None;
    };
    if !owner.did().is_local()
        || !owner.is_struct()
        || owner.repr().packed()
        || !matches!(check.expr_ty(field).kind(), ty::Adt(_, params) if *params == args)
        || !types.is_partial_view(check.expr_ty(field))
        || types.borrowed(out)
        || out.has_non_region_param()
        || local.els.is_some()
        || !types.is_copy(payload)
        || types.borrowed(payload)
        || !tcx.is_lang_item(tcx.parent(ok), crate::LangItem::ResultOk)
        || !crate::program::loan_option_none(tcx, check, none)
        || loan_path_local(check, base)? != root
        || !builtin_reborrow(check.expr_adjustments(base))
        || ceded::sites(tcx, body, root).len() != 1
        || ceded::captured(tcx, base.hir_id, root)
        || !check.expr_adjustments(getter).is_empty()
    {
        return None;
    }
    let mut plan = borrow(types, body, call, key)?;
    if !plan.calls.contains_key(&read.hir_id) {
        return None;
    }
    plan.steps.insert(
        first.hir_id,
        Step::Inspect(key, call.hir_id, count, getter.hir_id),
    );
    Some(plan)
}
