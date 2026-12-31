//! Grouped reductions whose receiver owns the remaining iterator and builder.
//! Prove the entire effectful step, including the absent-key branch. Dispatch
//! through a mutable witness in generic Blood and a checked fn in instances.
use super::entry_fold::{by_value, declare_entry_key};
use super::*;
use hir::ExprKind as E;
use rustc_span::sym;

mod minmax;

#[derive(Clone, Copy, PartialEq)]
enum Selection {
    Min,
    Max,
    Both(DefId),
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Aggregate,
    Collect,
    Reduce,
    Binary(Binary),
    FoldWith,
    Fold,
    Compare {
        select: Selection,
    },
    Order {
        select: Selection,
        projection: Option<ty::ParamTy>,
    },
}

impl Step {
    fn extrema(self) -> Option<DefId> {
        match self {
            Self::Compare {
                select: Selection::Both(id),
            }
            | Self::Order {
                select: Selection::Both(id),
                ..
            } => Some(id),
            _ => None,
        }
    }

    fn retains_item(self) -> bool {
        matches!(
            self,
            Self::Reduce | Self::Binary(_) | Self::Compare { .. } | Self::Order { .. }
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Binary {
    Add,
    Mul,
}

impl Binary {
    fn lang_item(self) -> crate::LangItem {
        match self {
            Self::Add => crate::LangItem::Add,
            Self::Mul => crate::LangItem::Mul,
        }
    }

    fn witness(self) -> &'static str {
        match self {
            Self::Add => "BaGroupAdd",
            Self::Mul => "BaGroupMul",
        }
    }

    fn apply(self, generic: bool, checked: bool) -> String {
        if generic {
            return format!("{}.combine(old, value)", self.witness());
        }
        match (self, checked) {
            (Self::Add, true) => "old + value".into(),
            (Self::Mul, true) => "old * value".into(),
            (Self::Add, false) => "old.wrapping_add(value)".into(),
            (Self::Mul, false) => "old.wrapping_mul(value)".into(),
        }
    }
}

pub(crate) struct GroupFold {
    step: Step,
    receiver: String,
    cursor: String,
    key: String,
    value: String,
    output: String,
    ordering: Option<String>,
    projected: Option<String>,
    generic: bool,
}

impl GroupFold {
    pub(super) fn represents_operator(&self, tcx: TyCtxt<'_>, id: DefId) -> bool {
        matches!(self.step, Step::Binary(op) if tcx.is_lang_item(id, op.lang_item()))
    }

    pub(super) fn signature(&self, f: &mut Function<'_>) {
        let (k, v, r) = (&self.key, &self.value, &self.output);
        f.owned.insert(0);
        f.params.push(("this".into(), self.receiver.clone()));
        f.output = format!("Map<{k}, {r}>");
        if let Step::Order { projection, .. } = self.step {
            let bound = if self.step.extrema().is_some() {
                "BaGroupLess"
            } else {
                "BaGroupOrder"
            };
            if self.generic {
                f.generics.push("K: Copy + Eq + Hash + BaEntryKey".into());
                if projection.is_some() {
                    f.generics.extend([
                        "V: Copy".into(),
                        format!("C: Copy + {bound}"),
                        "F: Copy + BaFnMutRR<K, V, C>".into(),
                    ]);
                    f.owned.insert(1);
                    f.params.push(("project".into(), "F".into()));
                } else {
                    f.generics.push(format!("V: Copy + {bound}"));
                }
            } else if let Some(result) = &self.projected {
                f.params
                    .push(("project".into(), format!("fn({k}, {v}) -> {result}")));
            }
            return;
        }
        if self.step == Step::Collect {
            if self.generic {
                f.generics.extend([
                    "K: Copy + Eq + Hash + BaEntryKey".into(),
                    "V: Copy".into(),
                    "R: BaGroupCollect<V>".into(),
                ]);
            }
            return;
        }
        if let Step::Binary(op) = self.step {
            if self.generic {
                f.generics.push("K: Copy + Eq + Hash + BaEntryKey".into());
                f.generics.push(format!("V: Copy + {}", op.witness()));
            }
            return;
        }
        let acc = if self.step == Step::Aggregate {
            format!("Option<{r}>")
        } else {
            r.clone()
        };
        if self.generic {
            f.generics
                .extend(["K: Copy + Eq + Hash + BaEntryKey".into(), "V: Copy".into()]);
            if self.step == Step::Fold {
                // Copy alone would not prove a side-effect-free Rust Clone.
                f.generics.push("R: Copy + BaEntryKey".into());
            } else if !self.step.retains_item() {
                f.generics.push("R: Copy".into());
            }
            if self.step == Step::Fold {
                f.owned.insert(1);
                f.params.push(("init".into(), r.clone()));
            }
            if self.step == Step::FoldWith {
                f.generics.push("I: Copy + BaGroupInit<K, V, R>".into());
                f.owned.insert(1);
                f.params.push(("init".into(), "I".into()));
            }
            if self.ordering.is_some() {
                f.generics.push("F: Copy + BaGroupCompare<K, V>".into());
            } else {
                f.generics.push(format!("F: Copy + BaGroupOp<{acc}, K, V>"));
            }
            f.owned.insert(f.params.len());
            f.params.push(("operation".into(), "F".into()));
        } else {
            if let Some(ordering) = &self.ordering {
                f.params.push((
                    "operation".into(),
                    format!("fn({k}, {v}, {v}) -> {ordering}"),
                ));
                return;
            }
            if self.step == Step::Fold {
                f.owned.insert(1);
                f.params.push(("init".into(), r.clone()));
            }
            if self.step == Step::FoldWith {
                f.params
                    .push(("init".into(), format!("fn({k}, {v}) -> {r}")));
            }
            f.params
                .push(("operation".into(), format!("fn({acc}, {k}, {v}) -> {acc}")));
        }
    }

    pub(super) fn render(&self, overflow_checks: bool) -> String {
        let op = if self.generic {
            "BaGroupOp.apply(mut operation, "
        } else {
            "operation("
        };
        let init = if self.step == Step::Fold {
            "init"
        } else if self.generic {
            "BaGroupInit.start(mut init, key, value)"
        } else {
            "init(key, value)"
        };
        let update = match self.step {
            Step::Collect => {
                let (init, append) = if self.generic {
                    (
                        "BaGroupCollect.start<R>()",
                        "BaGroupCollect.append(mut group, value)",
                    )
                } else {
                    ("[]", "group.push(value)")
                };
                format!(
                    "let group: {} = match move acc {{
            .Some(previous) => move previous,
            .None => {init}
        }}
        {append}
        result.insert(move key, move group)",
                    self.output
                )
            }
            Step::Aggregate => format!(
                "match {op}acc, key, value) {{
            .Some(next) => {{ result.insert(move key, move next) }},
            .None => {{}}
        }}"
            ),
            Step::Reduce | Step::Binary(_) => {
                let combine = if let Step::Binary(binary) = self.step {
                    binary.apply(self.generic, overflow_checks)
                } else {
                    format!("{op}old, key, value)")
                };
                format!(
                    "let next = match acc {{
            .Some(old) => {combine},
            .None => value
        }}
        result.insert(move key, move next)"
                )
            }
            Step::Compare {
                select: Selection::Both(_),
            }
            | Step::Order {
                select: Selection::Both(_),
                ..
            } => self.extrema_update(),
            Step::Order { select, projection } => {
                // Keep both calls on the same mutable witness. Rust projects
                // the saved value again for each comparison, even on ties.
                let greater = match (projection, self.generic) {
                    (None, true) => "BaGroupOrder.greater(old, value)",
                    (None, false) => "old > value",
                    (Some(_), true) => {
                        "{
                let left = BaFnMutRR.invoke(mut project, key, old)
                let right = BaFnMutRR.invoke(mut project, key, value)
                BaGroupOrder.greater(left, right)
            }"
                    }
                    (Some(_), false) => {
                        "{
                let left = project(key, old)
                let right = project(key, value)
                left > right
            }"
                    }
                };
                let (yes, no) = if select == Selection::Max {
                    ("old", "value")
                } else {
                    ("value", "old")
                };
                format!(
                    "let next = match acc {{
            .Some(old) => if {greater} {{ {yes} }} else {{ {no} }},
            .None => value
        }}
        result.insert(move key, move next)"
                )
            }
            Step::Compare { select } => {
                let compare = if self.generic {
                    "BaGroupCompare.compare(mut operation, "
                } else {
                    "operation("
                };
                let (greater, other) = if select == Selection::Max {
                    ("old", "value")
                } else {
                    ("value", "old")
                };
                format!(
                    "let next = match acc {{
            .Some(old) => match {compare}key, old, value) {{
                .Less => {other},
                .Equal => {other},
                .Greater => {greater}
            }},
            .None => value
        }}
        result.insert(move key, move next)"
                )
            }
            Step::FoldWith | Step::Fold => format!(
                "let old = match acc {{
            .Some(previous) => previous,
            .None => {init}
        }}
        let next = {op}old, key, value)
        result.insert(move key, move next)"
            ),
        };
        format!(
            "{{
    let result: Map<{}, {}> = Map.new()
    for item in move this.{} {{
        let key = item.0
        let value = item.1
        let acc = result.remove(key)
        {update}
    }}
    result
}}",
            self.key, self.output, self.cursor
        )
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<GroupFold> {
    let tcx = types.tcx;
    let &[receiver, ref callbacks @ ..] = sig.inputs() else {
        return None;
    };
    let (ty::Adt(owner, params), ty::Adt(map, args)) = (receiver.kind(), sig.output().kind())
    else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::HashMap, map.did())
        || !types.global_allocator(args)
        || !owner.did().is_local()
        || !owner.is_struct()
        || owner.has_dtor(tcx)
        || params.len() != 2
        || params.types().count() != 2
        || tcx.def_kind(key.id) != DefKind::AssocFn
        || tcx.trait_of_assoc(key.id).is_some()
    {
        return None;
    }
    let fields = &owner.non_enum_variant().fields;
    if fields.len() != 2 {
        return None;
    }
    let stream = params.type_at(0);
    let state = params.type_at(1);
    let [cursor, builder] = [
        &fields[rustc_abi::FieldIdx::from_usize(0)],
        &fields[rustc_abi::FieldIdx::from_usize(1)],
    ];
    if cursor.ty(tcx, params).skip_normalization() != stream
        || builder.ty(tcx, params).skip_normalization() != state
        || args.type_at(2) != state
    {
        return None;
    }
    let step = Proof {
        tcx,
        map: map.did(),
        cursor: cursor.name,
        builder: builder.name,
    }
    .method(key.id, 3)?;
    let item = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, key.id),
            ty::Unnormalized::new_wip(Ty::new_projection(
                tcx,
                ty::IsRigid::No,
                tcx.get_diagnostic_item(sym::IteratorItem)?,
                [stream],
            )),
        )
        .ok()?;
    let ty::Tuple(pair) = item.kind() else {
        return None;
    };
    if pair.len() != 2 || pair[0] != args.type_at(0) {
        return None;
    }
    let (k, v, r) = (pair[0], pair[1], args.type_at(1));
    let extrema = if let Some(id) = step.extrema() {
        let ty::Adt(def, params) = r.kind() else {
            return None;
        };
        if def.did() != id || params.len() != 1 || params.type_at(0) != v || def.has_dtor(tcx) {
            return None;
        }
        types.blood(r).ok()?;
        Some(types.name(id).ok()?)
    } else {
        None
    };
    if step.retains_item() && extrema.is_none() && v != r {
        return None;
    }
    let ordering = if matches!(step, Step::Compare { .. }) {
        Some(types.name(tcx.lang_items().ordering_enum()?).ok()?)
    } else {
        None
    };
    let generic = key.args.is_none();
    let projection = match step {
        Step::Order { projection, .. } => projection,
        _ => None,
    };
    let mut projected = None;
    let default = tcx.generics_of(map.did()).param_at(2, tcx);
    let random = tcx
        .type_of(default.def_id)
        .instantiate(tcx, args)
        .skip_normalization();
    let (key_name, value, output, receiver) = if generic {
        let mut inputs = vec![stream, state, k, v];
        if let Some(param) = projection {
            let &[callback] = callbacks else { return None };
            let output = Ty::new_param(tcx, param.index, param.name);
            inputs.push(output);
            let heads = [
                types.blood(k).ok()?,
                types.blood(v).ok()?,
                types.blood(output).ok()?,
            ];
            tcx.param_env(key.id).caller_bounds().find_map(|clause| {
                let reference = tcx
                    .instantiate_bound_regions_with_erased(clause.as_trait_clause()?)
                    .trait_ref;
                if reference.self_ty() != callback
                    || !tcx.is_lang_item(reference.def_id, crate::LangItem::FnMut)
                {
                    return None;
                }
                let (_, _, args) = field_callback::witness(tcx, reference)?;
                if !shared_pair(args, k, v) {
                    return None;
                }
                field_callback::bound(types, key.id, reference, &heads)
            })?;
        }
        if !step.retains_item() {
            inputs.push(r);
        }
        if step == Step::Fold {
            let &[initial, op] = callbacks else {
                return None;
            };
            if initial != r {
                return None;
            }
            inputs.push(op);
        } else {
            inputs.extend_from_slice(callbacks);
        }
        if inputs.iter().any(|t| !matches!(t.kind(), ty::Param(_)))
            || inputs.iter().collect::<HashSet<_>>().len() != inputs.len()
            || inputs.len() != tcx.generics_of(key.id).count()
        {
            return None;
        }
        let state_name = types.blood(random).ok()?;
        let _ = types.blood(receiver).ok()?;
        let receiver = format!(
            "{}<Vec<(K, V)>, {state_name}>",
            types.name(owner.did()).ok()?
        );
        declare_entry_key(types);
        let mut decls = types.witness_declarations.borrow_mut();
        if matches!(step, Step::Order { .. }) && extrema.is_some() {
            decls.entry("BaGroupLess".into()).or_insert_with(|| {
                "pub trait BaGroupLess { fn less(left: Self, right: Self) -> bool }".into()
            });
        } else if matches!(step, Step::Order { .. }) {
            decls.entry("BaGroupOrder".into()).or_insert_with(|| {
                "pub trait BaGroupOrder { fn greater(left: Self, right: Self) -> bool }".into()
            });
        }
        if step == Step::Collect {
            decls.entry("BaGroupCollect".into()).or_insert_with(|| {
                "pub trait BaGroupCollect<V> {
    fn start() -> Self
    fn append(mut group: Self, value: V)
}"
                .into()
            });
        }
        if let Step::Binary(binary) = step {
            let witness = binary.witness();
            decls.entry(witness.into()).or_insert_with(|| {
                format!("pub trait {witness} {{ fn combine(left: Self, right: Self) -> Self }}")
            });
        }
        if let Some(ordering) = &ordering {
            decls.entry("BaGroupCompare".into()).or_insert_with(|| {
                format!(
                    "pub trait BaGroupCompare<K, V> {{
    fn compare(mut operation: Self, key: K, left: V, right: V) -> {ordering}
}}"
                )
            });
        }
        decls.entry("BaGroupOp".into()).or_insert_with(|| {
            "pub trait BaGroupOp<A, K, V> {
    fn apply(mut operation: Self, acc: A, key: K, value: V) -> A
}"
            .into()
        });
        if step == Step::FoldWith {
            decls.entry("BaGroupInit".into()).or_insert_with(|| {
                "pub trait BaGroupInit<K, V, R> {
    fn start(mut init: Self, key: K, value: V) -> R
}"
                .into()
            });
        }
        (
            "K".into(),
            "V".into(),
            if let Some(name) = extrema {
                format!("{name}<V>")
            } else if step.retains_item() {
                "V".into()
            } else {
                "R".into()
            },
            receiver,
        )
    } else {
        let scalar =
            |t: Ty<'tcx>| t.is_primitive() && !t.is_str() && !wide_int(t) && types.is_copy(t);
        if let Some(param) = projection {
            let output = key.args?.type_at(param.index as usize);
            if !output.is_integral() || wide_int(output) {
                return None;
            }
            projected = Some(types.blood(output).ok()?);
        }
        let valid_output = if step == Step::Collect {
            matches!(r.kind(), ty::Adt(_, args)
                if types.vec_element(r) == Some(v) && types.global_allocator(args))
        } else {
            extrema.is_some()
                || scalar(r)
                || result_parts(tcx, r).is_some_and(|(a, b)| scalar(a) && scalar(b))
        };
        if !valid_output
            || state != random
            || !types.hash_map(sig.output())
            || types.vec_into_iter_item(stream) != Some(item)
            || stream.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
            || !matches!(k.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_))
            || !scalar(k)
            || !scalar(v)
            || !checked_pointers(tcx, step, callbacks, k, v, r)
        {
            return None;
        }
        (
            types.blood(k).ok()?,
            types.blood(v).ok()?,
            types.blood(r).ok()?,
            types.blood(receiver).ok()?,
        )
    };
    Some(GroupFold {
        step,
        receiver,
        cursor: ident(cursor.name),
        key: key_name,
        value,
        output,
        ordering,
        projected,
        generic,
    })
}

