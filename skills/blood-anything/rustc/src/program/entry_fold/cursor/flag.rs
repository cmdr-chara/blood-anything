//! A bool map records two states for each occupied key. Prove the
//! get_mut/insert/update protocol before exposing either part of the table.
//! The borrowed lookup and the consuming projections are distinct calls.
use super::*;

pub(crate) struct Flag {
    receiver: String,
    item: String,
    generics: Vec<String>,
    arguments: Vec<String>,
    entries: String,
    count: String,
    projection: String,
    concrete: Option<[DefId; 4]>,
}

impl Flag {
    pub(crate) fn signature(&self, f: &mut Function<'_>) {
        f.effects.mutable.insert(0);
        f.params.push(("this".into(), self.receiver.clone()));
        f.params.push(("item".into(), self.item.clone()));
        f.output = format!("Option<{}>", self.item);
        f.generics.clone_from(&self.generics);
    }

    pub(crate) fn render<'tcx>(
        &self,
        program: &Program<'tcx>,
        calls: &mut Vec<Call<'tcx>>,
    ) -> Code {
        let mut methods = [
            "BaEntryProject.pack".to_string(),
            "BaEntryParts.lookup".to_string(),
            "BaEntryParts.into_key".to_string(),
            "BaEntryParts.into_value".to_string(),
        ];
        if let Some(ids) = self.concrete {
            for (index, (name, id)) in methods.iter_mut().zip(ids).enumerate() {
                let target = Key::original(id);
                let f = program
                    .functions
                    .get(&target)
                    .ok_or("missing key operation")?;
                let arity = if index == 0 { 2 } else { 1 };
                if !f.generics.is_empty()
                    || f.params.len() != arity
                    || f.effects.mutable.contains(&0) != (index == 0)
                {
                    return Err("unsupported key operation".into());
                }
                *name = f.name.clone();
                calls.push(Call {
                    target,
                    handles_error: false,
                    origins: vec![None; f.params.len()],
                });
            }
        }
        // The lookup key may differ from the owned key, so materialize
        // the latter only on vacancy. On a pending hit, writing back
        // through the copied lookup key is exact for primitive equality.
        let [pack, lookup, key, value] = methods;
        let table = &self.entries;
        let count = &self.count;
        let project = &self.projection;
        Ok(format!(
            "{{
    let pair = {pack}(mut {project}, item)
    let query = {lookup}(pair)
    match (try {table}.0.get(query)).ok() {{
        .None => {{
            let key = {key}(move pair)
            {table}.0.insert(move key, false)
            {count} = {count} + 1u64
            .None
        }},
        .Some(true) => .None,
        .Some(false) => {{
            {table}.0.insert(move query, true)
            {count} = {count} - 1u64
            .Some({value}(move pair))
        }},
    }}
}}"
        ))
    }
}

struct Update<'tcx> {
    entries: Path,
    count: Path,
    projection: Path,
    operations: [&'tcx Expr<'tcx>; 4],
}

impl<'tcx> Flow<'tcx> {
    fn counter(&self, stmt: &hir::Stmt<'tcx>, op: &str) -> Option<Path> {
        let hir::StmtKind::Semi(e) = stmt.kind else {
            return None;
        };
        let E::AssignOp(kind, target, amount) = e.kind else {
            return None;
        };
        if kind.node.as_str() != op
            || self.method(e).is_some()
            || !self.check.expr_ty(target).is_usize()
            || !matches!(amount.kind, E::Lit(lit) if matches!(lit.node,
                rustc_ast::LitKind::Int(n, _) if n.get() == 1))
        {
            return None;
        }
        self.loan(target)
    }

