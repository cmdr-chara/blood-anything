//! Forward `self.map(f).terminal()` to the translated default method.
//! A capturing Blood callback cannot be stored in a cursor. Carry the
//! callback state as a value and expose the mapped Iterator implementation
//! at the same boundary as the source Iterator, including its fold override.
use super::*;
use rustc_span::sym;

fn target<'tcx>(program: &Program<'tcx>, key: Key<'tcx>) -> Option<Key<'tcx>> {
    let tcx = program.types.tcx;
    let f = &program.functions[&key];
    if f.todo.is_some()
        || !key.is_original()
        || !key.id.is_local()
        || tcx.def_kind(key.id) != DefKind::AssocFn
        || f.callables.len() != 1
        || !f.owned.contains(&0)
        || f.error.is_some()
        || f.caller_context.is_some()
    {
        return None;
    }
    let tr = tcx.trait_of_assoc(key.id)?;
    if tcx.parent(key.id) != tr || tcx.generics_of(tr).count() != 1 {
        return None;
    }
    let [(.., receiver), (.., callback)] = f.params.as_slice() else {
        return None;
    };
    let [item, iter, result] = f.generics.as_slice() else {
        return None;
    };
    let k = result.split(':').next()?;
    if receiver != "BaSelf"
        || item != "Self_Item"
        || !iter.starts_with("BaSelf: ")
        || callback != &format!("(move Self_Item) -> {k}")
        || ["BaMapped", "BaProject", "Self_Item", "BaSelf"].contains(&k)
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    let [source, project] = body.params else {
        return None;
    };
    let call = strip_trivial_hir(body.value);
    let ExprKind::MethodCall(_, mapped, [], _) = call.kind else {
        return None;
    };
    let ExprKind::MethodCall(_, base, [arg], _) = mapped.kind else {
        return None;
    };
    let check = tcx.typeck(key.id.expect_local());
    let map = check.type_dependent_def_id(mapped.hir_id)?;
    let end = check.type_dependent_def_id(call.hir_id)?;
    let args = check.node_args(call.hir_id);
    let projected = check.node_args(mapped.hir_id);
    if tcx.trait_of_assoc(map) != tcx.lang_items().iterator_trait()
        || tcx.item_name(map).as_str() != "map"
        || projected.len() != 3
    {
        return None;
    }
    let output = projected.type_at(1);
    let ty::Param(p) = output.kind() else {
        return None;
    };
    if tcx.trait_of_assoc(end) != Some(tr)
        || end == key.id
        || !projected.type_at(0).is_param(0)
        || type_param_name(p.name, p.index) != k
        || projected.type_at(2) != check.expr_ty(arg)
        || !matches!(check.expr_ty(arg).kind(), ty::Param(m) if f.callables.contains_key(&m.index))
        || local_path_binding(check, base)? != binding_of_pattern(source.pat)?
        || local_path_binding(check, arg)? != binding_of_pattern(project.pat)?
        || [base, arg, mapped, call]
            .iter()
            .any(|e| !check.expr_adjustments(e).is_empty())
        || args.len() != 1
        || args.type_at(0) != check.expr_ty(mapped)
        || check.expr_ty(call).has_non_region_param()
        || check.expr_ty(call).is_ref()
    {
        return None;
    }
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let instance = ty::Instance::try_resolve(tcx, env, end, args).ok()??;
    let target = Key::original(end);
    let g = program.functions.get(&target)?;
    let [element, cursor] = g.generics.as_slice() else {
        return None;
    };
    if instance.def_id() != end
        || g.todo.is_some()
        || g.params.len() != 1
        || !g.owned.contains(&0)
        || g.params[0].1 != "BaSelf"
        || g.output != f.output
        || g.error.is_some()
        || g.caller_context.is_some()
        || element.split(':').next() != Some("Self_Item")
        || !cursor.starts_with("BaSelf: ")
        || g.projection_sources.get("Self_Item")?.2 != tcx.get_diagnostic_item(sym::IteratorItem)?
    {
        return None;
    }
    Some(target)
}

pub(super) fn prepare<'tcx>(program: &mut Program<'tcx>, ids: &[Key<'tcx>]) {
    for &id in ids {
        let Some(target) = target(program, id) else {
            continue;
        };
        let f = program.functions.get_mut(&id).unwrap();
        let k = f.generics[2].split(':').next().unwrap().to_owned();
        f.params[1].1 = "BaProject".into();
        f.owned.insert(1);
        f.generics
            .push(format!("BaProject: BaProjectValue<Self_Item, {k}>"));
        f.generics
            .push("BaMapped: BaMapIterator<BaSelf, BaProject>".into());
        f.mapped_terminal = Some(target);
    }
}

pub(super) fn render<'tcx>(
    program: &Program<'tcx>,
    key: Key<'tcx>,
    target: Key<'tcx>,
    lower: &mut Lower<'_, 'tcx>,
) -> Code {
    let f = &program.functions[&key];
    let k = f.generics[2].split(':').next().unwrap();
    let tcx = program.types.tcx;
    let iter = tcx.lang_items().iterator_trait().ok_or("Iterator")?;
    let next = tcx
        .lang_items()
        .get(crate::LangItem::IteratorNext)
        .ok_or("Iterator::next")?;
    let witness = lower.iterator_next_witness(iter, next);
    program.types.witness_declarations.borrow_mut().insert(
        "BaMapIterator".into(),
        include_str!("../helpers/mapped_iterator.blood").replace("BA_ITERATOR", &witness),
    );
    lower.calls.push(Call {
        target,
        handles_error: false,
        origins: vec![None],
    });
    let name = &program.functions[&target].name;
    let (source, project) = (&f.params[0].0, &f.params[1].0);
    Ok(format!(
        "{{\n    let mapped: BaMapped = BaMapIterator.from_parts<BaMapped>(move {source}, move {project})\n    {name}<{k}, BaMapped>(move mapped)\n}}"
    ))
}

// Include requirements discovered in the callee body, e.g. a custom fold.
// Generic argument propagation cannot name Map<Self, F> after F's erasure.
pub(super) fn finish<'tcx>(program: &mut Program<'tcx>, ids: &[Key<'tcx>]) {
    for &key in ids {
        let Some(target) = program.functions[&key].mapped_terminal else {
            continue;
        };
        let bounds = program.functions[&target].generics.clone();
        let f = program.functions.get_mut(&key).unwrap();
        let k = f.generics[2].split(':').next().unwrap().to_owned();
        let rename = [
            ("Self_Item".into(), k),
            ("BaSelf".into(), "BaMapped".into()),
        ];
        for declaration in bounds {
            let replaced = rename_words(&declaration, &rename);
            let Some((name, bounds)) = replaced.split_once(": ") else {
                continue;
            };
            for bound in bounds.split(" + ") {
                ensure_generic_bound(&mut f.generics, name, bound);
            }
        }
    }
}
