//! Owned stream ABI for HashMap entry reductions. Only the remaining elements
//! of a Vec iterator are accepted. Materializing a general Iterator up front
//! would reorder next, for_each overrides and drops relative to the updates.
use super::*;
use hir::ExprKind as E;
use rustc_span::sym;

mod cursor;
mod default_state;
mod extend;
mod set;

const KEY_BOUND: &str = "K: Copy + Eq + Hash + BaEntryKey";

enum Update {
    Increment,
    IncrementBy { input: String, pointer: bool },
    Push,
    PushBy,
}

pub(crate) enum EntryFold<'tcx> {
    Build(Build),
    DefaultState(default_state::Forward<'tcx>),
    Extend(extend::Extend),
    Cursor(cursor::Cursor),
    Flag(cursor::flag::Flag),
    FindFlag(cursor::flag::FindFlag<'tcx>),
    AllInserted(set::AllInserted),
}

impl<'tcx> EntryFold<'tcx> {
    pub(super) fn signature(&self, function: &mut Function<'_>) {
        match self {
            Self::Build(fold) => fold.signature(function),
            Self::DefaultState(fold) => fold.signature(function),
            Self::Extend(fold) => fold.signature(function),
            Self::Cursor(fold) => fold.signature(function),
            Self::Flag(fold) => fold.signature(function),
            Self::FindFlag(fold) => fold.signature(function),
            Self::AllInserted(fold) => fold.signature(function),
        }
    }

    pub(super) fn render(&self, program: &Program<'tcx>, lower: &mut Lower<'_, 'tcx>) -> Code {
        Ok(match self {
            Self::Build(fold) => fold.render(),
            Self::DefaultState(fold) => return fold.render(program, lower),
            Self::Extend(fold) => fold.render(),
            Self::Cursor(fold) => fold.render(),
            Self::AllInserted(fold) => fold.render(),
            Self::Flag(fold) => return fold.render(program, &mut lower.calls),
            Self::FindFlag(fold) => return fold.render(program, lower),
        })
    }
}

pub(crate) struct Build {
    update: Update,
    key: String,
    value: String,
    state: String,
    generics: Vec<String>,
}

impl Build {
    fn payload(&self) -> String {
        match self.update {
            Update::Increment | Update::IncrementBy { .. } => self.value.clone(),
            Update::Push | Update::PushBy => format!("Vec<{}>", self.value),
        }
    }

    pub(super) fn signature(&self, function: &mut Function<'_>) {
        let item = match self.update {
            Update::Increment => self.key.clone(),
            Update::IncrementBy { ref input, .. } => input.clone(),
            Update::Push => format!("({}, {})", self.key, self.value),
            Update::PushBy => self.value.clone(),
        };
        function.generics = self.generics.clone();
        function
            .params
            .push(("items".into(), format!("Vec<{item}>")));
        if matches!(self.update, Update::PushBy) {
            function.params.push((
                "project".into(),
                format!("fn({}) -> {}", self.value, self.key),
            ));
        } else if let Update::IncrementBy { input, pointer } = &self.update {
            let kind = if *pointer { "fn" } else { "" };
            function.params.push((
                "project".into(),
                format!("{kind}({input}) -> {}", self.key),
            ));
        }
        function.owned.extend([0, function.params.len()]);
        function.params.push(("state".into(), self.state.clone()));
        function.output = format!("Map<{}, {}>", self.key, self.payload());
    }

    pub(super) fn render(&self) -> String {
        // Remove and reinsert is exact here: keys have primitive equality,
        // the map is private, and no operation exposes table iteration order.
        let step = match self.update {
            Update::Increment => format!(
                "let count = result.remove(item).unwrap_or(0{0})
        result.insert(move item, count + 1{0})",
                self.value
            ),
            Update::IncrementBy { .. } => format!(
                "let key = project(item)
        let count = result.remove(key).unwrap_or(0{0})
        result.insert(move key, count + 1{0})",
                self.value
            ),
            Update::Push | Update::PushBy => {
                let (key, value) = match self.update {
                    Update::PushBy => ("project(item)", "item"),
                    _ => ("item.0", "item.1"),
                };
                format!(
                    "let key = {key}
        let group: Vec<{}> = result.remove(key).unwrap_or([])
        group.push(move {value})
        result.insert(move key, move group)",
                    self.value
                )
            }
        };
        format!(
            "{{
    let result: Map<{}, {}> = Map.new()
    for item in move items {{
        {step}
    }}
    result
}}",
            self.key,
            self.payload()
        )
    }
}