    fn flag_update(&self, body: &'tcx hir::Body<'tcx>) -> Option<Update<'tcx>> {
        let check = self.check;
        let [_, input] = body.params else { return None };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [stmt] = block.stmts else { return None };
        let hir::StmtKind::Let(binding) = stmt.kind else {
            return None;
        };
        let pair = by_value(binding.pat)?;
        let pack = binding.init?;
        let E::MethodCall(_, callback, [arg], _) = pack.kind else {
            return None;
        };
        let projection = self.loan(callback)?;
        if binding.els.is_some()
            || local_path_binding(check, arg)? != by_value(input.pat)?
            || !check.expr_adjustments(arg).is_empty()
            || !check.expr_adjustments(pack).is_empty()
            || !matches!(
                check.expr_ty_adjusted(callback).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return None;
        }
        let (entries, count, lookup, key, value) = self.flag_match(block.expr?)?;
        let operations = [pack, lookup, key, value];
        self.check_projections(pair, operations)?;
        Some(Update {
            entries,
            count,
            projection,
            operations,
        })
    }

    fn flag_match(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(
        Path,
        Path,
        &'tcx Expr<'tcx>,
        &'tcx Expr<'tcx>,
        &'tcx Expr<'tcx>,
    )> {
        let tcx = self.tcx;
        let check = self.check;
        let E::Match(get, [absent, done, pending], hir::MatchSource::Normal) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, _, [lookup], _) = get.kind else {
            return None;
        };
        let entries = self.map_call(get, "get_mut")?;
        let PatKind::Expr(none) = absent.pat.kind else {
            return None;
        };
        let hir::PatExprKind::Path(ref path) = none.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, none.hir_id) else {
            return None;
        };
        let PatKind::TupleStruct(ref path, [flag], _) = done.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(path, done.pat.hir_id) else {
            return None;
        };
        let PatKind::Expr(flag) = flag.kind else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionNone)
            || !tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome)
            || !matches!(flag.kind, hir::PatExprKind::Lit { ref lit, negated: false } if matches!(lit.node, rustc_ast::LitKind::Bool(true)))
            || [absent, done, pending]
                .iter()
                .any(|arm| arm.guard.is_some())
        {
            return None;
        }
        self.option_ctor(strip_trivial_hir(done.body), crate::LangItem::OptionNone)?;
        let E::Block(missing, None) = absent.body.kind else {
            return None;
        };
        let [insert, increment] = missing.stmts else {
            return None;
        };
        let hir::StmtKind::Semi(insert) = insert.kind else {
            return None;
        };
        let E::MethodCall(_, _, [key, initial], _) = insert.kind else {
            return None;
        };
        let count = self.counter(increment, "+=")?;
        if self.map_call(insert, "insert")? != entries
            || !matches!(initial.kind, E::Lit(lit) if matches!(lit.node, rustc_ast::LitKind::Bool(false)))
        {
            return None;
        }
        self.option_ctor(missing.expr?, crate::LangItem::OptionNone)?;
        let slot = some_binding(tcx, check, pending.pat)?;
        let E::Block(found, None) = pending.body.kind else {
            return None;
        };
        let [set, decrement] = found.stmts else {
            return None;
        };
        let hir::StmtKind::Semi(set) = set.kind else {
            return None;
        };
        let E::Assign(place, bit, _) = set.kind else {
            return None;
        };
        let E::Unary(hir::UnOp::Deref, local) = place.kind else {
            return None;
        };
        let E::Call(ctor, [value]) = found.expr?.kind else {
            return None;
        };
        self.option_ctor(ctor, crate::LangItem::OptionSome)?;
        if local_path_binding(check, local)? != slot
            || self.method(place).is_some()
            || !matches!(bit.kind, E::Lit(lit) if matches!(lit.node, rustc_ast::LitKind::Bool(true)))
            || self.counter(decrement, "-=")? != count
        {
            return None;
        }
        Some((entries, count, lookup, key, value))
    }

    fn check_projections(
        &self,
        pair: hir::HirId,
        [pack, lookup, key, value]: [&'tcx Expr<'tcx>; 4],
    ) -> Option<()> {
        let tcx = self.tcx;
        let check = self.check;
        let E::MethodCall(_, callback, _, _) = pack.kind else {
            return None;
        };
        // The pack operation returns a projected container. Only the
        // shared lookup borrows it; either consuming exit can run once.
        let ty::Alias(_, projected) = check.expr_ty(pack).kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projected.kind else {
            return None;
        };
        if tcx.trait_of_assoc(self.method(pack)?)? != tcx.parent(def_id)
            || projected.args.type_at(0) != check.expr_ty(callback)
        {
            return None;
        }
        let accessor = tcx.trait_of_assoc(self.method(lookup)?)?;
        for op in [lookup, key, value] {
            let E::MethodCall(_, receiver, [], _) = op.kind else {
                return None;
            };
            if local_path_binding(check, receiver)? != pair
                || tcx.trait_of_assoc(self.method(op)?)? != accessor
                || !builtin_reborrow(check.expr_adjustments(receiver))
                || !builtin_reborrow(check.expr_adjustments(op))
            {
                return None;
            }
            if op.hir_id == lookup.hir_id {
                if !matches!(check.expr_ty_adjusted(receiver).kind(),
                    ty::Ref(_, target, hir::Mutability::Not) if *target == check.expr_ty(pack))
                {
                    return None;
                }
            } else if !check.expr_adjustments(receiver).is_empty()
                || !check.expr_adjustments(op).is_empty()
            {
                return None;
            }
        }
        Some(())
    }
}