fn shared_pair<'tcx>(args: &[Ty<'tcx>], key: Ty<'tcx>, value: Ty<'tcx>) -> bool {
    let shared = |arg: Ty<'tcx>, t| matches!(arg.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == t);
    matches!(args, [a,b] if shared(*a, key) && shared(*b, value))
}

// Only shared borrows of scalar keys/values can use the snapshot fn ABI.
// An Option<Result<...>> is one ordinary value, never an early return.
fn checked_pointers<'tcx>(
    tcx: TyCtxt<'tcx>,
    step: Step,
    callbacks: &[Ty<'tcx>],
    key: Ty<'tcx>,
    value: Ty<'tcx>,
    result: Ty<'tcx>,
) -> bool {
    if step == Step::Collect {
        return callbacks.is_empty();
    }
    // A concrete user-defined operator must never become a primitive op.
    if matches!(
        step,
        Step::Binary(_)
            | Step::Order {
                projection: None,
                ..
            }
    ) {
        return callbacks.is_empty() && value.is_integral();
    }
    let Some((&op, init)) = callbacks.split_last() else {
        return false;
    };
    let shared = |arg: Ty<'tcx>, t| matches!(arg.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == t);
    if step == Step::Fold {
        if init != [result]
            || !matches!(
                result.kind(),
                ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_)
            )
        {
            return false;
        }
    } else if step == Step::FoldWith {
        let &[f] = init else { return false };
        if !matches!(f.kind(), ty::FnPtr(..)) {
            return false;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(f.fn_sig(tcx));
        if sig.output() != result || !shared_pair(sig.inputs(), key, value) {
            return false;
        }
    } else if !init.is_empty() {
        return false;
    }
    if !matches!(op.kind(), ty::FnPtr(..)) {
        return false;
    }
    let sig = tcx.instantiate_bound_regions_with_erased(op.fn_sig(tcx));
    if matches!(
        step,
        Step::Order {
            projection: Some(_),
            ..
        }
    ) {
        // Type checking ties the output of this callback to Ord::cmp's Self.
        return sig.output().is_integral() && shared_pair(sig.inputs(), key, value);
    }
    let &[acc, k, v] = sig.inputs() else {
        return false;
    };
    if matches!(step, Step::Compare { .. }) {
        return shared(acc, key)
            && shared(k, value)
            && shared(v, value)
            && sig
                .output()
                .ty_adt_def()
                .is_some_and(|a| Some(a.did()) == tcx.lang_items().ordering_enum());
    }
    if sig.output() != acc || !shared(k, key) || v != value {
        return false;
    }
    if step == Step::Aggregate {
        matches!(acc.kind(),ty::Adt(def,args) if tcx.is_diagnostic_item(sym::Option,def.did()) && args.type_at(0) == result)
    } else {
        acc == result
    }
}

