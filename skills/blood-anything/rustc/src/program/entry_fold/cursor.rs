//! Prove ownership and dispatch for key collection and incremental search.
//! Its cursor represents the remaining Vec iterator, never an eagerly
//! materialized arbitrary iterator. Preserve a stateful key projection.
use super::*;
use rustc_span::Symbol;

pub(super) mod flag;
mod search;

type Path = Vec<Symbol>;

enum Operation {
    Count { growth: bool },
    Find { reverse: bool },
}

struct Access {
    entries: Path,
    items: Path,
    project: Option<Path>,
    operation: Operation,
}

pub(crate) struct Cursor {
    receiver: String,
    generics: Vec<String>,
    entries: String,
    items: String,
    project: Option<String>,
    operation: Operation,
    output: String,
}

impl Cursor {
    pub(super) fn signature(&self, f: &mut Function<'_>) {
        match self.operation {
            Operation::Count { .. } => f.owned.insert(0),
            Operation::Find { .. } => f.effects.mutable.insert(0),
        };
        f.params.push(("this".into(), self.receiver.clone()));
        f.generics.clone_from(&self.generics);
        f.output.clone_from(&self.output);
    }

    pub(super) fn render(&self) -> String {
        let key = match &self.project {
            None => "item".into(),
            Some(path) if self.generics.is_empty() => format!("{{ let op = {path}; op(item) }}"),
            Some(path) => format!("BaFnMutR.invoke(mut {path}, item)"),
        };
        if let Operation::Find { reverse } = self.operation {
            let take = if reverse { "pop()" } else { "remove(0u64)" };
            // Only primitive keys qualify. An Entry clone is then a
            // side-effect-free copy. A single insertion and a cardinality
            // change distinguish vacancy without doing a second lookup.
            let entries = &self.entries;
            let items = &self.items;
            return format!(
                "{{
    while {items}.len() > 0 {{
        let item = match (try {items}.{take}) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        let key = {key}
        let before = {entries}.0.len()
        {entries}.0.insert(move key, ())
        if {entries}.0.len() > before {{ return .Some(item) }}
    }}
    .None
}}"
            );
        }
        let (start, delta) = if matches!(self.operation, Operation::Count { growth: true }) {
            ("let initial = entries.len()\n    ", " - initial")
        } else {
            ("", "")
        };
        format!(
            "{{
    let entries = move {}.0
    {start}for item in move {} {{
        let key = {key}
        entries.insert(move key, ())
    }}
    entries.len(){delta}
}}",
            self.entries, self.items
        )
    }
}

struct Flow<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    locals: HashMap<hir::HirId, Path>,
}

impl<'tcx> Flow<'tcx> {
    // Track moves and field paths only. Implicit deref, conversion, calls
    // and arbitrary local initializers could observe the evaluation order.
    fn place(&self, expr: &Expr<'tcx>) -> Option<Path> {
        if !self.check.expr_adjustments(expr).is_empty() {
            return None;
        }
        match expr.kind {
            E::Path(_) => self
                .locals
                .get(&local_path_binding(self.check, expr)?)
                .cloned(),
            E::Field(base, field) => {
                let mut path = self.place(base)?;
                path.push(field.name);
                Some(path)
            }
            _ => None,
        }
    }