pub(crate) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Flag> {
    prove_at(types, key, key, sig, None)
}

// When called inside find_map, the method's argument types belong to
// the iterator's environment. Validate the helper with that substitution.
fn prove_at<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    caller: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    search: Option<(Ty<'tcx>, Ty<'tcx>)>,
) -> Option<Flag> {
    let tcx = types.tcx;
    let &[input, item] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, record, hir::Mutability::Mut) = *input.kind() else {
        return None;
    };
    if !types.has_key_table(record) || types.option_payload(sig.output())? != item {
        return None;
    }
    if caller.is_partial() || caller.array_views != 0 {
        return None;
    }
    let id = key.id.as_local()?;
    let body = tcx.hir_body_owned_by(id);
    let check = tcx.typeck(id);
    let flow = Flow {
        tcx,
        check,
        locals: HashMap::from([(by_value(body.params[0].pat)?, Vec::new())]),
    };
    let Update {
        entries,
        count,
        projection,
        operations,
    } = flow.flag_update(body)?;
    let mut leaves = HashMap::from([
        (entries.clone(), None),
        (count.clone(), None),
        (projection.clone(), None),
    ]);
    fields(types, record, &mut Vec::new(), &mut leaves)?;
    let ty::Adt(map, args) = *leaves[&entries]?.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::HashMap, map.did())
        || !types.global_allocator(args)
        || !args.type_at(1).is_bool()
        || !leaves[&count]?.is_usize()
    {
        return None;
    }
    let k = args.type_at(0);
    let state = args.type_at(2);
    let random = default_builder(tcx, map.did(), args);
    let callback = leaves[&projection]?;
    let env = ty::TypingEnv::post_analysis(tcx, caller.id);
    let actual = |expr: &Expr<'tcx>| {
        let t = check.expr_ty(expr);
        let ty = key.args.map_or(ty::Unnormalized::new_wip(t), |args| {
            ty::EarlyBinder::bind(tcx, t).instantiate(tcx, args)
        });
        tcx.try_normalize_erasing_regions(env, ty).ok()
    };
    let [pack, lookup, into_key, value] = operations;
    if !matches!(actual(lookup)?.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == k)
        || actual(into_key)? != k
        || actual(value)? != item
    {
        return None;
    }
    let mut generics = Vec::new();
    let mut arguments = Vec::new();
    let _scope = types.projection_scope(vec![item]);
    let mut receiver = types
        .blood(search.map_or(record, |(outer, _)| outer))
        .ok()?;
    let concrete = if caller.args.is_some() {
        let args = key.args?;
        if state != random
            || !item.is_primitive()
            || wide_int(item)
            || actual(pack)?.needs_drop(tcx, env)
        {
            return None;
        }
        primitive_key(types, k)?;
        let mut ids = [key.id; 4];
        for (target, call) in ids.iter_mut().zip(operations) {
            let params =
                ty::EarlyBinder::bind(tcx, check.node_args(call.hir_id)).instantiate(tcx, args);
            let params = tcx.try_normalize_erasing_regions(env, params).ok()?;
            let instance =
                ty::Instance::try_resolve(tcx, env, flow.method(call)?, params).ok()??;
            *target = instance.def_id();
            if !target.is_local() || tcx.generics_of(*target).count() != 0 {
                return None;
            }
        }
        Some(ids)
    } else {
        let params = [
            k,
            search.map_or(item, |(_, stream)| stream),
            callback,
            state,
        ];
        if params.iter().any(|t| !matches!(t.kind(), ty::Param(_)))
            || params.iter().collect::<HashSet<_>>().len() != params.len()
            || tcx.generics_of(caller.id).count() != params.len()
        {
            return None;
        }
        let name = |t| types.blood(t).ok();
        let key_name = name(k)?;
        let value_name = name(item)?;
        let pair = format!("{}_Entry", name(callback)?);
        if params.iter().any(|t| name(*t).as_ref() == Some(&pair)) {
            return None;
        }
        generics.push(format!("{key_name}: Copy + Eq + Hash + BaEntryKey"));
        generics.push(format!("{value_name}: Copy"));
        generics.push(format!("{pair}: BaEntryParts<{key_name}, {value_name}>"));
        generics.push(format!(
            "{}: BaEntryProject<{value_name}, {pair}>",
            name(callback)?
        ));
        if let Some((_, stream)) = search {
            receiver = crate::types::replace_type_token(
                &receiver,
                &name(stream)?,
                &format!("Vec<{value_name}>"),
            );
            arguments = vec![key_name, value_name, pair, name(callback)?];
        }
        receiver = crate::types::replace_type_token(&receiver, &name(state)?, &name(random)?);
        declare_entry_key(types);
        types
            .witness_declarations
            .borrow_mut()
            .entry("BaEntryProject".into())
            .or_insert_with(|| {
                "pub trait BaEntryProject<V, C> { fn pack(mut this: Self, item: V) -> C }
pub trait BaEntryParts<K, V> {
    fn lookup(this: Self) -> K
    fn into_key(move this: Self) -> K
    fn into_value(move this: Self) -> V
}"
                .into()
            });
        None
    };
    Some(Flag {
        receiver,
        item: types.blood(item).ok()?,
        generics,
        arguments,
        entries: path_name(&entries),
        count: path_name(&count),
        projection: path_name(&projection),
        concrete,
    })
}