// Prove both the generic signature and every concrete instantiation. The
// default builder type comes from the actual diagnostic HashMap definition.
pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<EntryFold<'tcx>> {
    if key.is_original()
        && let Some(fold) = default_state::prove(types, key, sig)
    {
        return Some(EntryFold::DefaultState(fold));
    }
    explicit_state(types, key, sig)
}

fn explicit_state<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<EntryFold<'tcx>> {
    let tcx = types.tcx;
    if sig.output() == tcx.types.bool {
        return set::prove(types, key, sig).map(EntryFold::AllInserted);
    }
    if types.option_payload(sig.output()).is_some() {
        return cursor::prove(types, key, sig)
            .map(EntryFold::Cursor)
            .or_else(|| cursor::flag::prove(types, key, sig).map(EntryFold::Flag))
            .or_else(|| cursor::flag::find(types, key, sig).map(EntryFold::FindFlag));
    }
    if sig.output() == tcx.types.usize {
        return extend::prove(types, key, sig)
            .map(EntryFold::Extend)
            .or_else(|| cursor::prove(types, key, sig).map(EntryFold::Cursor));
    }
    let &[source, ref callbacks @ .., state] = sig.inputs() else {
        return None;
    };
    let ty::Adt(map, args) = sig.output().kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::HashMap, map.did())
        || args.type_at(2) != state
        || !types.global_allocator(args)
    {
        return None;
    }
    let random = default_builder(tcx, map.did(), args);
    let iterator_item = tcx.get_diagnostic_item(sym::IteratorItem)?;
    let item = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, key.id),
            ty::Unnormalized::new_wip(Ty::new_projection(
                tcx,
                ty::IsRigid::No,
                iterator_item,
                [source],
            )),
        )
        .ok()?;
    let generic = key.args.is_none() && matches!(source.kind(), ty::Param(_));
    if generic {
        if !matches!(state.kind(), ty::Param(_)) || state == source {
            return None;
        }
    } else if state != random
        || !types.hash_map(sig.output())
        || types.vec_into_iter_item(source) != Some(item)
        || source.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
    {
        return None;
    }
    let k = args.type_at(0);
    let payload = args.type_at(1);
    let mut generics = Vec::new();
    let projected_key = matches!(k.kind(), ty::Alias(_, alias)
        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == iterator_item)
        && alias.args.type_at(0) == source);
    let key_name = if generic && (matches!(k.kind(), ty::Param(_)) || projected_key) {
        if k == state || k == source {
            return None;
        }
        generics.push(KEY_BOUND.into());
        "K".into()
    } else {
        primitive_key(types, k)?
    };
    let update = reduction(tcx, key.id, map.did(), true).or_else(|| {
        let &[callback] = callbacks else { return None };
        if payload != tcx.types.usize || !mapped_count(tcx, key.id, map.did()) {
            return None;
        }
        let input = if generic {
            if !matches!(callback.kind(), ty::Param(_))
                || [source, state, k, item].contains(&callback)
                || !matches!(item.kind(), ty::Alias(_, alias)
                    if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == iterator_item)
                    && alias.args.type_at(0) == source)
            {
                return None;
            }
            if item == k {
                key_name.clone()
            } else {
                generics.push("V: Copy".into());
                "V".into()
            }
        } else {
            if !matches!(callback.kind(), ty::FnPtr(..)) {
                return None;
            }
            let sig = tcx.instantiate_bound_regions_with_erased(callback.fn_sig(tcx));
            if sig.inputs() != [item] || sig.output() != k {
                return None;
            }
            primitive_key(types, item)?
        };
        Some(Update::IncrementBy { input, pointer: !generic })
    })?;
    let value = match update {
        Update::IncrementBy { .. } => types.blood(payload).ok()?,
        Update::Increment if item == k && payload == tcx.types.usize => {
            types.blood(payload).ok()?
        }
        Update::Push | Update::PushBy => {
            let ty::Adt(vec, args) = payload.kind() else {
                return None;
            };
            if !tcx.is_diagnostic_item(sym::Vec, vec.did()) || !types.global_allocator(args) {
                return None;
            }
            let value = args.type_at(0);
            let expected = if matches!(update, Update::PushBy) {
                // A function pointer has no captured state to clone or drop.
                // Reject closure substitutions before adapting the call ABI.
                let &[f] = callbacks else { return None };
                match f.kind() {
                    ty::Param(_) if generic && ![source, state, k, value].contains(&f) => (),
                    ty::FnPtr(..) if !generic => {
                        let sig = tcx.instantiate_bound_regions_with_erased(f.fn_sig(tcx));
                        if sig.output() != k
                            || !matches!(sig.inputs(), [arg]
                            if matches!(arg.kind(), ty::Ref(_, v, hir::Mutability::Not) if *v == value))
                        {
                            return None;
                        }
                    }
                    _ => return None,
                }
                value
            } else {
                Ty::new_tup(tcx, &[k, value])
            };
            if item != expected {
                return None;
            }
            if value == k {
                key_name.clone()
            } else if generic
                && matches!(value.kind(), ty::Param(_))
                && value != source
                && value != state
            {
                generics.push("V: Copy".into());
                "V".into()
            } else if value.is_primitive() && types.is_copy(value) && !wide_int(value) {
                types.blood(value).ok()?
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let state = types.blood(random).ok()?;
    if key_name == "K" {
        declare_entry_key(types);
    }
    Some(EntryFold::Build(Build {
        update,
        key: key_name,
        value,
        state,
        generics,
    }))
}

fn default_builder<'tcx>(
    tcx: TyCtxt<'tcx>,
    map: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Ty<'tcx> {
    let default = tcx.generics_of(map).param_at(2, tcx);
    tcx.type_of(default.def_id)
        .instantiate(tcx, args)
        .skip_normalization()
}

fn primitive_key<'tcx>(types: &Types<'tcx>, k: Ty<'tcx>) -> Option<String> {
    if matches!(k.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_)) && !wide_int(k) {
        types.blood(k).ok()
    } else {
        None
    }
}