    fn keys(&self, expr: &'tcx Expr<'tcx>) -> Option<(Path, Option<Path>)> {
        if let Some(path) = self.place(expr) {
            return Some((path, None));
        }
        let E::MethodCall(_, source, [mapper], _) = expr.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(expr.hir_id)?;
        if !self
            .tcx
            .is_lang_item(self.tcx.trait_of_assoc(method)?, crate::LangItem::Iterator)
            || self.tcx.item_name(method).as_str() != "map"
        {
            return None;
        }
        let E::Closure(closure) = mapper.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [item] = body.params else { return None };
        let call = strip_trivial_hir(body.value);
        let E::Call(callback, [arg]) = call.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, value) = arg.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        if !self
            .tcx
            .is_lang_item(self.tcx.trait_of_assoc(method)?, crate::LangItem::FnMut)
            || local_path_binding(self.check, value)? != by_value(item.pat)?
            || !builtin_reborrow(self.check.expr_adjustments(arg))
            || !builtin_reborrow(self.check.expr_adjustments(callback))
            || !self.check.expr_adjustments(value).is_empty()
            || !self.check.expr_adjustments(call).is_empty()
        {
            return None;
        }
        let project = self
            .locals
            .get(&local_path_binding(self.check, callback)?)?;
        Some((self.place(source)?, Some(project.clone())))
    }

    fn count(&mut self, types: &Types<'tcx>, block: &'tcx hir::Block<'tcx>) -> Option<Access> {
        let tcx = self.tcx;
        for stmt in block.stmts {
            let hir::StmtKind::Let(binding) = stmt.kind else {
                return None;
            };
            if binding.els.is_some() {
                return None;
            }
            let place = self.place(binding.init?)?;
            self.locals.insert(by_value(binding.pat)?, place);
        }
        let E::Call(callee, [table, source]) = strip_trivial_hir(block.expr?).kind else {
            return None;
        };
        let E::Path(ref path) = callee.kind else {
            return None;
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, callee.hir_id) else {
            return None;
        };
        if !id.is_local() {
            return None;
        }
        let helper = Key::original(id);
        let reduction = extend::prove(types, helper, normalized_signature(tcx, helper).ok()?)?;
        let entries = self.place(table)?;
        let (items, project) = self.keys(source)?;
        Some(Access {
            entries,
            items,
            project,
            operation: Operation::Count {
                growth: reduction.growth,
            },
        })
    }
}

fn path_name(path: &Path) -> String {
    path.iter().fold("this".to_string(), |base, &field| {
        format!("{base}.{}", ident(field))
    })
}