// find_map may short circuit after mutating the projection and the
// table. Retain the exact unconsumed middle of the original Vec cursor.
pub(crate) struct FindFlag<'tcx> {
    target: Key<'tcx>,
    filter: Flag,
    items: String,
    state: String,
    reverse: bool,
}

impl<'tcx> FindFlag<'tcx> {
    pub(crate) fn signature(&self, f: &mut Function<'_>) {
        f.effects.mutable.insert(0);
        f.params.push(("this".into(), self.filter.receiver.clone()));
        f.output = format!("Option<{}>", self.filter.item);
        f.generics.clone_from(&self.filter.generics);
    }

    pub(crate) fn render(&self, program: &Program<'tcx>, lower: &mut Lower<'_, 'tcx>) -> Code {
        let target = self.target;
        let Some(function) = program.functions.get(&target) else {
            if !target.is_original() {
                lower.request = Some(target);
            }
            return Err("missing flag update".into());
        };
        if !matches!(function.entry_fold, Some(EntryFold::Flag(_))) {
            return Err("unsupported flag update".into());
        }
        lower.calls.push(Call {
            target,
            handles_error: false,
            origins: vec![Some(0), None],
        });
        let mut call = function.name.clone();
        if !self.filter.arguments.is_empty() {
            call.push_str(&format!("<{}>", self.filter.arguments.join(", ")));
        }
        let take = if self.reverse {
            "pop()"
        } else {
            "remove(0u64)"
        };
        let items = &self.items;
        let state = &self.state;
        Ok(format!(
            "{{
    while {items}.len() > 0 {{
        let item = match (try {items}.{take}) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        match {call}(mut {state}, item) {{
            .Some(hit) => return .Some(hit),
            .None => {{}},
        }}
    }}
    .None
}}"
        ))
    }
}