struct Proof<'tcx> {
    tcx: TyCtxt<'tcx>,
    map: DefId,
    cursor: rustc_span::Symbol,
    builder: rustc_span::Symbol,
}

impl<'tcx> Proof<'tcx> {
    fn method(&self, id: DefId, depth: u8) -> Option<Step> {
        let tcx = self.tcx;
        let body = tcx.hir_body_owned_by(id.as_local()?);
        let check = tcx.typeck(id.as_local()?);
        let (receiver, callbacks) = body.params.split_first()?;
        let this = by_value(receiver.pat)?;
        let local = |e| local_path_binding(check, e);
        if let Some(tail) = direct_tail(body.value) {
            let E::MethodCall(_, recv, args, _) = tail.kind else {
                return None;
            };
            let target = check.type_dependent_def_id(tail.hir_id)?;
            if depth == 0
                || tcx.trait_of_assoc(target).is_some()
                || local(recv) != Some(this)
                || !check.expr_adjustments(recv).is_empty()
                || tcx.parent(target) != tcx.parent(id)
            {
                return None;
            }
            let step = self.method(target, depth - 1)?;
            let Some((operation, init)) = callbacks.split_last() else {
                let [action] = args else { return None };
                return match step {
                    Step::Reduce => self.binary(check, action),
                    Step::Compare { select } => self.order(check, action, select),
                    _ => None,
                };
            };
            let op = by_value(operation.pat)?;
            return match (step, args) {
                (Step::Compare { select }, [action]) if init.is_empty() => {
                    self.projected_order(check, action, op, select)
                }
                (Step::Reduce, [action]) if init.is_empty() && local(action) == Some(op) => {
                    Some(Step::Reduce)
                }
                (Step::Reduce, [action]) if init.is_empty() => self.compare(check, action, op),
                (Step::FoldWith, [create, action]) if local(action) == Some(op) => {
                    let [initial] = init else { return None };
                    let E::Closure(c) = create.kind else {
                        return None;
                    };
                    let body = tcx.hir_body(c.body);
                    let E::MethodCall(_, value, [], _) = body.value.kind else {
                        return None;
                    };
                    let method = check.type_dependent_def_id(body.value.hir_id)?;
                    (body.params.len() == 2
                        && body
                            .params
                            .iter()
                            .all(|p| matches!(p.pat.kind, PatKind::Wild))
                        && local(value) == Some(by_value(initial.pat)?)
                        && tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::Clone)
                        && tcx.item_name(method).as_str() == "clone")
                        .then_some(Step::Fold)
                }
                (Step::Aggregate, [action]) => self.adapter(check, action, op, init),
                _ => None,
            };
        }
        let E::Block(block, _) = body.value.kind else {
            return None;
        };
        let [first, second] = block.stmts else {
            return None;
        };
        let (hir::StmtKind::Let(binding), hir::StmtKind::Semi(visit)) = (first.kind, second.kind)
        else {
            return None;
        };
        let result = by_value(binding.pat)?;
        let E::Call(ctor, [builder]) = binding.init?.kind else {
            return None;
        };
        let ty::FnDef(new, _) = *check.expr_ty(ctor).kind() else {
            return None;
        };
        let E::MethodCall(_, stream, [action], _) = visit.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(visit.hir_id)?;
        let field = |e: &Expr<'_>, name| matches!(e.kind,E::Field(base,f) if f.name==name && local_path_binding(check,base)==Some(this));
        if binding.els.is_some()
            || local(block.expr?) != Some(result)
            || !matches!(ctor.kind, E::Path(_))
            || !self.inherent(new, "with_hasher")
            || check.expr_ty(binding.init?).ty_adt_def()?.did() != self.map
            || !field(builder, self.builder)
            || !field(stream, self.cursor)
            || !check.expr_adjustments(stream).is_empty()
            || !tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::Iterator)
            || tcx.item_name(method).as_str() != "for_each"
        {
            return None;
        }
        let E::Closure(closure) = action.kind else {
            return None;
        };
        let step = tcx.hir_body(closure.body);
        let [pair] = step.params else { return None };
        let PatKind::Tuple([k, v], dots) = pair.pat.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some() {
            return None;
        }
        let (k, v) = (by_value(k)?, by_value(v)?);
        let E::Block(block, _) = step.value.kind else {
            return None;
        };
        if callbacks.is_empty() {
            let [stmt] = block.stmts else { return None };
            let hir::StmtKind::Semi(extend) = stmt.kind else {
                return None;
            };
            if block.expr.is_some() {
                return None;
            }
            return self.collect(check, extend, result, k, v);
        }
        let [operation] = callbacks else { return None };
        let op = by_value(operation.pat)?;
        let [remove] = block.stmts else { return None };
        let hir::StmtKind::Let(acc) = remove.kind else {
            return None;
        };
        let E::MethodCall(_, map, [borrow], _) = acc.init?.kind else {
            return None;
        };
        let E::If(test, then, None) = strip_trivial_hir(block.expr?).kind else {
            return None;
        };
        let E::Let(cond) = strip_trivial_hir(test).kind else {
            return None;
        };
        let next = some_binding(tcx, check, cond.pat)?;
        let E::Call(fun, [old, key, value]) = cond.init.kind else {
            return None;
        };
        let E::Block(yes, _) = then.kind else {
            return None;
        };
        let [insert] = yes.stmts else { return None };
        let hir::StmtKind::Semi(insert) = insert.kind else {
            return None;
        };
        let E::MethodCall(_, dest, [index, payload], _) = insert.kind else {
            return None;
        };
        (acc.els.is_none()
            && yes.expr.is_none()
            && local(map) == Some(result)
            && local(dest) == Some(result)
            && self.inherent(check.type_dependent_def_id(acc.init?.hir_id)?, "remove")
            && self.inherent(check.type_dependent_def_id(insert.hir_id)?, "insert")
            && borrowed(check, borrow) == Some(k)
            && borrowed(check, key) == Some(k)
            && self.callback(check, cond.init)
            && local(fun) == Some(op)
            && local(old) == Some(by_value(acc.pat)?)
            && local(value) == Some(v)
            && local(index) == Some(k)
            && local(payload) == Some(next))
        .then_some(Step::Aggregate)
    }

    // A single Extend(Some(value)) on the slot returned by or_insert_with.
    // In particular, the default function must only run on a vacant entry.
    fn collect(
        &self,
        check: &TypeckResults<'tcx>,
        extend: &Expr<'tcx>,
        result: hir::HirId,
        k: hir::HirId,
        v: hir::HirId,
    ) -> Option<Step> {
        let tcx = self.tcx;
        let E::MethodCall(_, slot, [item], _) = extend.kind else {
            return None;
        };
        let E::MethodCall(_, entry, [init], _) = slot.kind else {
            return None;
        };
        let E::MethodCall(_, map, [index], _) = entry.kind else {
            return None;
        };
        let E::Call(some, [payload]) = item.kind else {
            return None;
        };
        let E::Path(ref path) = some.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, some.hir_id) else {
            return None;
        };
        let ty::FnDef(default, args) = *check.expr_ty(init).kind() else {
            return None;
        };
        let ty::Ref(_, group, hir::Mutability::Mut) = *check.expr_ty(slot).kind() else {
            return None;
        };
        let method = check.type_dependent_def_id(extend.hir_id)?;
        let owner = tcx.trait_of_assoc(method)?;
        (self.inherent(check.type_dependent_def_id(entry.hir_id)?, "entry")
            && self.inherent(check.type_dependent_def_id(slot.hir_id)?, "or_insert_with")
            && matches!(init.kind, E::Path(_))
            && tcx.is_diagnostic_item(sym::Default, tcx.trait_of_assoc(default)?)
            && tcx.item_name(default).as_str() == "default"
            && args.skip_binder().type_at(0) == group
            && matches!(group.kind(), ty::Param(_))
            && owner.krate == tcx.lang_items().iterator_trait()?.krate
            && tcx.item_name(owner).as_str() == "Extend"
            && tcx.item_name(method).as_str() == "extend"
            && check.node_args(extend.hir_id).type_at(0) == group
            && check.node_args(extend.hir_id).type_at(1) == check.expr_ty(payload)
            && tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
            && local_path_binding(check, map)? == result
            && local_path_binding(check, index)? == k
            && local_path_binding(check, payload)? == v
            && [index, payload, init, entry, item]
                .iter()
                .all(|e| check.expr_adjustments(e).is_empty()))
        .then_some(Step::Collect)
    }

    fn projected_order(
        &self,
        check: &TypeckResults<'tcx>,
        action: &Expr<'tcx>,
        op: hir::HirId,
        select: Selection,
    ) -> Option<Step> {
        let tcx = self.tcx;
        let E::Closure(closure) = action.kind else {
            return None;
        };
        let body = tcx.hir_body(closure.body);
        let [key, left, right] = body.params else {
            return None;
        };
        let cmp = strip_trivial_hir(body.value);
        let E::MethodCall(_, a, [borrow], _) = cmp.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, b) = borrow.kind else {
            return None;
        };
        let ty::Param(param) = *check.expr_ty(a).kind() else {
            return None;
        };
        let method = check.type_dependent_def_id(cmp.hir_id)?;
        if !tcx.is_diagnostic_item(sym::Ord, tcx.trait_of_assoc(method)?)
            || tcx.item_name(method).as_str() != "cmp"
            || !check.expr_adjustments(action).is_empty()
            || !virtual_input::builtin_reborrow(check.expr_adjustments(borrow))
            || !virtual_input::builtin_reborrow(check.expr_adjustments(a))
            || !check.expr_adjustments(b).is_empty()
            || check.expr_ty(a) != check.expr_ty(b)
        {
            return None;
        }
        for (call, item) in [(a, left), (b, right)] {
            let E::Call(f, [k, v]) = call.kind else {
                return None;
            };
            if !self.callback(check, call)
                || local_path_binding(check, f)? != op
                || local_path_binding(check, k)? != by_value(key.pat)?
                || local_path_binding(check, v)? != by_value(item.pat)?
                || ![f, k, v]
                    .iter()
                    .all(|e| virtual_input::builtin_reborrow(check.expr_adjustments(e)))
            {
                return None;
            }
        }
        Some(Step::Order {
            select,
            projection: Some(param),
        })
    }

    // Only accept Ord::cmp itself. PartialOrd, an inherent method named cmp
    // or a comparison after an overloaded dereference can have other effects.
    fn order(
        &self,
        check: &TypeckResults<'tcx>,
        action: &Expr<'tcx>,
        select: Selection,
    ) -> Option<Step> {
        let tcx = self.tcx;
        let E::Closure(closure) = action.kind else {
            return None;
        };
        let body = tcx.hir_body(closure.body);
        let [key, left, right] = body.params else {
            return None;
        };
        let E::Call(cmp, [a, b]) = strip_trivial_hir(body.value).kind else {
            return None;
        };
        let ty::FnDef(method, args) = *check.expr_ty(cmp).kind() else {
            return None;
        };
        let value = args.skip_binder().types().next()?;
        let shared = [a, b].iter().all(|e| {
            matches!(check.expr_ty(e).kind(), ty::Ref(_, ty, hir::Mutability::Not) if *ty == value)
                && virtual_input::builtin_reborrow(check.expr_adjustments(e))
        });
        (matches!(cmp.kind, E::Path(_))
            && tcx.is_diagnostic_item(sym::Ord, tcx.trait_of_assoc(method)?)
            && tcx.item_name(method).as_str() == "cmp"
            && matches!(key.pat.kind, PatKind::Wild)
            && matches!(value.kind(), ty::Param(_))
            && local_path_binding(check, a)? == by_value(left.pat)?
            && local_path_binding(check, b)? == by_value(right.pat)?
            && check.expr_adjustments(action).is_empty()
            && shared)
            .then_some(Step::Order {
                select,
                projection: None,
            })
    }

    // Check a closed adapter of a proven reduction. The key is ignored,
    // the first value seeds each group and the operands stay in Rust order.
    fn binary(&self, check: &TypeckResults<'tcx>, action: &Expr<'tcx>) -> Option<Step> {
        let tcx = self.tcx;
        if !check.expr_adjustments(action).is_empty() {
            return None;
        }
        let E::Closure(closure) = action.kind else {
            return None;
        };
        let closure = tcx.hir_body(closure.body);
        let [old, key, value] = closure.params else {
            return None;
        };
        let expr = strip_trivial_hir(closure.value);
        let E::Binary(op, left, right) = expr.kind else {
            return None;
        };
        let binary = match op.node {
            hir::BinOpKind::Add => Binary::Add,
            hir::BinOpKind::Mul => Binary::Mul,
            _ => return None,
        };
        let method = check.type_dependent_def_id(expr.hir_id)?;
        if !tcx.is_lang_item(tcx.trait_of_assoc(method)?, binary.lang_item())
            || !matches!(key.pat.kind, PatKind::Wild)
            || local_path_binding(check, left)? != by_value(old.pat)?
            || local_path_binding(check, right)? != by_value(value.pat)?
            || !matches!(check.expr_ty(left).kind(), ty::Param(_))
            || [left, right, expr].iter().any(|e| {
                check.expr_ty(e) != check.expr_ty(left) || !check.expr_adjustments(e).is_empty()
            })
        {
            return None;
        }
        Some(Step::Binary(binary))
    }

    fn inherent(&self, method: DefId, name: &str) -> bool {
        method.krate == self.map.krate
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.item_name(method).as_str() == name
    }

    fn callback(&self, check: &TypeckResults<'tcx>, call: &Expr<'tcx>) -> bool {
        check
            .type_dependent_def_id(call.hir_id)
            .and_then(|method| self.tcx.trait_of_assoc(method))
            .and_then(|tr| self.tcx.fn_trait_kind_from_def_id(tr))
            .is_some_and(|kind| matches!(kind, ty::ClosureKind::Fn | ty::ClosureKind::FnMut))
    }

    fn compare(
        &self,
        check: &TypeckResults<'tcx>,
        action: &Expr<'tcx>,
        op: hir::HirId,
    ) -> Option<Step> {
        let E::Closure(c) = action.kind else {
            return None;
        };
        let body = self.tcx.hir_body(c.body);
        let [old, key, value] = body.params else {
            return None;
        };
        let (old, key, value) = (by_value(old.pat)?, by_value(key.pat)?, by_value(value.pat)?);
        let E::Match(input, [other, greater], hir::MatchSource::Normal) = body.value.kind else {
            return None;
        };
        let E::Call(fun, [k, left, right]) = input.kind else {
            return None;
        };
        let local = |e| local_path_binding(check, e);
        if !self.callback(check, input)
            || local(fun) != Some(op)
            || local(k) != Some(key)
            || borrowed(check, left) != Some(old)
            || borrowed(check, right) != Some(value)
            || other.guard.is_some()
            || greater.guard.is_some()
        {
            return None;
        }
        let PatKind::Or([less, equal]) = other.pat.kind else {
            return None;
        };
        let ordering = self.tcx.lang_items().ordering_enum()?;
        for (pat, name) in [(less, "Less"), (equal, "Equal"), (greater.pat, "Greater")] {
            let PatKind::Expr(e) = pat.kind else {
                return None;
            };
            let hir::PatExprKind::Path(ref path) = e.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, e.hir_id) else {
                return None;
            };
            let variant = self.tcx.parent(ctor);
            if self.tcx.parent(variant) != ordering || self.tcx.item_name(variant).as_str() != name
            {
                return None;
            }
        }
        let pair = (local(greater.body)?, local(other.body)?);
        if pair != (old, value) && pair != (value, old) {
            return None;
        }
        Some(Step::Compare {
            select: if pair.0 == old {
                Selection::Max
            } else {
                Selection::Min
            },
        })
    }

    fn adapter(
        &self,
        check: &TypeckResults<'tcx>,
        action: &Expr<'tcx>,
        op: hir::HirId,
        init: &[hir::Param<'tcx>],
    ) -> Option<Step> {
        let tcx = self.tcx;
        let E::Closure(closure) = action.kind else {
            return None;
        };
        let body = tcx.hir_body(closure.body);
        let [acc, key, value] = body.params else {
            return None;
        };
        let (acc, key, value) = (by_value(acc.pat)?, by_value(key.pat)?, by_value(value.pat)?);
        let E::Block(block, _) = body.value.kind else {
            return None;
        };
        let E::Call(some, [arg]) = block.expr?.kind else {
            return None;
        };
        let E::Path(ref path) = some.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, some.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) {
            return None;
        }
        let local = |e| local_path_binding(check, e);
        let (call, old, step) = match (init, block.stmts) {
            ([], []) => {
                let E::Match(input, [present, absent], hir::MatchSource::Normal) = arg.kind else {
                    return self.minmax(check, arg, op, acc, key, value);
                };
                let PatKind::Expr(pat) = absent.pat.kind else {
                    return None;
                };
                let hir::PatExprKind::Path(ref path) = pat.kind else {
                    return None;
                };
                let Res::Def(DefKind::Ctor(..), none) = check.qpath_res(path, pat.hir_id) else {
                    return None;
                };
                if !tcx.is_lang_item(tcx.parent(none), crate::LangItem::OptionNone)
                    || local(input) != Some(acc)
                    || present.guard.is_some()
                    || absent.guard.is_some()
                    || local(absent.body) != Some(value)
                {
                    return None;
                }
                (
                    present.body,
                    some_binding(tcx, check, present.pat)?,
                    Step::Reduce,
                )
            }
            ([initializer], [stmt]) => {
                let hir::StmtKind::Let(binding) = stmt.kind else {
                    return None;
                };
                let E::MethodCall(_, input, [default], _) = binding.init?.kind else {
                    return None;
                };
                let method = check.type_dependent_def_id(binding.init?.hir_id)?;
                let E::Closure(default) = default.kind else {
                    return None;
                };
                let create = tcx.hir_body(default.body);
                let E::Call(fun, [k, v]) = create.value.kind else {
                    return None;
                };
                if binding.els.is_some()
                    || local(input) != Some(acc)
                    || method.krate != tcx.get_diagnostic_item(sym::Option)?.krate
                    || tcx.trait_of_assoc(method).is_some()
                    || tcx.item_name(method).as_str() != "unwrap_or_else"
                    || !create.params.is_empty()
                    || !self.callback(check, create.value)
                    || local(fun) != Some(by_value(initializer.pat)?)
                    || local(k) != Some(key)
                    || borrowed(check, v) != Some(value)
                {
                    return None;
                }
                (arg, by_value(binding.pat)?, Step::FoldWith)
            }
            _ => return None,
        };
        let E::Call(fun, [a, k, v]) = call.kind else {
            return None;
        };
        (self.callback(check, call)
            && local(fun) == Some(op)
            && local(a) == Some(old)
            && local(k) == Some(key)
            && local(v) == Some(value))
        .then_some(step)
    }
}

pub(crate) fn some_binding(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    pat: &hir::Pat<'_>,
) -> Option<hir::HirId> {
    let PatKind::TupleStruct(ref path, [inner], dots) = pat.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, pat.hir_id) else {
        return None;
    };
    if dots.as_opt_usize().is_some()
        || !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
    {
        return None;
    }
    by_value(inner)
}

fn borrowed(check: &TypeckResults<'_>, e: &Expr<'_>) -> Option<hir::HirId> {
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, local) = e.kind else {
        return None;
    };
    local_path_binding(check, local)
}