// Validate the whole ownership partition, not just the two arguments.
// No sibling with an unmodelled destructor may be dropped by the reduction.
fn fields<'tcx>(
    types: &Types<'tcx>,
    ty: Ty<'tcx>,
    path: &mut Path,
    leaves: &mut HashMap<Path, Option<Ty<'tcx>>>,
) -> Option<()> {
    if let Some(leaf) = leaves.get_mut(path) {
        *leaf = Some(ty);
        return Some(());
    }
    if ty.is_unit() {
        return Some(());
    }
    let ty::Adt(def, args) = *ty.kind() else {
        return None;
    };
    if !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(types.tcx)
        || def.non_enum_variant().ctor.is_some()
        || !leaves.keys().any(|p| p.starts_with(path))
    {
        return None;
    }
    for field in def.all_fields() {
        path.push(field.name);
        let field_ty = field.ty(types.tcx, args).skip_normalization();
        if let Some(map) = field_ty.ty_adt_def()
            && types.tcx.is_diagnostic_item(sym::HashMap, map.did())
            && !types.key_table_field(ty, field.name)
        {
            return None;
        }
        fields(types, field_ty, path, leaves)?;
        path.pop();
    }
    Some(())
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Cursor> {
    let tcx = types.tcx;
    let &[receiver] = sig.inputs() else {
        return None;
    };
    let borrowed = types.option_payload(sig.output()).is_some();
    let receiver = if borrowed {
        let ty::Ref(_, inner, hir::Mutability::Mut) = *receiver.kind() else {
            return None;
        };
        inner
    } else {
        receiver
    };
    if types.key_tables.is_empty() || !receiver.ty_adt_def()?.did().is_local() {
        return None;
    }
    let body = tcx.hir_body_owned_by(key.id.as_local()?);
    let [input] = body.params else { return None };
    let check = tcx.typeck(key.id.as_local()?);
    let mut flow = Flow {
        tcx,
        check,
        locals: HashMap::from([(by_value(input.pat)?, Vec::new())]),
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let Access {
        entries,
        items,
        project,
        operation,
    } = if borrowed {
        flow.search(types, block)?
    } else {
        flow.count(types, block)?
    };
    if entries == items
        || project
            .as_ref()
            .is_some_and(|p| *p == entries || *p == items)
    {
        return None;
    }
    let mut leaves = HashMap::from([(entries.clone(), None), (items.clone(), None)]);
    if let Some(path) = &project {
        leaves.insert(path.clone(), None);
    }
    fields(types, receiver, &mut Vec::new(), &mut leaves)?;
    let table_ty = leaves[&entries]?;
    let stream = leaves[&items]?;
    let ty::Adt(map, args) = *table_ty.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::HashMap, map.did())
        || !types.global_allocator(args)
        || !args.type_at(1).is_unit()
    {
        return None;
    }
    let state = args.type_at(2);
    let random = default_builder(tcx, map.did(), args);
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let normalize = |ty| {
        tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .ok()
    };
    let k = normalize(args.type_at(0))?;
    let item = normalize(Ty::new_projection(
        tcx,
        ty::IsRigid::No,
        tcx.get_diagnostic_item(sym::IteratorItem)?,
        [stream],
    ))?;
    if borrowed && normalize(types.option_payload(sig.output())?)? != item {
        return None;
    }
    let callback = match &project {
        Some(path) => Some(leaves[path]?),
        None if k == item => None,
        _ => return None,
    };
    let mut generics = Vec::new();
    let _scope = types.projection_scope(vec![item]);
    let receiver = if key.args.is_none() && matches!(stream.kind(), ty::Param(_)) {
        let mut params = vec![stream, state];
        if let Some(f) = callback {
            params.extend([k, f]);
        }
        if params.iter().any(|p| !matches!(p.kind(), ty::Param(_)))
            || params.iter().collect::<HashSet<_>>().len() != params.len()
            || params.len() != tcx.generics_of(key.id).count()
            || !matches!(item.kind(), ty::Alias(_, alias) if alias.args.type_at(0) == stream)
        {
            return None;
        }
        let key_name = types.blood(k).ok()?;
        let item_name = types.blood(item).ok()?;
        generics.push(format!("{key_name}: Copy + Eq + Hash + BaEntryKey"));
        if let Some(f) = callback {
            generics.push(format!("{item_name}: Copy"));
            let heads = vec![
                key_name.clone(),
                item_name.clone(),
                types.blood(stream).ok()?,
            ];
            let bound = tcx.param_env(key.id).caller_bounds().find_map(|clause| {
                let reference = tcx
                    .instantiate_bound_regions_with_erased(clause.as_trait_clause()?)
                    .trait_ref;
                if reference.self_ty() != f
                    || !tcx.is_lang_item(reference.def_id, crate::LangItem::FnMut)
                {
                    return None;
                }
                let ty::Tuple(inputs) = reference.args.type_at(1).kind() else {
                    return None;
                };
                if inputs.len() != 1
                    || !matches!(inputs[0].kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == item)
                {
                    return None;
                }
                field_callback::bound(types, key.id, reference, &heads)
            })?;
            generics.push(format!("{}: Copy + {bound}", types.blood(f).ok()?));
        }
        declare_entry_key(types);
        let receiver = types.blood(receiver).ok()?;
        let (owner, params) = receiver.split_once('<')?;
        let params = crate::types::replace_type_token(
            params,
            &types.blood(state).ok()?,
            &types.blood(random).ok()?,
        );
        let params = crate::types::replace_type_token(
            &params,
            &types.blood(stream).ok()?,
            &format!("Vec<{item_name}>"),
        );
        format!("{owner}<{params}")
    } else {
        if state != random
            || types.vec_into_iter_item(stream) != Some(item)
            || stream.ty_adt_def()?.did().krate != tcx.get_diagnostic_item(sym::Vec)?.krate
        {
            return None;
        }
        primitive_key(types, k)?;
        if let Some(f) = callback {
            if !matches!(f.kind(), ty::FnPtr(..))
                || !item.is_primitive()
                || wide_int(item)
                || !types.is_copy(item)
            {
                return None;
            }
            let sig = tcx.instantiate_bound_regions_with_erased(f.fn_sig(tcx));
            if sig.output() != k
                || !matches!(sig.inputs(),[arg] if matches!(arg.kind(),ty::Ref(_,v,hir::Mutability::Not) if *v==item))
            {
                return None;
            }
        }
        types.blood(receiver).ok()?
    };
    Some(Cursor {
        receiver,
        generics,
        entries: path_name(&entries),
        items: path_name(&items),
        project: project.as_ref().map(path_name),
        operation,
        output: if borrowed {
            format!("Option<{}>", types.blood(item).ok()?)
        } else {
            types.blood(sig.output()).ok()?
        },
    })
}
