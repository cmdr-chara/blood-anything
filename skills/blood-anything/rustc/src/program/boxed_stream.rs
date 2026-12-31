//! A single-field wrapper owns one Box<dyn Iterator<Item = Result<T, E>>>.
//! The host keeps the original vtable, captures, lifetime and drop glue. Its
//! only operations are polling that box once and destroying the owned box.
//! The translated caller performs all collection and short-circuiting.
use super::*;
use crate::{LangItem, types::dynamic};
use hir::ExprKind as E;
use rustc_span::sym;

struct Stream<'tcx> {
    owner: Ty<'tcx>,
    slot: Ty<'tcx>,
    item: Ty<'tcx>,
    ok: Ty<'tcx>,
    err: Ty<'tcx>,
    index: u32,
}

fn tail<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, hir::HirId)> {
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let value = block.expr?;
    let check = tcx.typeck_body(body.id());
    (block.stmts.is_empty()
        && check.expr_adjustments(body.value).is_empty()
        && check.expr_adjustments(value).is_empty())
    .then_some((value, id))
}

fn local(e: &Expr<'_>, id: hir::HirId) -> bool {
    matches!(e.kind, E::Path(hir::QPath::Resolved(_, path)) if path.res == Res::Local(id))
}

impl<'tcx> Stream<'tcx> {
    fn shape(types: &Types<'tcx>, owner: Ty<'tcx>) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || def.repr().packed()
            || args.iter().any(|a| a.as_region().is_none())
        {
            return None;
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let slot = field.ty(tcx, args).skip_normalization();
        let ty::Adt(boxed, params) = *slot.kind() else {
            return None;
        };
        if !boxed.is_box() || !types.global_allocator(params) {
            return None;
        }
        let object = params.type_at(0);
        let ty::Dynamic(bounds, _) = *object.kind() else {
            return None;
        };
        if !tcx.is_lang_item(dynamic(object)?, LangItem::Iterator) {
            return None;
        }
        let mut projections = bounds.projection_bounds();
        let bound = projections.next()?.no_bound_vars()?;
        if projections.next().is_some() || !tcx.is_diagnostic_item(sym::IteratorItem, bound.def_id)
        {
            return None;
        }
        let item = bound.term.as_type()?;
        let (ok, err) = result_parts(tcx, item)?;
        if item.has_non_region_param()
            || item.has_aliases()
            || types.borrowed(item)
            || item.walk().any(|a| a.as_region().is_some())
            || types.is_partial_view(ok)
            || types.is_partial_view(err)
            || types.has_observable_drop(ok, ty::TypingEnv::fully_monomorphized())
        {
            return None;
        }
        Some(Self {
            owner,
            slot,
            item,
            ok,
            err,
            index: field.did.index.as_u32(),
        })
    }

    fn forward(&self, tcx: TyCtxt<'tcx>, body: &'tcx hir::Body<'tcx>) -> Option<()> {
        let (call, root) = tail(tcx, body)?;
        let E::MethodCall(_, place, [], _) = call.kind else {
            return None;
        };
        let E::Field(base, _) = place.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let next = check.type_dependent_def_id(call.hir_id)?;
        let erase = |ty: Ty<'tcx>| tcx.erase_and_anonymize_regions(ty);
        if !tcx.is_lang_item(next, LangItem::IteratorNext)
            || !local(base, root)
            || !builtin_reborrow(check.expr_adjustments(base))
            || !builtin_reborrow(check.expr_adjustments(place))
            || erase(check.expr_ty_adjusted(base)) != erase(self.owner)
            || erase(check.expr_ty(place)) != erase(self.slot)
            || !matches!(*check.expr_ty_adjusted(place).kind(), ty::Ref(_, t, hir::Mutability::Mut) if erase(t) == erase(self.slot))
            || erase(check.node_args(call.hir_id).type_at(0)) != erase(self.slot)
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        let selected =
            ty::Instance::try_resolve(tcx, env, next, tcx.mk_args(&[erase(self.slot).into()]))
                .ok()??;
        (selected.def_id().krate == self.slot.ty_adt_def()?.did().krate).then_some(())
    }

