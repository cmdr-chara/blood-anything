//! Keep the selected element and its Ref together until Option::cloned.
//! A negative-index return happens before even attempting to borrow.
use super::*;
use crate::types::shared_str;

#[derive(PartialEq)]
pub(super) struct Lookup {
    field: Option<DefId>,
    method: DefId,
    clone: DefId,
    key: KeySource,
    key_id: String,
}

#[derive(PartialEq)]
enum KeySource {
    Argument(usize),
    Nonnegative(usize),
    Pair(usize, usize),
}

fn early_none<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, usize)> {
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let [statement] = block.stmts else {
        return None;
    };
    let (StmtKind::Expr(branch) | StmtKind::Semi(branch)) = statement.kind else {
        return None;
    };
    let E::If(condition, yes, None) = branch.kind else {
        return None;
    };
    let condition = match condition.kind {
        E::DropTemps(inner) => inner,
        _ => condition,
    };
    let E::Binary(op, index, zero) = condition.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    if op.node != hir::BinOpKind::Lt
        || check.expr_ty(index) != tcx.types.i32
        || !matches!(zero.kind, E::Lit(l) if matches!(l.node, rustc_ast::LitKind::Int(n, _) if n.get() == 0))
    {
        return None;
    }
    let E::Ret(Some(none)) = super::super::shared_write::single(yes)?.kind else {
        return None;
    };
    let E::Path(ref path) = none.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, none.hir_id) else {
        return None;
    };
    tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionNone)
        .then_some((block.expr?, parameter(body, index)?))
}

fn key_source(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    body: &hir::Body<'_>,
    key: &Expr<'_>,
    tested: Option<usize>,
) -> Option<KeySource> {
    if let Some(pos) = tested {
        let E::Cast(index, _) = key.kind else {
            return None;
        };
        return (parameter(body, index) == Some(pos)
            && check.expr_ty(key).is_usize()
            && check.expr_adjustments(key).is_empty()
            && tcx.data_layout.pointer_size().bits() >= 32)
            .then_some(KeySource::Nonnegative(pos));
    }
    if shared_str(check.expr_ty(key)) && builtin_reborrow(check.expr_adjustments(key)) {
        return Some(KeySource::Argument(parameter(body, key)?));
    }
    let scalar_param = |e: &Expr<'_>| {
        (scalar(check.expr_ty(e)) && check.expr_adjustments(e).is_empty())
            .then_some(parameter(body, e)?)
    };
    if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, tuple) = key.kind
        && let E::Tup([a, b]) = tuple.kind
        && check.expr_adjustments(tuple).is_empty()
        && builtin_reborrow(check.expr_adjustments(key))
    {
        return Some(KeySource::Pair(scalar_param(a)?, scalar_param(b)?));
    }
    Some(KeySource::Argument(scalar_param(key)?))
}

// Only the standard Ref and Vec dereferences may intervene between
// borrowing the cell and the inherent method's shared receiver.
fn receiver<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    place: &'tcx Expr<'tcx>,
) -> Option<(CellPath, Option<DefId>)> {
    let check = types.tcx.typeck_body(body.id());
    let (guard, field) = if let E::Field(base, _) = place.kind {
        let record = check.expr_ty_adjusted(base).ty_adt_def()?;
        if !record.is_struct() || record.repr().packed() {
            return None;
        }
        (
            base,
            Some(record.non_enum_variant().fields[check.field_index(place.hir_id)].did),
        )
    } else {
        (place, None)
    };
    let (path, payload) = CellPath::via(types, body, guard, "borrow")?;
    let [first, rest @ ..] = check.expr_adjustments(guard) else {
        return None;
    };
    if first.target != payload
        || !matches!(first.kind,
        Adjust::Deref(DerefAdjustKind::Overloaded(op)) if !op.mutbl.is_mut())
    {
        return None;
    }
    let (collection, adjustments) = if field.is_some() {
        if !rest.is_empty() {
            return None;
        }
        (check.expr_ty(place), check.expr_adjustments(place))
    } else {
        (payload, rest)
    };
    let (borrow, derefs) = adjustments.split_last()?;
    let ty::Ref(_, target, hir::Mutability::Not) = *borrow.target.kind() else {
        return None;
    };
    if !matches!(borrow.kind, Adjust::Borrow(_)) || target.has_non_region_param() {
        return None;
    }
    match derefs {
        [] if collection == target => (),
        [adj]
            if matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if !op.mutbl.is_mut())
                && matches!(*target.kind(), ty::Slice(t) if types.vec_element(collection) == Some(t))
                && adj.target == target =>
        {
            ()
        }
        _ => return None,
    }
    Some((path, field))
}

