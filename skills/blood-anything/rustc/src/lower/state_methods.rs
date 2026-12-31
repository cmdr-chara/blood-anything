use super::*;
use std::collections::BTreeMap;
mod writeback;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Storage {
    Loan,
    Owned,
    Writeback,
    Buffered(usize),
}

// A dependency can accept a generic by-value argument instantiated with
// either &mut L or an affine wrapper of &mut L. These are distinct Rust
// operations even though their Blood parameters both borrow the same L.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct LoanOperation {
    receiver: String,
    original_bound: String,
    name: String,
    host: String,
    error: String,
    storage: Storage,
}

impl LoanOperation {
    pub(super) fn writeback_for(&self, receiver: &str) -> bool {
        self.storage == Storage::Writeback && self.receiver == receiver
    }

    // A buffered formatter can invoke the same operation on distinct
    // carriers. Blood allows a trait only once per generic parameter.
    pub(crate) fn provider(&self) -> String {
        match self.storage {
            Storage::Buffered(i) => format!("BaProvider{i}"),
            _ => "BaProvider".into(),
        }
    }

    pub(crate) fn dispatch_bound(&self) -> String {
        format!(
            "{}<{}, {}, {}>",
            self.name, self.receiver, self.host, self.error
        )
    }

    // The operation is required of the dispatch witness. A receiver used
    // only here need not additionally implement unrelated dependency calls.
    pub(crate) fn relax_receiver(&self, generics: &mut [String]) {
        for declaration in generics {
            if declaration == &format!("{}: {}", self.receiver, self.original_bound) {
                declaration.clone_from(&self.receiver);
            }
        }
    }
}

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

// Rebind the two arguments of an inherited default on a generic receiver.
// Concrete calls still require a specialization verified by rustc.
fn method_arguments(site: ty::GenericArgsRef<'_>) -> Option<String> {
    if site.len() != 2 || site.types().count() != 2 {
        return None;
    }
    let (ty::Param(f), ty::Param(w)) = (site.type_at(0).kind(), site.type_at(1).kind()) else {
        return None;
    };
    Some(format!(
        "{}, {}",
        type_param_name(f.name, f.index),
        type_param_name(w.name, w.index)
    ))
}

pub(super) fn dispatch_arguments<'tcx>(
    program: &Program<'tcx>,
    key: Key<'tcx>,
    site: ty::GenericArgsRef<'tcx>,
) -> Option<String> {
    let target = program.functions.get(&key)?;
    if !key.is_original()
        || target.state_input
        || target.state_output
        || !target.loan_operations.is_empty()
        || target.state_methods.is_empty()
    {
        return None;
    }
    let tcx = program.types.tcx;
    let owner = tcx.trait_of_assoc(key.id)?;
    let declared = method_arguments(ty::GenericArgs::identity_for_item(tcx, key.id))?;
    if target.state_methods.iter().any(|(bound, method)| {
        method.owner != owner || *bound != format!("{}<{declared}>", method.name)
    }) {
        return None;
    }
    method_arguments(site)
}