pub(super) fn declare_entry_key(types: &Types<'_>) {
    types
        .witness_declarations
        .borrow_mut()
        .entry("BaEntryKey".into())
        .or_insert_with(|| {
            let mut declaration = "pub trait BaEntryKey {}".to_string();
            // Rust char is already represented by u32.
            for name in ["bool", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"] {
                declaration.push_str(&format!("\nimpl BaEntryKey for {name} {{}}"));
            }
            declaration
        });
}

pub(crate) fn by_value(pattern: &hir::Pat<'_>) -> Option<hir::HirId> {
    match pattern.kind {
        PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, id, _, None) => Some(id),
        _ => None,
    }
}

fn reduction(tcx: TyCtxt<'_>, id: DefId, map: DefId, forward: bool) -> Option<Update> {
    let body = tcx.hir_body_owned_by(id.as_local()?);
    let check = tcx.typeck(id.as_local()?);
    let [source, callbacks @ .., state] = body.params else {
        return None;
    };
    let source = by_value(source.pat)?;
    let state = by_value(state.pat)?;
    let local = |e| local_path_binding(check, e);
    // Inline an identity forwarding call only for a statically resolved free
    // function. A trait default method may have an overriding implementation.
    if let Some(tail) = direct_tail(body.value)
        && let E::Call(fun, args) = tail.kind
        && matches!(fun.kind, E::Path(_))
        && let ty::FnDef(target, _) = *check.expr_ty(fun).kind()
        && tcx.def_kind(target) == DefKind::Fn
        && target.is_local()
    {
        if forward
            && args.len() == body.params.len()
            && args.iter().zip(body.params).all(|(arg, param)| {
                by_value(param.pat).is_some_and(|id| local(arg) == Some(id))
                    && check.expr_adjustments(arg).is_empty()
            })
        {
            return reduction(tcx, target, map, false);
        }
        let [callback] = callbacks else { return None };
        let [mapped, builder] = args else { return None };
        if local(builder) != Some(state)
            || !check.expr_adjustments(builder).is_empty()
            || !check.expr_adjustments(mapped).is_empty()
            || !projected_pairs(tcx, check, mapped, source, by_value(callback.pat)?)
            || !matches!(reduction(tcx, target, map, false)?, Update::Push)
        {
            return None;
        }
        return Some(Update::PushBy);
    }
    if !callbacks.is_empty() {
        return None;
    }
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let [init, visit] = block.stmts else {
        return None;
    };
    let hir::StmtKind::Let(binding) = init.kind else {
        return None;
    };
    let result = by_value(binding.pat)?;
    let E::Call(constructor, [builder]) = binding.init?.kind else {
        return None;
    };
    let ty::FnDef(new, _) = *check.expr_ty(constructor).kind() else {
        return None;
    };
    let inherent = |method: DefId, krate, name| {
        method.krate == krate
            && tcx.trait_of_assoc(method).is_none()
            && tcx.item_name(method).as_str() == name
    };
    if binding.els.is_some()
        || !matches!(constructor.kind, E::Path(_))
        || !inherent(new, map.krate, "with_hasher")
        || check.expr_ty(binding.init?).ty_adt_def()?.did() != map
        || local(builder) != Some(state)
        || local(block.expr?) != Some(result)
    {
        return None;
    }
    let hir::StmtKind::Semi(visit) = visit.kind else {
        return None;
    };
    let E::MethodCall(_, iter, [step], _) = visit.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(visit.hir_id)?;
    if !tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::Iterator)
        || tcx.item_name(method).as_str() != "for_each"
        || local(iter) != Some(source)
        || !check.expr_adjustments(iter).is_empty()
    {
        return None;
    }
    let E::Closure(closure) = step.kind else {
        return None;
    };
    let body = tcx.hir_body(closure.body);
    let [item] = body.params else { return None };
    let mut action = strip_trivial_hir(body.value);
    if let E::Block(block, _) = action.kind
        && block.expr.is_none()
        && let [stmt] = block.stmts
        && let hir::StmtKind::Semi(expr) = stmt.kind
    {
        action = expr;
    }
    let (update, key, default) = match action.kind {
        E::AssignOp(op, place, rhs)
            if op.node.as_str() == "+="
                && check.type_dependent_def_id(action.hir_id).is_none()
                && let E::Lit(lit) = rhs.kind
                && matches!(lit.node, rustc_ast::LitKind::Int(n, _) if n.get() == 1)
                && let E::Unary(hir::UnOp::Deref, default) = place.kind =>
        {
            (Update::Increment, by_value(item.pat)?, default)
        }
        E::MethodCall(_, default, [value], _)
            if let PatKind::Tuple([k, v], dots) = item.pat.kind
                && dots.as_opt_usize().is_none()
                && local(value) == Some(by_value(v)?)
                && inherent(
                    check.type_dependent_def_id(action.hir_id)?,
                    tcx.get_diagnostic_item(sym::Vec)?.krate,
                    "push",
                ) =>
        {
            (Update::Push, by_value(k)?, default)
        }
        _ => return None,
    };
    let E::MethodCall(_, entry, [], _) = default.kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [index], _) = entry.kind else {
        return None;
    };
    (inherent(
        check.type_dependent_def_id(default.hir_id)?,
        map.krate,
        "or_default",
    ) && inherent(
        check.type_dependent_def_id(entry.hir_id)?,
        map.krate,
        "entry",
    ) && local(receiver) == Some(result)
        && local(index) == Some(key))
    .then_some(update)
}