    fn collect(
        &self,
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<()> {
        let tcx = types.tcx;
        let (call, root) = tail(tcx, body)?;
        let E::MethodCall(_, source, [], _) = call.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let method = check.type_dependent_def_id(call.hir_id)?;
        let owner = tcx.erase_and_anonymize_regions(self.owner);
        let (values, err) = result_parts(tcx, output)?;
        let ty::Adt(_, args) = *values.kind() else {
            return None;
        };
        if !local(source, root)
            || !check.expr_adjustments(source).is_empty()
            || !tcx.is_lang_item(tcx.trait_of_assoc(method)?, LangItem::Iterator)
            || tcx.item_name(method).as_str() != "collect"
            || tcx.erase_and_anonymize_regions(check.node_args(call.hir_id).type_at(0)) != owner
            || types.vec_element(values)? != self.ok
            || !types.global_allocator(args)
            || !types.default_node_allocator()
            || err != self.err
        {
            return None;
        }
        // Result<Vec<_>, _> can use try_fold and size_hint. Require the
        // wrapper's iterator to implement only next and prove that body too.
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        let next = tcx.lang_items().get(LangItem::IteratorNext)?;
        let target = ty::Instance::try_resolve(tcx, env, next, tcx.mk_args(&[owner.into()]))
            .ok()??
            .def_id();
        let imp = tcx.impl_of_assoc(target)?;
        if !target.is_local()
            || tcx
                .associated_items(imp)
                .in_definition_order()
                .any(|f| f.is_method() && f.def_id != target)
        {
            return None;
        }
        self.forward(tcx, tcx.hir_maybe_body_owned_by(target.as_local()?)?)
    }
}

enum Action {
    New,
    Next,
    Collect,
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    f: &mut Function<'tcx>,
) -> Option<String> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    if !key.is_original() || sig.safety().is_unsafe() || !f.generics.is_empty() {
        return None;
    }
    let (stream, action) = if input.is_box() {
        let stream = Stream::shape(types, sig.output())?;
        let (record, root) = tail(tcx, body)?;
        let E::Struct(_, [field], hir::StructTailExpr::None) = record.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        // An object lifetime can be shortened on the move. Require the
        // same box and vtable after erasing regions and no overloaded access.
        let slot = tcx.erase_and_anonymize_regions(stream.slot);
        if tcx.erase_and_anonymize_regions(*input) != slot
            || !local(field.expr, root)
            || tcx.erase_and_anonymize_regions(check.expr_ty(field.expr)) != slot
            || check.expr_adjustments(field.expr).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
                ) || tcx.erase_and_anonymize_regions(a.target) != slot
            })
        {
            return None;
        }
        (stream, Action::New)
    } else if let ty::Ref(_, owner, hir::Mutability::Mut) = *input.kind() {
        let stream = Stream::shape(types, owner)?;
        if !tcx.is_lang_item(
            tcx.opt_associated_item(key.id)?.trait_item_def_id()?,
            LangItem::IteratorNext,
        ) || types.option_payload(sig.output())? != stream.item
        {
            return None;
        }
        stream.forward(tcx, body)?;
        (stream, Action::Next)
    } else {
        let stream = Stream::shape(types, *input)?;
        stream.collect(types, body, sig.output())?;
        (stream, Action::Collect)
    };
    if track_caller(tcx, key.id) {
        return None;
    }
    let ok = types.blood(stream.ok).ok()?;
    let err = types.blood(stream.err).ok()?;
    let item = format!("std.Result<{ok}, {err}>");
    let state = format!("BaStream{}", stream.index);
    let cursor = format!("{state}Box");
    let service = format!("{state}Host");
    if types
        .names
        .values()
        .any(|n| n == &state || n == &cursor || n == &service)
    {
        return None;
    }
    let declaration = format!(
        "pub linear struct {cursor} {{ ticket: u64 }}
pub linear struct {state} {{ cursor: {cursor} }}
pub service {service} {{
    // Poll the original Box exactly once. Outer None signals a caught panic.
    fn poll(ticket: u64) -> Option<Option<{item}>>;
    // Drop the same Box once. Drain outstanding tickets on host unwind.
    fn release(move cursor: {cursor});
}}"
    );
    if types
        .witness_declarations
        .borrow_mut()
        .entry(state.clone())
        .or_insert_with(|| declaration.clone())
        != &declaration
    {
        return None;
    }
    f.erased_borrows = true;
    if !matches!(action, Action::New) {
        f.effects.needs.insert(service.clone());
    }
    Some(match action {
        Action::New => {
            f.owned.insert(0);
            f.params.push(("source".into(), cursor));
            f.output = state.clone();
            format!("{{\n    {state} {{ cursor: move source }}\n}}")
        }
        Action::Next => {
            f.effects.mutable.insert(0);
            f.params.push(("this".into(), state));
            f.output = format!("Option<{item}>");
            format!(
                "{{
    match move {service}.poll(this.cursor.ticket) {{
        .Some(step) => move step,
        .None => {{ assert false }},
    }}
}}"
            )
        }
        Action::Collect => {
            f.owned.insert(0);
            f.params.push(("this".into(), state.clone()));
            f.output = format!("std.Result<Vec<{ok}>, {err}>");
            f.error_value = true;
            format!(
                "{{
    let {state} {{ cursor: source }} = move this
    let values: Vec<{ok}> = []
    let error: Option<{err}> = .None
    let trapped = false
    loop {{
        let poll = match move {service}.poll(source.ticket) {{
            .Some(step) => move step,
            .None => {{ trapped = true; break }},
        }}
        match move poll {{
            .Some(.Ok(item)) => {{ values.push(move item) }},
            .Some(.Err(err)) => {{ error = .Some(move err); break }},
            .None => break,
        }}
    }}
    {service}.release(move source)
    assert !trapped
    match move error {{
        .Some(reason) => .Err(move reason),
        .None => .Ok(move values),
    }}
}}"
            )
        }
    })
}