impl Lookup {
    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<(CellPath, Self)> {
        let tcx = types.tcx;
        let item = types.option_payload(result)?;
        let (tail, tested) = match direct_tail(body.value) {
            Some(tail) => (tail, None),
            None => {
                let (tail, pos) = early_none(tcx, body)?;
                (tail, Some(pos))
            }
        };
        let E::MethodCall(_, selection, [], _) = tail.kind else {
            return None;
        };
        let E::MethodCall(_, place, [key], _) = selection.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let cloned = check.type_dependent_def_id(tail.hir_id)?;
        let method = check.type_dependent_def_id(selection.hir_id)?;
        if !types.is_option_method(cloned)
            || tcx.item_name(cloned).as_str() != "cloned"
            || check.expr_ty(tail) != result
            || !check.expr_adjustments(tail).is_empty()
            || !check.expr_adjustments(selection).is_empty()
            || !matches!(*types.option_payload(check.expr_ty(selection))?.kind(),
                ty::Ref(_, t, hir::Mutability::Not) if t == item)
            || !projection::owner(types, item)
            || types.borrowed(item)
            || item
                .walk()
                .any(|arg| arg.as_region().is_some_and(|r| !r.is_static()))
            || tcx.trait_of_assoc(method).is_some()
            || track_caller(tcx, method)
            || types.rc_collection(body).is_some()
        {
            return None;
        }
        let (path, field) = receiver(types, body, place)?;
        let key_type = check.expr_ty(key);
        let key = key_source(tcx, check, body, key, tested)?;
        let key_id = match key {
            KeySource::Pair(..) => {
                let ty::Tuple(pair) = *key_type.peel_refs().kind() else {
                    return None;
                };
                format!("{}And{}", pair[0], pair[1])
            }
            _ => key_type.peel_refs().to_string(),
        };
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        let args = check.node_args(selection.hir_id);
        // The witness identity contains the receiver path, method and key.
        // Reject generics not uniquely determined by these, e.g. a const
        // argument selecting a different table with the same signature.
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [input, formal] = sig.inputs() else {
            return None;
        };
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || !matches!(*input.kind(), ty::Ref(_, _, hir::Mutability::Not))
            || args.has_non_region_param()
            || tcx.generics_of(method).own_params.iter().any(|p| {
                !matches!(p.kind, ty::GenericParamDefKind::Lifetime)
                    && !matches!(*formal.peel_refs().kind(), ty::Param(t) if p.index == t.index)
            })
        {
            return None;
        }
        let method = ty::Instance::try_resolve(tcx, env, method, args)
            .ok()??
            .def_id();
        let clone_args = tcx.mk_args(&[item.into()]);
        let clone = ty::Instance::try_resolve(tcx, env, tcx.lang_items().clone_fn()?, clone_args)
            .ok()??
            .def_id();
        Some((
            path,
            Self {
                field,
                method,
                key,
                key_id,
                clone,
            },
        ))
    }

    fn suffix(&self, path: &CellPath) -> String {
        let field = self
            .field
            .map_or_else(String::new, |id| format!("At{}", identity(id)));
        format!(
            "{}{field}Via{}By{}",
            path.name(),
            identity(self.method),
            self.key_id
        )
    }

    pub(super) fn owner(&self, path: &CellPath) -> String {
        format!("BaLookupOwner{}", self.suffix(path))
    }

    pub(super) fn lower(&self, lower: &mut Lower<'_, '_>, path: &CellPath) -> Code {
        let owner = self.owner(path);
        let function = &lower.program.functions[&lower.key];
        let params = &function.params;
        let mut condition = None;
        let (key_type, value, form) = match self.key {
            KeySource::Argument(i) => (params[i].1.clone(), params[i].0.clone(), "key"),
            KeySource::Nonnegative(i) => {
                condition = Some(format!("{} < 0", params[i].0));
                ("u64".into(), format!("{}.to_u64()", params[i].0), "key")
            }
            KeySource::Pair(i, j) => (
                format!("{}, second: {}", params[i].1, params[j].1),
                format!("{}, {}", params[i].0, params[j].0),
                "&(key, second)",
            ),
        };
        let name = format!("BaGuardLookup{}", self.suffix(path));
        if lower.unique_local(name.clone()) != name {
            return Err("shadowed lookup provider".into());
        }
        let guard = lower.unique_local("baGuard".into());
        let found = lower.unique_local("baFound".into());
        let target = self
            .field
            .map_or_else(|| "payload".into(), |id| lower.tcx.def_path_str(id));
        let decl = format!(
            "pub linear struct {name}Lease {{ ticket: u64 }}
pub linear struct {name}Hit {{ ticket: u64 }}
pub service {name} {{
    // {}. None on conflicting borrow.
    fn borrow(token: u64) -> Option<{name}Lease>;
    // {} on {target} with {form}. Retain Ref on hit, release on miss or unwind.
    fn select(move guard: {name}Lease, key: {key_type}) -> Option<{name}Hit>;
    // {} on the selected reference. Release Ref on return or unwind.
    fn copyHit(move hit: {name}Hit) -> {owner};
}}",
            path.describe(lower.tcx),
            lower.tcx.def_path_str(self.method),
            lower.tcx.def_path_str(self.clone)
        );
        if lower
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting guarded lookup service".into());
        }
        lower.effects.needs.insert(name.clone());
        let lookup = format!(
            "match move {name}.borrow({}.token) {{
        .None => {{ assert false }},
        .Some({guard}) => match move {name}.select(move {guard}, {value}) {{
            .None => .None,
            .Some({found}) => .Some(move {name}.copyHit(move {found}))
        }}
    }}",
            params[0].0
        );
        Ok(match condition {
            Some(skip) => format!("{{ if {skip} {{ .None }} else {{ {lookup} }} }}"),
            None => format!("{{ {lookup} }}"),
        })
    }
}
