//! Project disjoint fields of a borrowed wrapper: a mutable dependency
//! iterator and an immutable slice. Iterator::Item cannot borrow the
//! short reborrow of the cursor. Keeping the slice separate lets a caller
//! retain the previous result across the next advance.
use super::retained::{self, Metadata, getter};
use super::*;

pub(crate) struct Cursor {
    pub(crate) call: hir::HirId,
    pub(crate) read: hir::HirId,
    pub(crate) view: String,
    pub(crate) mapping: hir::HirId,
    pub(crate) metadata: Option<Metadata>,
    pub(crate) record: Option<query::Record>,
    pub(crate) output: String,
    pub(crate) witness: String,
}

// A statement can replace one of the fields or observe the mutable
// cursor. Only look through blocks with no statements.
fn value<'tcx>(mut expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
    while let ExprKind::Block(block, _) = expr.kind
        && block.stmts.is_empty()
        && let Some(tail) = block.expr
    {
        expr = tail;
    }
    expr
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Cursor> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, input, hir::Mutability::Mut) = *input.kind() else {
        return None;
    };
    let ty::Adt(owner, args) = *input.kind() else {
        return None;
    };
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let outer = tcx.opt_associated_item(id)?.trait_item_def_id()?;
    if !tcx.is_lang_item(outer, crate::LangItem::IteratorNext)
        || !owner.did().is_local()
        || !owner.is_struct()
        || owner.non_enum_variant().fields.len() != 2
        || owner.has_dtor(tcx)
        || owner.repr().packed()
        || args.iter().any(|a| a.as_region().is_none())
        || ty::GenericArgs::identity_for_item(tcx, id)
            .iter()
            .any(|a| a.as_region().is_none())
        || track_caller(tcx, id)
        || sig.safety().is_unsafe()
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    // Trace the two loans from the returned Option. Its receiver must
    // consume just the owned item, and its closure must return a shared
    // reborrow of the other field, indexed by that same item.
    let (metadata, mapping) = match value(body.value).kind {
        ExprKind::Block(block, None) => {
            let [stmt] = block.stmts else { return None };
            let hir::StmtKind::Let(local) = stmt.kind else {
                return None;
            };
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
                return None;
            };
            if local.els.is_some() {
                return None;
            }
            (Some((key, local.init?)), value(block.expr?))
        }
        _ => (None, value(body.value)),
    };
    let ExprKind::MethodCall(_, source, [callback], _) = mapping.kind else {
        return None;
    };
    let mapper = check.type_dependent_def_id(mapping.hir_id)?;
    if !types.is_option_method(mapper)
        || tcx.item_name(mapper).as_str() != "map"
        || !check.expr_adjustments(mapping).is_empty()
    {
        return None;
    }
    let call = value(source);
    let ExprKind::MethodCall(_, receiver, [], _) = call.kind else {
        return None;
    };
    let ExprKind::Closure(closure) = value(callback).kind else {
        return None;
    };
    let projection = tcx.hir_body(closure.body);
    let [param] = projection.params else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, payload_id, _, None) = param.pat.kind else {
        return None;
    };
    let (read, index) = match value(projection.value).kind {
        ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) => {
            let ExprKind::Index(read, index, _) = value(place).kind else {
                return None;
            };
            if loan_path_local(check, value(index)) != Some(payload_id)
                || !check.expr_adjustments(index).is_empty()
                || check.expr_ty(place) != check.expr_ty(read).peel_refs()
            {
                return None;
            }
            (read, Some(index))
        }
        ExprKind::Call(_, [source, ..]) if metadata.is_none() => (source, None),
        ExprKind::Struct(_, [source, _, _], hir::StructTailExpr::None) if metadata.is_some() => {
            (source.expr, None)
        }
        _ => return None,
    };
    let direct = |expr: &'tcx Expr<'tcx>| {
        matches!(expr.kind, ExprKind::Field(base, _)
            if loan_path_local(check, base) == Some(root)
            && builtin_reborrow(check.expr_adjustments(base)))
            && builtin_reborrow(check.expr_adjustments(expr))
    };
    if !direct(receiver) || !direct(read) {
        return None;
    }
    let data = check.expr_ty(read);
    let ty::Ref(_, slice, hir::Mutability::Not) = *data.kind() else {
        return None;
    };
    if !matches!(slice.kind(), ty::Str)
        && !matches!(slice.kind(), ty::Slice(element) if element.is_primitive())
    {
        return None;
    }
    let payload = types.option_payload(sig.output())?;
    let env = ty::TypingEnv::post_analysis(tcx, id);
    let result = check.expr_ty(call);
    let item = types.option_payload(result)?;
    // Compare the original field region with the result region before
    // using the erased type that Typeck gives us for the expression.
    let declared = owner.non_enum_variant().fields[check.field_index(read.hir_id)]
        .ty(tcx, args)
        .skip_normalization();
    if tcx.erase_and_anonymize_regions(declared) != tcx.erase_and_anonymize_regions(data) {
        return None;
    }
    let metadata = if let Some((key, init)) = metadata {
        let (parent, outer) = getter(types, check, env, init)?;
        let (cursor, inner) = getter(types, check, env, parent)?;
        if !direct(cursor)
            || check.field_index(cursor.hir_id) != check.field_index(receiver.hir_id)
            || !matches!(
                *check.expr_ty(parent).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        {
            return None;
        }
        let shape = retained::Shape::prove(types, env, declared, sig.output())?;
        if shape.item != item {
            return None;
        }
        Some(shape.literal(
            types,
            check,
            projection.value,
            payload_id,
            (key, init),
            [inner, outer],
        )?)
    } else {
        None
    };
    let record = if metadata.is_some() {
        None
    } else if index.is_some() {
        if tcx.erase_and_anonymize_regions(payload) != tcx.erase_and_anonymize_regions(data) {
            return None;
        }
        None
    } else {
        if !query::slice_record(types, declared, sig.output()) {
            return None;
        }
        Some(query::record(
            types,
            check,
            env,
            query::Origin::Field(root, read.hir_id),
            payload,
            callback,
        )?)
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let site = check.node_args(call.hir_id);
    let field_ty = check.expr_ty(receiver);
    let ty::Adt(external, field_args) = *field_ty.kind() else {
        return None;
    };
    if !tcx.is_lang_item(method, crate::LangItem::IteratorNext)
        || !check.expr_adjustments(call).is_empty()
        || index.is_some_and(|idx| check.expr_ty(idx) != item)
        || !matches!(*check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner == field_ty)
        || types.borrowed(result)
        || (metadata.is_none()
            && (!tcx.type_is_copy_modulo_regions(env, result) || !types.owned_snapshot_data(item)))
        || external.did().is_local()
        || !field_ty.needs_drop(tcx, env)
        || field_args.iter().any(|arg| arg.as_region().is_none())
        || !site.types().eq([field_ty])
        || site.consts().next().is_some()
    {
        return None;
    }
    let instance = ty::Instance::try_resolve(tcx, env, method, site).ok()??;
    let ty::InstanceKind::Item(target) = instance.def else {
        return None;
    };
    let resolved = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(target).instantiate(tcx, instance.args))
            .ok()?,
    );
    if target.is_local()
        || track_caller(tcx, method)
        || track_caller(tcx, target)
        || tcx.erase_and_anonymize_regions(resolved.output())
            != tcx.erase_and_anonymize_regions(result)
        || resolved.inputs().len() != 1
        || resolved.safety().is_unsafe()
        || tcx.erase_and_anonymize_regions(resolved.inputs()[0])
            != tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(receiver))
    {
        return None;
    }
    // A provider implements the dependency operation at the item type
    // selected by rustc. Neither clone nor drop the dependency cursor.
    let view = types.signature_type(data).ok()?;
    // Blood's str in an Option is owned by default. The view qualifier
    // belongs on the payload, not on the temporary Option itself.
    let output = if crate::types::shared_str(payload) {
        "Option<view str>".to_string()
    } else {
        types.signature_type(sig.output()).ok()?
    };
    let item = types.blood(item).ok()?;
    // Two iterators can yield the same Item with different state machines.
    // Keep their contracts distinct even after region erasure.
    let (suffix, getter) = match &metadata {
        Some(meta) => (
            format!(
                "_{}_{}",
                types.external_name(meta.accessors[0]),
                types.external_name(meta.accessors[1])
            ),
            "    fn metadata(cursor: Self) -> Option<u64> from {}\n",
        ),
        None => (String::new(), ""),
    };
    let witness = bounded_name(format!(
        "BaCursorNext_{}{suffix}",
        types.external_name(external.did())
    ));
    let declaration = format!(
        "pub trait {witness} {{\n{getter}    fn advance(mut cursor: Self) -> Option<{item}> from {{}}\n}}"
    );
    let mut declarations = types.witness_declarations.borrow_mut();
    if declarations
        .get(&witness)
        .is_some_and(|prior| prior != &declaration)
    {
        return None;
    }
    declarations.insert(witness.clone(), declaration);
    Some(Cursor {
        call: call.hir_id,
        mapping: mapping.hir_id,
        metadata,
        record,
        output,
        read: read.hir_id,
        witness,
        view,
    })
}