impl<'tcx> Lower<'_, 'tcx> {
    // A default can call another overridable method on the same Self and
    // writer. Bind those operations to the same witness at every call.
    pub(super) fn default_state_dispatch(
        &self,
        owner: DefId,
        site: ty::GenericArgsRef<'tcx>,
    ) -> bool {
        self.key.is_original()
            && self.tcx.trait_of_assoc(self.id) == Some(owner)
            && self.tcx.generics_of(self.id).count() == 2
            && site == ty::GenericArgs::identity_for_item(self.tcx, self.id)
            && self.program.functions[&self.key]
                .effects
                .mutable
                .contains(&0)
            && self.program.functions[&self.key]
                .effects
                .mutable
                .contains(&1)
    }

    // A method on an exclusive loan (or its single-field owner) can pass
    // it to a dependency operation directly without splitting a state tag.
    pub(super) fn direct_loan_method(&self) -> bool {
        let tcx = self.tcx;
        if !self.key.is_original()
            || !tcx.opt_associated_item(self.id).is_some_and(|item| {
                item.is_method() && item.trait_item_def_id().is_some_and(|id| !id.is_local())
            })
        {
            return false;
        }
        let Ok(sig) = normalized_signature(tcx, self.key) else {
            return false;
        };
        let [input, .., last] = sig.inputs() else {
            return false;
        };
        input.has_non_region_param()
            && matches!(last.kind(), ty::Ref(_, t, hir::Mutability::Not) if matches!(t.kind(),ty::Param(_)))
            && (matches!(input.kind(),ty::Ref(_, t, hir::Mutability::Mut) if t.is_adt())
                || crate::types::loan_wrapper_inner(tcx, *input).is_some())
            && result_parts(tcx, sig.output()).is_some_and(|(ok, _)| ok.is_unit())
    }

    // Move the last binding only for the block's tail expression. It would
    // drop first on exit, and the unit result cannot retain the reborrow.
    pub(super) fn local_loan(&self, e: &Expr<'tcx>, args: &[&Expr<'tcx>]) -> bool {
        let [_, argument] = args else { return false };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = argument.kind else {
            return false;
        };
        let Some(key) = self.expr_local(place) else {
            return false;
        };
        if !self.key.is_original() || !self.result_exits.contains(&e.hir_id) {
            return false;
        }
        let Some(local) = self.id.as_local() else {
            return false;
        };
        let body = self.tcx.hir_body_owned_by(local);
        let E::Block(block, None) = body.value.kind else {
            return false;
        };
        let Some(stmt) = block.stmts.last() else {
            return false;
        };
        let StmtKind::Let(binding) = stmt.kind else {
            return false;
        };
        let ty = self.check.expr_ty(place);
        let ty::Adt(def, params) = *ty.kind() else {
            return false;
        };
        let Ok(sig) = normalized_signature(self.tcx, self.key) else {
            return false;
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let owned = &self.program.functions[&self.key].owned;
        block.expr.is_some_and(|tail| tail.hir_id == e.hir_id)
            && matches!(binding.pat.kind, PatKind::Binding(hir::BindingMode::MUT, id, _, None) if id == key)
            && binding
                .init
                .is_some_and(|init| self.check.expr_ty(init) == ty)
            && !self.origins.contains_key(&key)
            && !self.bindings.contains_key(&key)
            && ty.has_non_region_param()
            && def.is_struct()
            && def.did().is_local()
            && !def.has_dtor(self.tcx)
            && def.all_fields().all(|field| {
                let field_ty = field.ty(self.tcx, params).skip_normalization();
                if field_ty.has_aliases() {
                    return false;
                }
                !field_ty.needs_drop(self.tcx, env)
                    || owned
                        .iter()
                        .any(|&index| sig.inputs().get(index) == Some(&field_ty))
            })
            && crate::types::loan_wrapper_inner(self.tcx, ty).is_none()
            && self.check.expr_adjustments(argument).is_empty()
    }

    pub(super) fn loan_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
    ) -> Code {
        let tcx = self.tcx;
        let [receiver, argument] = args else {
            return Err("external loan operation arity".into());
        };
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if sig.safety().is_unsafe()
            || site.len() != 2
            || site.types().count() != 2
            || track_caller(tcx, method)
            || !matches!(sig.inputs(), [r, a] if matches!(r.kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == tcx.types.self_param)
                && matches!(a.kind(), ty::Param(p) if p.index == 1))
        {
            return Err("external loan operation signature".into());
        }
        let ty::Param(p) = site.type_at(0).kind() else {
            return Err("external loan receiver".into());
        };
        let Some((ok, error)) = result_parts(tcx, self.check.expr_ty(e)) else {
            return Err("external loan result".into());
        };
        if !ok.is_unit()
            || error.has_non_region_param()
            || !matches!(receiver.kind, E::Path(_))
            || self.check.expr_adjustments(receiver).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            || !matches!(self.check.expr_ty(receiver).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == site.type_at(0))
        {
            return Err("indirect loan operation".into());
        }
        let actual = site.type_at(1);
        let f = &self.program.functions[&self.key];
        let (host, kind, mut base) = match *actual.kind() {
            ty::Ref(_, host, hir::Mutability::Mut) => {
                (host, "Ref".to_string(), argument.peel_borrows())
            }
            ty::Adt(def, _)
                if !f.state_mut
                    && let Some(host) = crate::types::loan_wrapper_inner(tcx, actual)
                    && self.check.expr_ty(argument) == actual =>
            {
                (host, self.program.types.name(def.did())?, *argument)
            }
            ty::Adt(def, _)
                if let Some(host) = crate::types::loan_wrapper_inner(tcx, actual)
                    && let E::Struct(_, [field], hir::StructTailExpr::None) = argument.kind =>
            {
                (host, self.program.types.name(def.did())?, field.expr)
            }
            _ => return Err("opaque loan operation argument".into()),
        };
        while let E::Unary(UnOp::Deref, inner) = base.kind {
            if !self.check.expr_ty(inner).is_ref() {
                return Err("overloaded loan dereference".into());
            }
            base = inner;
        }
        let same_loan = if f.state_mut {
            matches!(base.kind, E::Path(ref path) if matches!(self.check.qpath_res(path,base.hir_id), Res::Local(id)
                if self.bindings.get(&id) == Some(&f.params[0].0)))
        } else {
            self.state_owner(base)
                && f.effects.mutable.contains(&0)
                && tcx.erase_and_anonymize_regions(self.check.expr_ty(base))
                    == tcx.erase_and_anonymize_regions(actual)
                && (self.check.expr_ty(base).peel_refs() == host
                    || crate::types::loan_wrapper_inner(tcx, self.check.expr_ty(base))
                        == Some(host))
        };
        let (loan, owns_local) = if same_loan && self.ty(host)? == f.params[0].1 {
            (f.params[0].0.clone(), false)
        } else if self.local_loan(e, args) && self.check.expr_ty(base) == host {
            (self.expr(base)?, true)
        } else {
            return Err("unrelated external loan".into());
        };
        let name = format!("BaLoan_{}_{kind}", self.program.types.external_name(method));
        let operation = LoanOperation {
            original_bound: crate::types::trait_name(tcx, tcx.parent(method)),
            name: name.clone(),
            receiver: type_param_name(p.name, p.index),
            host: self.ty(host)?,
            error: self.ty(error)?,
            storage: if owns_local {
                Storage::Owned
            } else {
                Storage::Loan
            },
        };
        let value = self.expr(receiver)?;
        let call = if owns_local {
            format!(
                "{name}_owned<{}, {}, {}, BaProvider>({value}, move {loan})",
                operation.receiver, operation.host, operation.error
            )
        } else {
            format!("{name}.run<BaProvider>({value}, mut {loan})")
        };
        self.loan_operations.insert(operation);
        Ok(call)
    }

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
        let parameters = method_arguments(site).ok_or("indirect state method parameters")?;
        let default = self
            .program
            .functions
            .get(&Key::original(method))
            .ok_or("missing method default")?;
        let name = format!("BaMethod_{}", default.name);
        let bound = format!("{name}<{parameters}>");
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
            } else if matches!(arg.kind, E::Lit(_))
                || (self.check.expr_ty(arg).is_bool() && self.expr_local(arg).is_some())
                || matches!(arg.kind, E::Binary(op, left, right) if op.node == hir::BinOpKind::Eq
                    && matches!(left.kind, E::Unary(UnOp::Deref, inner) if self.check.expr_ty(inner).is_ref()
                        && matches!(inner.kind,E::Path(_)))
                    && matches!(right.kind,E::Path(_)))
            {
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
pub(crate) fn propagate_state_methods<'tcx>(
    program: &mut Program<'tcx>,
    ids: &[Key<'tcx>],
    edges: &[(Key<'tcx>, Key<'tcx>, ty::GenericArgsRef<'tcx>)],
) {
    loop {
        let mut changed = false;
        for &(caller, callee, site) in edges {
            let Some(args) = dispatch_arguments(program, callee, site) else {
                continue;
            };
            let target = &program.functions[&callee];
            if target.todo.is_some()
                || !program.functions[&caller]
                    .calls
                    .iter()
                    .any(|call| call.target == callee)
            {
                continue;
            }
            let methods = target
                .state_methods
                .values()
                .map(|method| (format!("{}<{args}>", method.name), method.clone()))
                .collect::<Vec<_>>();
            let f = program.functions.get_mut(&caller).unwrap();
            let old = f.state_methods.len();
            f.state_methods.extend(methods);
            changed |= old != f.state_methods.len();
        }
        for &key in ids {
            let function = &program.functions[&key];
            if function.todo.is_some() || !(function.state_input || function.state_output) {
                continue;
            }
            let mut methods = BTreeMap::new();
            let mut operations = BTreeSet::new();
            let mut required = Vec::new();
            for call in &function.calls {
                let callee = &program.functions[&call.target];
                if callee.state_input || callee.state_output {
                    methods.extend(callee.state_methods.clone());
                }
                if callee.state_mut {
                    for declaration in &callee.generics {
                        if let Some((name, _)) = declaration.split_once(':')
                            && function.generics.iter().any(|g| g == name)
                        {
                            required.push(declaration.clone());
                        }
                    }
                    for mut operation in callee.loan_operations.clone() {
                        if let Some(i) = callee
                            .params
                            .iter()
                            .position(|(_, ty)| ty == &operation.receiver)
                            && let Some(&Some(index)) = call.origins.get(i)
                        {
                            if let Some((_, ty)) = function.params.get(index) {
                                operation.receiver.clone_from(ty);
                            }
                        }
                        operations.insert(operation);
                    }
                }
            }
            let f = program.functions.get_mut(&key).unwrap();
            for declaration in required {
                if let Some((name, _)) = declaration.split_once(':')
                    && let Some(g) = f.generics.iter_mut().find(|g| **g == name)
                {
                    *g = declaration;
                    changed = true;
                }
            }
            let old = f.state_methods.len() + f.loan_operations.len();
            f.loan_operations.extend(operations);
            f.state_methods.extend(methods);
            changed |= old != f.state_methods.len() + f.loan_operations.len();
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
    let mut external = HashSet::new();
    let mut owned = HashSet::new();
    let mut available = HashMap::<DefId, HashSet<String>>::new();
    for key in ids {
        let f = &program.functions[key];
        if f.todo.is_some() {
            continue;
        }
        for operation in &f.loan_operations {
            let name = &operation.name;
            if external.insert(name) {
                definitions.push(format!("pub trait {name}<V, L, E> {{ fn run(value: V, mut loan: L) -> std.Result<(), E> }}"));
            }
            // A local containing immutable views is not a writable place in
            // Blood. Move its final use to an owned parameter and reborrow
            // there. The provider still only receives the exclusive loan.
            if operation.storage == Storage::Owned && owned.insert(name) {
                definitions.push(format!(
                    "fn {name}_owned<V, L, E, P: {name}<V, L, E>>(value: V, move local: L) -> std.Result<(), E> {{\n    {name}.run<P>(value, mut local)\n}}"
                ));
            }
            if matches!(operation.storage, Storage::Writeback | Storage::Buffered(_)) && owned.insert(name) {
                definitions.push(format!(
                    "fn {name}_restore<V, L, E, P: {name}<V, L, E>>(value: V, move local: L) -> (L, std.Result<(), E>) {{\n    let result = {name}.run<P>(value, mut local)\n    (move local, move result)\n}}"
                ));
            }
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
