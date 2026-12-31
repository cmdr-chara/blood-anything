//! A static visitor operation consumes only a loan, not an instance of
//! its result type. A forwarding call fixing that type can therefore
//! supply the operation separately. Retain the original generic entry
//! points for callers that already implement the operation on the result.
use super::*;

type Rename = (String, String);
type Forwards<'tcx> = HashMap<Key<'tcx>, Vec<(Key<'tcx>, Vec<Rename>)>>;

fn replace_call(body: &str, old: &str, new: &str) -> Option<String> {
    let (left, right) = body.split_once(old)?;
    if right.contains(old)
        || !storage::words(body).iter().any(|(at, _)| *at == left.len())
        || storage::mentions(body, "BaInput")
    {
        return None;
    }
    Some(format!("{left}{new}{right}"))
}

fn forward<'tcx>(
    edges: &Forwards<'tcx>,
    program: &Program<'tcx>,
    bounds: &HashMap<Key<'tcx>, Vec<Rename>>,
    key: Key<'tcx>,
    body: &str,
) -> Option<(Key<'tcx>, String, Vec<Rename>)> {
    let mut loans = edges
        .get(&key)?
        .iter()
        .filter(|(k, _)| bounds.contains_key(k));
    let (callee, mapping) = loans.next()?;
    if loans.next().is_some() || !callee.is_original() || mapping.is_empty() {
        return None;
    }
    let name = &program.functions[callee].name;
    let args = mapping
        .iter()
        .map(|(_, arg)| arg.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let body = replace_call(
        body,
        &format!("{name}<{args}>("),
        &format!("baWithInput_{name}<{args}, BaInput>("),
    )?;
    Some((*callee, body, mapping.clone()))
}

pub(super) fn plan<'tcx>(
    program: &Program<'tcx>,
    caller: Key<'tcx>,
    bodies: &HashMap<Key<'tcx>, String>,
    bounds: &HashMap<Key<'tcx>, Vec<Rename>>,
    edges: &Forwards<'tcx>,
    detached: &HashMap<String, DefId>,
    helpers: &mut HashMap<Key<'tcx>, (String, String)>,
) -> Option<(String, String)> {
    let outer = &program.functions[&caller];
    if !caller.is_original()
        || !outer.generics.is_empty()
        || bounds.contains_key(&caller)
        || outer.error.is_none()
        || outer.params.len() != 1
        || program
            .functions
            .values()
            .any(|f| f.calls.iter().any(|c| c.target == caller))
    {
        return None;
    }
    // Only the concrete entry point gains an extra generic. No existing
    // internal call can silently miss the new argument.
    let (mut current, body, mapping) =
        forward(edges, program, bounds, caller, bodies.get(&caller)?)?;
    let [(receiver, bound)] = bounds.get(&current)?.as_slice() else {
        return None;
    };
    if rename_words(receiver, &mapping) != outer.output {
        return None;
    }
    let input = rename_words(bound, &mapping);
    let name = bound.split_once('<')?.0;
    let owner = *detached.get(name)?;
    let owner_name = trait_name(program.types.tcx, owner);
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    loop {
        if !seen.insert(current) {
            return None;
        }
        let f = &program.functions[&current];
        let [(result, loan)] = bounds.get(&current)?.as_slice() else {
            return None;
        };
        let original = bodies.get(&current)?;
        if result != &f.output
            || loan.split_once('<')?.0 != name
            || f.operations.iter().any(|op| op.owner == owner)
            || !f.loan_operations.is_empty()
            || !f.state_methods.is_empty()
            || f.generics.iter().any(|g| g.starts_with("BaInput"))
            || program
                .global_names
                .contains(&format!("baWithInput_{}", f.name))
        {
            return None;
        }
        let mut generics = f.generics.clone();
        let param = generics
            .iter_mut()
            .find(|g| g.split(':').next() == Some(result))?;
        // Never erase a second operation or an independent requirement.
        if *param != format!("{result}: {owner_name} + {loan}") {
            return None;
        }
        *param = result.clone();
        generics.push(format!("BaInput: {loan}"));
        let head = format!("priv fn baWithInput_{}<{}>", f.name, generics.join(", "));
        if let Some(inner) = replace_call(
            original,
            &format!("{name}.invoke<{result}>("),
            &format!("{name}.invoke<BaInput>("),
        ) {
            pending.push((current, (head, inner)));
            break;
        }
        let (next, inner, renames) = forward(edges, program, bounds, current, original)?;
        let [(output, requirement)] = bounds.get(&next)?.as_slice() else {
            return None;
        };
        if &rename_words(output, &renames) != result || &rename_words(requirement, &renames) != loan
        {
            return None;
        }
        pending.push((current, (head, inner)));
        current = next;
    }
    helpers.extend(pending);
    Some((format!("BaInput: {input}"), body))
}
