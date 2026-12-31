// A wrapper may select R = Wrapper<<I::Item as Unit>::Digit> when it
// forwards to build<R, I>(&I) -> Buffer<R, Vec<R::Digit>>. Blood needs
// the full bounds of R on a named parameter. Its only additional operation
// is an identity on the complete, owned buffer, implemented for the actual
// constructor selected by rustc. No fields are inspected or rebuilt.
use super::*;

struct Forward<'tcx> {
    callee: Key<'tcx>,
    generics: Vec<String>,
    code: String,
    marker: String,
    implementation: String,
}

fn head(declaration: &str) -> &str {
    declaration.split(':').next().unwrap()
}

fn pure_input(f: &Function<'_>) -> bool {
    f.params.len() == 1
        && f.effects.mutable.is_empty()
        && f.effects.needs.is_empty()
        && f.effects.fails.is_empty()
        && f.owned.is_empty()
        && f.error.is_none()
        && f.caller_context.is_none()
        && f.loan_operations.is_empty()
        && f.state_methods.is_empty()
        && f.callables.is_empty()
        && f.loan_projection.is_none()
        && f.projection_substitutions.is_empty()
}

fn prove<'tcx>(program: &Program<'tcx>, key: Key<'tcx>) -> Option<Forward<'tcx>> {
    let tcx = program.types.tcx;
    let f = &program.functions[&key];
    if !key.is_original()
        || f.todo.as_deref() != Some("unresolved trait argument")
        || tcx.def_kind(key.id) != DefKind::Fn
        || tcx.generics_of(key.id).count() != 1
        || !pure_input(f)
        || !f.calls.is_empty()
        || f.generics.len() != 3
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(key.id.as_local()?);
    let [param] = body.params else { return None };
    let tail = direct_tail(body.value)?;
    let ExprKind::Call(fun, [arg]) = tail.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(target, args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let args = args.skip_binder();
    if !target.is_local()
        || target == key.id
        || tcx.def_kind(target) != DefKind::Fn
        || args.len() != 2
        || !args[1].as_type()?.is_param(0)
        || !matches!(arg.kind, ExprKind::Path(..))
        || local_path_binding(check, arg)? != binding_of_pattern(param.pat)?
        || !matches!(fun.kind, ExprKind::Path(..))
        || !check.expr_adjustments(fun).is_empty()
        || !check.expr_adjustments(tail).is_empty()
        || check.expr_adjustments(arg).iter().any(|a| {
            !matches!(
                a.kind,
                Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)
                    | Adjust::Borrow(ty::adjustment::AutoBorrow::Ref(..))
            )
        })
    {
        return None;
    }
    let callee = Key::original(target);
    let g = program.functions.get(&callee)?;
    if g.todo.is_some()
        || !pure_input(g)
        || g.generics.len() != 5
        || program.functions.values().any(|caller| {
            caller.todo.is_none() && caller.calls.iter().any(|call| call.target == key)
        })
    {
        return None;
    }
    let sig = normalized_signature(tcx, key).ok()?;
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let resolved = tcx
        .try_normalize_erasing_regions(env, tcx.fn_sig(target).instantiate(tcx, args))
        .ok()?;
    let resolved = tcx.instantiate_bound_regions_with_erased(resolved);
    if resolved.inputs_and_output != sig.inputs_and_output
        || !matches!(sig.inputs(), [t] if matches!(t.kind(),
            ty::Ref(_, inner, hir::Mutability::Not) if inner.is_param(0)))
        || program.types.borrowed(sig.output())
    {
        return None;
    }
    let ty::Adt(buffer, fields) = *sig.output().kind() else {
        return None;
    };
    let wrapper = args[0].as_type()?;
    let ty::Adt(constructor, parts) = *wrapper.kind() else {
        return None;
    };
    let element = parts.first()?.as_type()?;
    if !buffer.did().is_local()
        || !buffer.is_struct()
        || fields.len() != 2
        || !constructor.did().is_local()
        || !constructor.is_struct()
        || parts.len() != 1
        || fields[0].as_type()? != wrapper
        || program.types.vec_element(fields[1].as_type()?)? != element
        || !tcx.type_is_copy_modulo_regions(env, wrapper)
        || !tcx.type_is_copy_modulo_regions(env, element)
    {
        return None;
    }
    let (path, 0) = NestedProjection::from_type(element)? else {
        return None;
    };
    let (None, leaf) = f.nested_projections.get(&element)? else {
        return None;
    };
    // args[1] is the wrapper's only parameter. The same chain of
    // associated DefIds over callee parameter 1 therefore names its leaf.
    let (_, (None, inner)) = g
        .nested_projections
        .iter()
        .find(|(term, _)| NestedProjection::from_type(**term) == Some((path, 1)))?
    else {
        return None;
    };
    let [output_item, result, input_item, source, nested] = g.generics.as_slice() else {
        return None;
    };
    let [item, input, digit] = f.generics.as_slice() else {
        return None;
    };
    let output = head(result);
    let parameter = tcx.generics_of(target).param_at(0, tcx);
    if output != type_param_name(parameter.name, 0)
        || !matches!(g.projection_sources.get(head(output_item)), Some((_, 0, assoc)) if *assoc == path.second)
        || !matches!(g.projection_sources.get(head(input_item)), Some((_, 1, assoc)) if *assoc == path.first)
        || !matches!(f.projection_sources.get(head(item)), Some((_, 0, assoc)) if *assoc == path.first)
        || head(source) != g.params[0].1
        || head(input) != f.params[0].1
        || head(nested) != inner
        || head(digit) != leaf
        || f.generics.iter().any(|generic| head(generic) == output)
    {
        return None;
    }
    let record = program.types.name(buffer.did()).ok()?;
    let exact = program.types.name(constructor.did()).ok()?;
    let concrete = format!("{exact}<{leaf}>");
    if f.output != format!("{record}<{concrete}, Vec<{leaf}>>")
        || g.output != format!("{record}<{output}, Vec<{}>>", head(output_item))
    {
        return None;
    }
    let rename = [
        (head(output_item).into(), leaf.clone()),
        (head(input_item).into(), head(item).into()),
        (head(source).into(), head(input).into()),
        (inner.clone(), leaf.clone()),
    ];
    let mut generics = vec![head(item).to_owned(), head(input).to_owned(), leaf.clone()];
    for declaration in &g.generics {
        let replaced = replace_type_tokens(declaration, &rename);
        let (param, bounds) = replaced.split_once(": ")?;
        for bound in bounds.split(" + ") {
            ensure_generic_bound(&mut generics, param, bound);
        }
    }
    if generics.len() != 4 {
        return None;
    }
    let marker = format!("BaExactResult_{}", f.name);
    ensure_generic_bound(&mut generics, output, &format!("{marker}<{leaf}>"));
    let implementation = format!(
"pub trait {marker}<BaElement> {{
    fn reveal(move input: {record}<Self, Vec<BaElement>>) -> {record}<{exact}<BaElement>, Vec<BaElement>> from {{ input }}
}}
impl<BaElement: Copy + std.Storable> {marker}<BaElement> for {exact}<BaElement> {{
    fn reveal(move input: {record}<Self, Vec<BaElement>>) -> {record}<{exact}<BaElement>, Vec<BaElement>> {{ move input }}
}}");
    let types = g
        .generics
        .iter()
        .map(|d| replace_type_tokens(head(d), &rename))
        .collect::<Vec<_>>()
        .join(", ");
    let code = format!(
        "{{\n    let value = {}<{types}>({})\n    {marker}.reveal<{output}>(move value)\n}}",
        g.name, f.params[0].0
    );
    Some(Forward {
        callee,
        generics,
        code,
        marker,
        implementation,
    })
}

// Copy the final bounds, including any view or nested operations inferred
// from the callee body. Existing concrete instances keep their Rust dispatch.
pub(super) fn finish<'tcx>(
    program: &mut Program<'tcx>,
    ids: &[Key<'tcx>],
    bodies: &mut HashMap<Key<'tcx>, String>,
) {
    for &key in ids {
        let Some(plan) = prove(program, key) else {
            continue;
        };
        let f = program.functions.get_mut(&key).unwrap();
        f.generics = plan.generics;
        f.calls.push(Call {
            target: plan.callee,
            handles_error: false,
            origins: vec![Some(0)],
        });
        f.todo = None;
        program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(plan.marker, plan.implementation);
        bodies.insert(key, plan.code);
    }
}