// A consuming wrapper can project the dependency cursor by value when
// all remaining fields are inert shared loans. Require delegation to
// the same trait item so a provider can implement the selected operation
// directly, including overrides that do not iterate through next().
pub(super) fn consuming_projection<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<String> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let ty::Adt(owner, args) = *input.kind() else {
        return None;
    };
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let outer = tcx.opt_associated_item(id)?.trait_item_def_id()?;
    if !owner.did().is_local()
        || !owner.is_struct()
        || owner.has_dtor(tcx)
        || owner.repr().packed()
        || owner.non_enum_variant().fields.len() != 2
        || args.iter().any(|arg| arg.as_region().is_none())
        || ty::GenericArgs::identity_for_item(tcx, id)
            .iter()
            .any(|arg| arg.as_region().is_none())
        || !sig.output().is_usize()
        || sig.safety().is_unsafe()
        || track_caller(tcx, id)
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let call = value(body.value);
    let ExprKind::MethodCall(_, field, [], _) = call.kind else {
        return None;
    };
    let ExprKind::Field(base, _) = field.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let receiver = check.expr_ty(field);
    let ty::Adt(external, params) = *receiver.kind() else {
        return None;
    };
    let site = check.node_args(call.hir_id);
    let env = ty::TypingEnv::post_analysis(tcx, id);
    if method != outer
        || !tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::Iterator)
        || loan_path_local(check, base) != Some(root)
        || !check.expr_adjustments(base).is_empty()
        || !check.expr_adjustments(field).is_empty()
        || !check.expr_adjustments(call).is_empty()
        || check.expr_ty(call) != sig.output()
        || !site.types().eq([receiver])
        || site.consts().next().is_some()
        || external.did().is_local()
        || !receiver.needs_drop(tcx, env)
        || params.iter().any(|arg| arg.as_region().is_none())
    {
        return None;
    }
    for (index, member) in owner.non_enum_variant().fields.iter_enumerated() {
        if index != check.field_index(field.hir_id) {
            let ty = member.ty(tcx, args).skip_normalization();
            if !crate::types::shared_str(ty) && !crate::types::shared_slice(ty) {
                return None;
            }
        }
    }
    let instance = ty::Instance::try_resolve(tcx, env, method, site).ok()??;
    let ty::InstanceKind::Item(target) = instance.def else {
        return None;
    };
    let resolved = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(target).instantiate(tcx, instance.args))
            .ok()?,
    );
    if target.is_local()
        || track_caller(tcx, method)
        || track_caller(tcx, target)
        || resolved.safety().is_unsafe()
        || resolved.inputs() != [tcx.erase_and_anonymize_regions(receiver)]
        || resolved.output() != sig.output()
    {
        return None;
    }
    let witness = bounded_name(format!(
        "BaConsume_{}_{}",
        types.external_name(external.did()),
        types.external_name(method),
    ));
    let declaration =
        format!("pub trait {witness} {{\n    fn invoke(move cursor: Self) -> u64\n}}");
    types
        .witness_declarations
        .borrow_mut()
        .insert(witness.clone(), declaration);
    Some(witness)
}

