//! Owned stream ABI for HashMap entry reductions. Only the remaining elements
//! of a Vec iterator are accepted. Materializing a general Iterator up front
//! would reorder next, for_each overrides and drops relative to the updates.
use super::*;
use hir::ExprKind as E;
use rustc_span::sym;

enum Update {
    Increment,
    Push,
}

pub(crate) struct EntryFold {
    update: Update,
    key: String,
    value: String,
    state: String,
    generics: Vec<String>,
}

impl EntryFold {
    fn payload(&self) -> String {
        match self.update {
            Update::Increment => self.value.clone(),
            Update::Push => format!("Vec<{}>", self.value),
        }
    }

    pub(super) fn signature(&self, function: &mut Function<'_>) {
        let item = match self.update {
            Update::Increment => self.key.clone(),
            Update::Push => format!("({}, {})", self.key, self.value),
        };
        function.generics = self.generics.clone();
        function.params = vec![
            ("items".into(), format!("Vec<{item}>")),
            ("state".into(), self.state.clone()),
        ];
        function.owned.extend([0, 1]);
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
            Update::Push => format!(
                "let key = item.0
        let group: Vec<{}> = result.remove(key).unwrap_or([])
        group.push(move item.1)
        result.insert(move key, move group)",
                self.value
            ),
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
) -> Option<EntryFold> {
    let tcx = types.tcx;
    let &[source, state] = sig.inputs() else {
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
    let update = reduction(tcx, key.id, map.did(), true)?;
    let default = tcx.generics_of(map.did()).param_at(2, tcx);
    let random = tcx
        .type_of(default.def_id)
        .instantiate(tcx, args)
        .skip_normalization();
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
        generics.push("K: Copy + Eq + Hash + BaEntryKey".into());
        "K".into()
    } else if matches!(k.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_)) && !wide_int(k) {
        types.blood(k).ok()?
    } else {
        return None;
    };
    let value = match update {
        Update::Increment if item == k && payload == tcx.types.usize => {
            types.blood(payload).ok()?
        }
        Update::Push => {
            let ty::Adt(vec, args) = payload.kind() else {
                return None;
            };
            let value = args.type_at(0);
            if !tcx.is_diagnostic_item(sym::Vec, vec.did())
                || !types.global_allocator(args)
                || item != Ty::new_tup(tcx, &[k, value])
            {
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
    Some(EntryFold {
        update,
        key: key_name,
        value,
        state,
        generics,
    })
}

fn by_value(pattern: &hir::Pat<'_>) -> Option<hir::HirId> {
    match pattern.kind {
        PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, id, _, None) => Some(id),
        _ => None,
    }
}

fn reduction(tcx: TyCtxt<'_>, id: DefId, map: DefId, forward: bool) -> Option<Update> {
    let body = tcx.hir_body_owned_by(id.as_local()?);
    let check = tcx.typeck(id.as_local()?);
    let [source, state] = body.params else {
        return None;
    };
    let source = by_value(source.pat)?;
    let state = by_value(state.pat)?;
    let local = |e| local_path_binding(check, e);
    // Inline an identity forwarding call only for a statically resolved free
    // function. A trait default method may have an overriding implementation.
    if forward
        && let Some(tail) = direct_tail(body.value)
        && let E::Call(fun, [items, builder]) = tail.kind
        && matches!(fun.kind, E::Path(_))
        && let ty::FnDef(target, _) = *check.expr_ty(fun).kind()
        && tcx.def_kind(target) == DefKind::Fn
        && target.is_local()
        && local(items) == Some(source)
        && local(builder) == Some(state)
        && check.expr_adjustments(items).is_empty()
        && check.expr_adjustments(builder).is_empty()
    {
        return reduction(tcx, target, map, false);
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