// Resolve the reduction on Map<I, F> before fusing the projection. The trait
// declaration alone is insufficient: a concrete impl can replace its body.
fn mapped_count(tcx: TyCtxt<'_>, id: DefId, map: DefId) -> bool {
    let Some(local) = id.as_local() else { return false };
    let body = tcx.hir_body_owned_by(local);
    let [source, projection, state] = body.params else { return false };
    let Some(tail) = direct_tail(body.value) else { return false };
    let E::MethodCall(_, mapped, [builder], _) = tail.kind else { return false };
    let E::MethodCall(_, input, [callback], _) = mapped.kind else { return false };
    let check = tcx.typeck(local);
    let Some(method) = check.type_dependent_def_id(mapped.hir_id) else { return false };
    if tcx.trait_of_assoc(method) != tcx.lang_items().iterator_trait()
        || tcx.item_name(method).as_str() != "map"
        || !check.expr_adjustments(mapped).is_empty()
        || ![(input, source), (callback, projection), (builder, state)]
            .iter()
            .all(|(expr, param)| {
                matches!(expr.kind, E::Path(_))
                    && check.expr_adjustments(expr).is_empty()
                    && by_value(param.pat).is_some_and(|key| local_path_binding(check, expr) == Some(key))
            })
    {
        return false;
    }
    let Some(target) = check.type_dependent_def_id(tail.hir_id) else { return false };
    let env = ty::TypingEnv::post_analysis(tcx, local);
    let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, env, target, check.node_args(tail.hir_id))
    else { return false };
    let resolved = instance.def_id();
    resolved.as_local().is_some_and(|method| tcx.hir_maybe_body_owned_by(method).is_some())
        && matches!(reduction(tcx, resolved, map, false), Some(Update::Increment))
}