pub(crate) fn find<'tcx>(
    types: &Types<'tcx>,
    caller: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<FindFlag<'tcx>> {
    let tcx = types.tcx;
    let &[input] = sig.inputs() else { return None };
    let ty::Ref(_, record, hir::Mutability::Mut) = *input.kind() else {
        return None;
    };
    if !types
        .owned_table_records
        .contains(&record.ty_adt_def()?.did())
    {
        return None;
    }
    let id = caller.id.as_local()?;
    let body = tcx.hir_body_owned_by(id);
    let check = tcx.typeck(id);
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let mut flow = Flow {
        tcx,
        check,
        locals: HashMap::from([(by_value(body.params[0].pat)?, Vec::new())]),
    };
    let search::Search {
        items,
        test,
        item,
        mapped: true,
        reverse,
    } = flow.search_parts(block)?
    else {
        return None;
    };
    let E::MethodCall(_, owner, [arg], _) = test.kind else {
        return None;
    };
    let method = flow.method(test)?;
    if !method.is_local()
        || tcx.trait_of_assoc(method).is_some()
        || local_path_binding(check, arg)? != item
        || !check.expr_adjustments(arg).is_empty()
        || !check.expr_adjustments(test).is_empty()
    {
        return None;
    }
    let state = flow.loan(owner)?;
    if state == items {
        return None;
    }
    let mut leaves = HashMap::from([(state.clone(), None), (items.clone(), None)]);
    fields(types, record, &mut Vec::new(), &mut leaves)?;
    let stream = leaves[&items]?;
    let value = types.option_payload(sig.output())?;
    let env = ty::TypingEnv::post_analysis(tcx, caller.id);
    let args = check.node_args(test.hir_id);
    let args = if let Some(substitutions) = caller.args {
        if types.vec_into_iter_item(stream) != Some(value)
            || stream.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
        {
            return None;
        }
        tcx.try_normalize_erasing_regions(
            env,
            ty::EarlyBinder::bind(tcx, args).instantiate(tcx, substitutions),
        )
        .ok()?
    } else {
        let ty::Alias(_, alias) = value.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::IteratorItem, def_id) || alias.args.type_at(0) != stream {
            return None;
        }
        args
    };
    let key = Key {
        id: method,
        args: Some(tcx.erase_and_anonymize_regions(args)),
        array_views: 0,
    };
    let helper = tcx
        .try_normalize_erasing_regions(env, tcx.fn_sig(method).instantiate(tcx, args))
        .ok()?;
    let helper = tcx.instantiate_bound_regions_with_erased(helper);
    if helper.inputs().first()?.peel_refs() != leaves[&state]? || helper.output() != sig.output() {
        return None;
    }
    let filter = prove_at(types, key, caller, helper, Some((record, stream)))?;
    let target = if caller.is_original() {
        Key::original(method)
    } else {
        key
    };
    Some(FindFlag {
        target,
        filter,
        items: path_name(&items),
        state: path_name(&state),
        reverse,
    })
}
