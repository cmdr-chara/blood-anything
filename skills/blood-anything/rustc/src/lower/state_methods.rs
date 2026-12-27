use super::*;
use std::collections::BTreeMap;

// Blood traits cannot contain generic methods. Give each used method its
// own trait over the receiver and argument, with a type-only witness so an
// override can be chosen without wrapping or copying the borrowed places.
#[derive(Clone)]
pub(crate) struct StateMethod {
    owner: DefId,
    method: DefId,
    name: String,
    result: String,
    flag: bool,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn state_method(
        &mut self,
        owner: DefId,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
    ) -> Code {
        let tcx = self.tcx;
        let sig = normalized_signature(tcx, Key::original(method))?;
        let [receiver, writer, rest @ ..] = sig.inputs() else {
            return Err("state operation arity".into());
        };
        let Some((ok, error)) = result_parts(tcx, sig.output()) else {
            return Err("state operation result".into());
        };
        if !ok.is_unit()
            || error.has_non_region_param()
            || sig.safety().is_unsafe()
            || tcx.generics_of(owner).count() != 1
            || site.len() != 2
            || args.len() != sig.inputs().len()
            || !matches!(*receiver.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == tcx.types.self_param)
            || !matches!(*writer.kind(), ty::Ref(_, t, hir::Mutability::Mut)
                if matches!(t.kind(), ty::Param(p) if p.index == 1))
            || !(rest.is_empty() || rest == [tcx.types.bool])
        {
            return Err("unsupported state method signature".into());
        }
        let (ty::Param(f), ty::Param(w)) = (site.type_at(0).kind(), site.type_at(1).kind()) else {
            return Err("indirect state method parameters".into());
        };
        let receiver = type_param_name(f.name, f.index);
        let writer = type_param_name(w.name, w.index);
        let default = self
            .program
            .functions
            .get(&Key::original(method))
            .ok_or("missing method default")?;
        let name = format!("BaMethod_{}", default.name);
        let bound = format!("{name}<{receiver}, {writer}>");
        let result = format!("std.Result<(), {}>", self.ty(error)?);
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            if index < 2 {
                let mut place = arg.peel_borrows();
                while let E::Field(base, _) = place.kind {
                    if self
                        .check
                        .expr_adjustments(base)
                        .iter()
                        .any(|adj| !matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
                    {
                        return Err("overloaded field projection".into());
                    }
                    place = base;
                }
                if !matches!(place.kind, E::Path(ref p) if matches!(self.check.qpath_res(p, place.hir_id), Res::Local(_)))
                {
                    return Err("computed state loan place".into());
                }
                values.push(format!("mut {}", self.expr(arg)?));
            } else if matches!(arg.kind, E::Lit(_)) {
                values.push(self.expr(arg)?);
            } else {
                return Err("computed state method argument".into());
            }
        }
        self.state_methods.insert(
            bound,
            StateMethod {
                owner,
                method,
                name: name.clone(),
                result,
                flag: !rest.is_empty(),
            },
        );
        Ok(format!("{name}.run<BaDispatch>({})", values.join(", ")))
    }
}

// Split loans may only be forwarded with the same referent. Restrict these
// edges to identical generic declarations so the witness remains in scope.
pub(crate) fn propagate_state_methods<'tcx>(program: &mut Program<'tcx>, ids: &[Key<'tcx>]) {
    loop {
        let mut changed = false;
        for &key in ids {
            let function = &program.functions[&key];
            if function.todo.is_some() || !(function.state_input || function.state_output) {
                continue;
            }
            let mut methods = BTreeMap::new();
            for call in &function.calls {
                methods.extend(program.functions[&call.target].state_methods.clone());
            }
            let f = program.functions.get_mut(&key).unwrap();
            let old = f.state_methods.len();
            f.state_methods.extend(methods);
            changed |= old != f.state_methods.len();
        }
        if !changed {
            break;
        }
    }
}

pub(crate) fn emit_state_methods<'tcx>(
    program: &mut Program<'tcx>,
    ids: &[Key<'tcx>],
    definitions: &mut Vec<String>,
) {
    let tcx = program.types.tcx;
    let mut emitted = HashSet::new();
    let mut available = HashMap::<DefId, HashSet<String>>::new();
    for key in ids {
        let f = &program.functions[key];
        if f.todo.is_some() {
            continue;
        }
        for method in f.state_methods.values() {
            if !emitted.insert(method.method) {
                continue;
            }
            if emitted.len() == 1 {
                definitions.push("pub struct BaWitness<F, W> {}".into());
            }
            let name = &method.name;
            let result = &method.result;
            let flag = if method.flag { ", flag: bool" } else { "" };
            let extra = if method.flag { ", flag" } else { "" };
            definitions.push(format!(
                "pub trait {name}<F, W> {{ fn run(mut receiver: F, mut writer: W{flag}) -> {result} }}"
            ));
            for (imp, ty, implementor) in program.witness_impls(method.owner) {
                if !ty.is_adt() {
                    continue;
                }
                let target = tcx
                    .impl_item_implementor_ids(imp)
                    .get(&method.method)
                    .copied()
                    .unwrap_or(method.method);
                let Some(body) = program.functions.get(&Key::original(target)) else {
                    continue;
                };
                let default = target == method.method;
                if body.todo.is_some()
                    || !body.effects.needs.is_empty()
                    || body.error.is_none()
                    || body.effects.fails.len() != 1
                    || body.generics.len() != 1 + usize::from(default)
                    || body.effects.mutable != BTreeSet::from([0, 1])
                    || body.erased_borrows
                    || body.params.len() != 2 + usize::from(method.flag)
                    || body.caller_context.is_some()
                    || body.error_value
                    || !body.state_methods.is_empty()
                {
                    continue;
                }
                let declaration = body.generics.last().unwrap();
                let writer = declaration.split(':').next().unwrap().trim();
                let args = if default {
                    format!("{implementor}, {writer}")
                } else {
                    writer.to_owned()
                };
                let call = format!("{}<{args}>(mut receiver, mut writer{extra})", body.name);
                available
                    .entry(method.method)
                    .or_default()
                    .insert(implementor.clone());
                definitions.push(format!(
                    "impl<{declaration}> {name}<{implementor}, {writer}> for BaWitness<{implementor}, {writer}> {{\n    fn run(mut receiver: {implementor}, mut writer: {writer}{flag}) -> {result} {{\n        match (try {call}) {{ .Ok(v) => .Ok(v), .Err(e) => .Err(e.value) }}\n    }}\n}}"
                ));
            }
        }
    }
    for key in ids {
        let f = program.functions.get_mut(key).unwrap();
        let Some(first) = f.state_methods.values().next() else {
            continue;
        };
        if f.todo.is_none()
            && !available.get(&first.method).is_some_and(|choices| {
                choices.iter().any(|ty| {
                    f.state_methods
                        .values()
                        .all(|m| available.get(&m.method).is_some_and(|set| set.contains(ty)))
                })
            })
        {
            f.todo = Some("missing common state method implementation".into());
        }
    }
}