// Fuse Iterator::map only when the closure borrows the current element for
// exactly one callback, then forwards that same element into the entry.
fn projected_pairs<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    mapped: &Expr<'tcx>,
    source: hir::HirId,
    callback: hir::HirId,
) -> bool {
    let E::MethodCall(_, iter, [step], _) = mapped.kind else {
        return false;
    };
    let Some(method) = check.type_dependent_def_id(mapped.hir_id) else {
        return false;
    };
    if !tcx
        .trait_of_assoc(method)
        .is_some_and(|tr| tcx.is_lang_item(tr, crate::LangItem::Iterator))
        || tcx.item_name(method).as_str() != "map"
        || local_path_binding(check, iter) != Some(source)
        || !check.expr_adjustments(iter).is_empty()
    {
        return false;
    }
    let E::Closure(closure) = step.kind else {
        return false;
    };
    let body = tcx.hir_body(closure.body);
    let [param] = body.params else { return false };
    let Some(item) = by_value(param.pat) else {
        return false;
    };
    let E::Tup([key, value]) = strip_trivial_hir(body.value).kind else {
        return false;
    };
    let E::Call(project, [arg]) = key.kind else {
        return false;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, borrowed) = arg.kind else {
        return false;
    };
    use ty::adjustment::{Adjust, DerefAdjustKind};
    let shared_reborrow = match check.expr_adjustments(arg) {
        [] => true,
        [deref, borrow] => {
            matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Builtin))
                && matches!(borrow.kind, Adjust::Borrow(_))
                && borrow.target == check.expr_ty(arg)
        }
        _ => false,
    };
    local_path_binding(check, project) == Some(callback)
        && local_path_binding(check, borrowed) == Some(item)
        && local_path_binding(check, value) == Some(item)
        && check.expr_adjustments(value).is_empty()
        && shared_reborrow
        && check
            .type_dependent_def_id(key.hir_id)
            .and_then(|method| tcx.trait_of_assoc(method))
            .and_then(|tr| tcx.fn_trait_kind_from_def_id(tr))
            .is_some_and(|kind| matches!(kind, ty::ClosureKind::Fn | ty::ClosureKind::FnMut))
}
