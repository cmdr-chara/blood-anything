//! Extend an owned, possibly nonempty map with unit entries. The input
//! cursor represents only remaining keys, as in the other entry reductions.
use super::*;

pub(crate) struct Extend {
    key: String,
    output: String,
    pub(super) growth: bool,
}

impl Extend {
    pub(super) fn signature(&self, f: &mut Function<'_>) {
        if self.key == "K" {
            f.generics.push(KEY_BOUND.into());
        }
        f.owned.extend([0, 1]);
        f.params
            .push(("entries".into(), format!("Map<{}, ()>", self.key)));
        f.params
            .push(("items".into(), format!("Vec<{}>", self.key)));
        f.output = self.output.clone();
    }

    pub(super) fn render(&self) -> String {
        let (start, delta) = if self.growth {
            ("let initial = entries.len()\n    ", " - initial")
        } else {
            ("", "")
        };
        format!(
            "{{
    {start}for item in move items {{
        entries.insert(move item, ())
    }}
    entries.len(){delta}
}}"
        )
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Extend> {
    let tcx = types.tcx;
    let &[table, source] = sig.inputs() else {
        return None;
    };
    let ty::Adt(map, args) = table.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::HashMap, map.did())
        || !types.global_allocator(args)
        || !args.type_at(1).is_unit()
    {
        return None;
    }
    let k = args.type_at(0);
    let state = args.type_at(2);
    let generic = key.args.is_none() && matches!(source.kind(), ty::Param(_));
    if generic {
        if !matches!(state.kind(), ty::Param(_)) || state == source || k == source || k == state {
            return None;
        }
        let into = tcx.get_diagnostic_item(sym::IntoIterator)?;
        let item = associated_types(tcx, into)
            .into_iter()
            .find(|&id| tcx.item_name(id).as_str() == "Item")?;
        let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [source]);
        let item = tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(tcx, key.id),
                ty::Unnormalized::new_wip(projection),
            )
            .ok()?;
        if item != k {
            return None;
        }
    } else {
        // No bespoke IntoIterator, map override, allocator or hasher can
        // observe iteration, key replacement, table growth or destruction.
        let vec = tcx.get_diagnostic_item(sym::Vec)?;
        let ty::Adt(def, params) = source.kind() else {
            return None;
        };
        if state != default_builder(tcx, map.did(), args)
            || def.did().krate != vec.krate
            || !(types.vec_into_iter_item(source) == Some(k)
                || (def.did() == vec && types.global_allocator(params) && params.type_at(0) == k))
        {
            return None;
        }
    }
    let growth = observation(tcx, key.id, map.did())?;
    let name = if generic && matches!(k.kind(), ty::Param(_)) {
        declare_entry_key(types);
        "K".into()
    } else {
        primitive_key(types, k)?
    };
    Some(Extend {
        key: name,
        output: types.blood(sig.output()).ok()?,
        growth,
    })
}

// Follow local bindings, including split pipelines and snapshots on either
// side of the mutation. Only the forward difference is free of underflow.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    Keys,
    Entries,
    Initial,
    Final,
    Growth,
}

struct Flow<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    table: hir::HirId,
    map: DefId,
    locals: HashMap<hir::HirId, Value>,
    extended: bool,
}

fn observation(tcx: TyCtxt<'_>, id: DefId, map: DefId) -> Option<bool> {
    let body = tcx.hir_body_owned_by(id.as_local()?);
    let [table, source] = body.params else {
        return None;
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let mut flow = Flow {
        tcx,
        check: tcx.typeck(id.as_local()?),
        table: by_value(table.pat)?,
        map,
        locals: HashMap::from([(by_value(source.pat)?, Value::Keys)]),
        extended: false,
    };
    for stmt in block.stmts {
        match stmt.kind {
            hir::StmtKind::Let(binding) if binding.els.is_none() => {
                let value = flow.value(binding.init?)?;
                flow.locals.insert(by_value(binding.pat)?, value);
            }
            hir::StmtKind::Semi(expr) if !flow.extended => flow.extend(expr)?,
            _ => return None,
        }
    }
    match flow.value(block.expr?)? {
        Value::Final => Some(false),
        Value::Growth => Some(true),
        _ => None,
    }
}

impl<'tcx> Flow<'tcx> {
    fn extend(&mut self, expr: &'tcx Expr<'tcx>) -> Option<()> {
        let E::MethodCall(_, receiver, [items], _) = expr.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(expr.hir_id)?;
        let owner = self.tcx.trait_of_assoc(method)?;
        if owner.krate != self.tcx.lang_items().iterator_trait()?.krate
            || self.tcx.item_name(owner).as_str() != "Extend"
            || self.tcx.item_name(method).as_str() != "extend"
            || local_path_binding(self.check, receiver) != Some(self.table)
            || self
                .check
                .node_args(expr.hir_id)
                .type_at(0)
                .ty_adt_def()?
                .did()
                != self.map
            || self.value(items)? != Value::Entries
        {
            return None;
        }
        self.extended = true;
        Some(())
    }

    fn unit_entry(&self, step: &'tcx Expr<'tcx>) -> Option<Value> {
        let E::Closure(closure) = step.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let E::Tup([key, unit]) = strip_trivial_hir(body.value).kind else {
            return None;
        };
        (local_path_binding(self.check, key) == Some(by_value(param.pat)?)
            && self.check.expr_adjustments(key).is_empty()
            && matches!(unit.kind, E::Tup([])))
        .then_some(Value::Entries)
    }

    fn value(&self, expr: &'tcx Expr<'tcx>) -> Option<Value> {
        if !self.check.expr_adjustments(expr).is_empty() {
            return None;
        }
        let tcx = self.tcx;
        match expr.kind {
            E::Path(_) => self
                .locals
                .get(&local_path_binding(self.check, expr)?)
                .copied(),
            E::Binary(op, lhs, rhs)
                if op.node == hir::BinOpKind::Sub
                    && self.check.type_dependent_def_id(expr.hir_id).is_none()
                    && self.value(lhs)? == Value::Final
                    && self.value(rhs)? == Value::Initial =>
            {
                Some(Value::Growth)
            }
            E::MethodCall(_, receiver, args, _) => {
                let method = self.check.type_dependent_def_id(expr.hir_id)?;
                match args {
                    [] if tcx.is_lang_item(method, crate::LangItem::IntoIterIntoIter)
                        && self.value(receiver)? == Value::Keys =>
                    {
                        Some(Value::Keys)
                    }
                    [] if method.krate == self.map.krate
                        && tcx.trait_of_assoc(method).is_none()
                        && tcx.item_name(method).as_str() == "len"
                        && tcx
                            .type_of(tcx.impl_of_assoc(method)?)
                            .skip_binder()
                            .ty_adt_def()?
                            .did()
                            == self.map
                        && local_path_binding(self.check, receiver) == Some(self.table) =>
                    {
                        Some(if self.extended {
                            Value::Final
                        } else {
                            Value::Initial
                        })
                    }
                    [step]
                        if tcx.is_lang_item(
                            tcx.trait_of_assoc(method)?,
                            crate::LangItem::Iterator,
                        ) && tcx.item_name(method).as_str() == "map"
                            && self.value(receiver)? == Value::Keys =>
                    {
                        self.unit_entry(step)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
