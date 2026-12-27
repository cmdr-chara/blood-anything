//! Grouped reductions whose receiver owns the remaining iterator and builder.
//! Prove the entire effectful step, including the absent-key branch. Dispatch
//! through a mutable witness in generic Blood and a checked fn in instances.
use super::entry_fold::{by_value, declare_entry_key};
use super::*;
use hir::ExprKind as E;
use rustc_span::sym;
mod extrema;

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Aggregate,
    Reduce,
    FoldWith,
    Fold,
    Compare { take_greater: bool },
    Extrema(extrema::Variants),
}

impl Step {
    fn retains_item(self) -> bool {
        matches!(self, Self::Reduce | Self::Compare { .. })
    }
    fn independent_result(self) -> bool {
        matches!(self, Self::Aggregate | Self::Fold | Self::FoldWith)
    }
    fn compares(self) -> bool {
        matches!(self, Self::Compare { .. } | Self::Extrema(_))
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
    generic: bool,
}

impl GroupFold {
    pub(super) fn signature(&self, f: &mut Function<'_>) {
        let (k, v, r) = (&self.key, &self.value, &self.output);
        f.owned.insert(0);
        f.params.push(("this".into(), self.receiver.clone()));
        f.output = format!("Map<{k}, {r}>");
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
            } else if self.step.independent_result() {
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

    pub(super) fn render(&self) -> String {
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
            Step::Aggregate => format!(
                "match {op}acc, key, value) {{
            .Some(next) => {{ result.insert(move key, move next) }},
            .None => {{}}
        }}"
            ),
            Step::Reduce => format!(
                "let next = match acc {{
            .Some(old) => {op}old, key, value),
            .None => value
        }}
        result.insert(move key, move next)"
            ),
            Step::Extrema(variants) => variants.render(&self.output, self.generic),
            Step::Compare { take_greater } => {
                let compare = if self.generic {
                    "BaGroupCompare.compare(mut operation, "
                } else {
                    "operation("
                };
                let (greater, other) = if take_greater {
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
    .method(key.id, 2)?;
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
    if step.retains_item() && v != r {
        return None;
    }
    if let Step::Extrema(variants) = step {
        variants.validate(tcx, r, v)?;
    }
    let ordering = if step.compares() {
        Some(types.name(tcx.lang_items().ordering_enum()?).ok()?)
    } else {
        None
    };
    let generic = key.args.is_none();
    let default = tcx.generics_of(map.did()).param_at(2, tcx);
    let random = tcx
        .type_of(default.def_id)
        .instantiate(tcx, args)
        .skip_normalization();
    let (key_name, value, output, receiver) = if generic {
        let mut inputs = vec![stream, state, k, v];
        if step.independent_result() {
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
        let generic_result = if let Step::Extrema(variants) = step {
            types.blood(r).ok()?;
            format!("{}<V>", types.name(variants.owner).ok()?)
        } else if step.retains_item() {
            "V".into()
        } else {
            "R".into()
        };
        let mut decls = types.witness_declarations.borrow_mut();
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
        ("K".into(), "V".into(), generic_result, receiver)
    } else {
        let scalar =
            |t: Ty<'tcx>| t.is_primitive() && !t.is_str() && !wide_int(t) && types.is_copy(t);
        if state != random
            || !types.hash_map(sig.output())
            || types.vec_into_iter_item(stream) != Some(item)
            || stream.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
            || !matches!(k.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_))
            || !scalar(k)
            || !scalar(v)
            || !(matches!(step, Step::Extrema(_))
                || scalar(r)
                || result_parts(tcx, r).is_some_and(|(a, b)| scalar(a) && scalar(b)))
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
        generic,
    })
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
        if sig.output() != result
            || !matches!(sig.inputs(), [k,v] if shared(*k,key) && shared(*v,value))
        {
            return false;
        }
    } else if !init.is_empty() {
        return false;
    }
    if !matches!(op.kind(), ty::FnPtr(..)) {
        return false;
    }
    let sig = tcx.instantiate_bound_regions_with_erased(op.fn_sig(tcx));
    let &[acc, k, v] = sig.inputs() else {
        return false;
    };
    if step.compares() {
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
        let [receiver, init @ .., operation] = body.params else {
            return None;
        };
        let this = by_value(receiver.pat)?;
        let op = by_value(operation.pat)?;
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
            return match (self.method(target, depth - 1)?, args) {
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
        if !init.is_empty()
            || binding.els.is_some()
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
            take_greater: pair.0 == old,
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
        if init.is_empty()
            && block.stmts.is_empty()
            && let E::Match(input, arms, hir::MatchSource::Normal) = arg.kind
            && arms.len() == 4
            && local(input) == Some(acc)
        {
            return extrema::prove(self, check, arms, op, key, value).map(Step::Extrema);
        }
        let (call, old, step) = match (init, block.stmts) {
            ([], []) => {
                let E::Match(input, [present, absent], hir::MatchSource::Normal) = arg.kind else {
                    return None;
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

fn some_binding(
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