// A constructor keeps both loans live. Its dependency creates the owned
// state consumed by the projected next/count methods. The one-element
// array is a lender for the engine, even for non-Copy provider types.
pub(super) fn constructor<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    function: &mut Function<'tcx>,
) -> Option<String> {
    let tcx = types.tcx;
    let [owner, data, rest @ ..] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, holder, hir::Mutability::Not) = *owner.kind() else {
        return None;
    };
    let ty::Adt(holder, params) = *holder.kind() else {
        return None;
    };
    let ty::Adt(record, regions) = *sig.output().kind() else {
        return None;
    };
    let text = crate::types::shared_str(*data);
    if !key.is_original()
        || sig.safety().is_unsafe()
        || track_caller(tcx, key.id)
        || !holder.did().is_local()
        || !holder.is_struct()
        || holder.repr().packed()
        || !params.is_empty()
        || !record.did().is_local()
        || !record.is_struct()
        || record.has_dtor(tcx)
        || record.repr().packed()
        || record.non_enum_variant().fields.len() != 2
        || regions.len() != 2
        || regions.iter().any(|a| a.as_region().is_none())
        || ty::GenericArgs::identity_for_item(tcx, key.id)
            .iter()
            .any(|a| a.as_region().is_none())
        || !(text
            || matches!(*data.kind(), ty::Ref(_, el, hir::Mutability::Not)
            if matches!(*el.kind(), ty::Slice(item) if item == tcx.types.u8)))
        || !(rest.is_empty() || rest == [tcx.types.usize])
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let ExprKind::Struct(_, [saved, state], hir::StructTailExpr::None) = value(body.value).kind
    else {
        return None;
    };
    let call = state.expr;
    let ExprKind::MethodCall(_, receiver, arguments, _) = call.kind else {
        return None;
    };
    let ExprKind::Field(base, _) = receiver.kind else {
        return None;
    };
    let direct = |expr: &'tcx Expr<'tcx>, index: usize| {
        matches!(body.params[index].pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
            if loan_path_local(check, expr) == Some(id))
            && builtin_reborrow(check.expr_adjustments(expr))
            && tcx.erase_and_anonymize_regions(check.expr_ty(expr))
                == tcx.erase_and_anonymize_regions(sig.inputs()[index])
    };
    if arguments.len() + 1 != sig.inputs().len()
        || !direct(saved.expr, 1)
        || !direct(base, 0)
        || !arguments
            .iter()
            .enumerate()
            .all(|(i, arg)| direct(arg, i + 1))
        || !builtin_reborrow(check.expr_adjustments(receiver))
        || !check.expr_adjustments(call).is_empty()
    {
        return None;
    }
    let engine = check.expr_ty(receiver);
    let state_ty = check.expr_ty(call);
    let ty::Adt(cursor, args) = *state_ty.kind() else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let site = check.node_args(call.hir_id);
    let erase = |v: Ty<'tcx>| tcx.erase_and_anonymize_regions(v);
    let ty::Adt(provider, provider_args) = *engine.kind() else {
        return None;
    };
    if provider.did().is_local()
        || !provider_args.is_empty()
        || holder
            .non_enum_variant()
            .fields
            .iter()
            .filter(|f| f.ty(tcx, params).skip_normalization() == engine)
            .count()
            != 1
        || engine.has_non_region_param()
        || cursor.did().is_local()
        || args.len() != 2
        || args.iter().any(|a| a.as_region().is_none())
        || !state_ty.needs_drop(tcx, env)
        || method.krate != provider.did().krate
        || cursor.did().krate != method.krate
        || tcx.trait_of_assoc(method).is_some()
        || track_caller(tcx, method)
        || !site.types().map(erase).eq([erase(*data)])
        || site.consts().next().is_some()
    {
        return None;
    }
    let resolved = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(method).instantiate(tcx, site))
            .ok()?,
    );
    if resolved.safety().is_unsafe()
        || !matches!(*resolved.inputs().first()?.kind(), ty::Ref(_, t, hir::Mutability::Not) if erase(t) == erase(engine))
        || !resolved.inputs().iter().copied().skip(1).map(erase).eq(sig
            .inputs()
            .iter()
            .copied()
            .skip(1)
            .map(erase))
        || erase(resolved.output()) != erase(state_ty)
    {
        return None;
    }
    let iterator = tcx.lang_items().get(crate::LangItem::Iterator)?;
    if !tcx.all_impls(iterator).any(|imp| {
        !imp.is_local()
            && erase(tcx.type_of(imp).instantiate_identity().skip_normalization())
                == erase(state_ty)
    }) {
        return None;
    }
    let next = tcx.lang_items().get(crate::LangItem::IteratorNext)?;
    let instance =
        ty::Instance::try_resolve(tcx, env, next, tcx.mk_args(&[state_ty.into()])).ok()??;
    if !matches!(instance.def, ty::InstanceKind::Item(id) if !id.is_local()) {
        return None;
    }
    let mode = if text { "Text" } else { "Bytes" };
    let view = if text { "str" } else { "[u8]" };
    let field = if text { "view str" } else { "[u8]" };
    let witness = bounded_name(format!("BaStart_{mode}_{}", types.external_name(method)));
    let pair = format!("BaCursorPair_{mode}");
    let mut declarations = types.witness_declarations.borrow_mut();
    declarations.insert(
        pair.clone(),
        format!("pub struct {pair}<Q, I> {{\n    engine: [Q],\n    data: {field},\n    it: I\n}}"),
    );
    function.params = vec![
        ("this".into(), "[BaEngine; 1]".into()),
        ("data".into(), view.into()),
    ];
    let (limit, pass) = if rest.is_empty() {
        ("", "")
    } else {
        function.params.push(("limit".into(), "u64".into()));
        (", limit: u64", ", limit")
    };
    declarations.insert(
        witness.clone(),
        format!(
            "pub trait {witness}<I> {{\n    fn start(this: Self, data: {view}{limit}) -> I\n}}"
        ),
    );
    function.cursor_witness = Some(witness.clone());
    function.generics = vec![format!("BaEngine: {witness}<BaIter>"), "BaIter".into()];
    function.erased_borrows = true;
    function.output = format!("{pair}<BaEngine, BaIter>");
    Some(format!(
        "{{\n    {} {{ engine: this[..], data: data, it: {witness}.start(this[0], data{pass}) }}\n}}",
        function.output
    ))
}
