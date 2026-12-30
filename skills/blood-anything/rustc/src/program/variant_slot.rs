//! Mutable loans out of a recursive enum, dispatched through a local trait.
//! Blood pattern bindings copy their payload. Return an editable value and
//! its indices, then rebuild only the ancestors when the caller writes back.
use super::*;
use hir::ExprKind as E;

#[derive(Clone)]
pub struct SlotMethod<'tcx> {
    pub value: Ty<'tcx>,
    pub input: usize,
    pub optional: bool,
}

pub(crate) struct VariantSlot<'tcx> {
    pub input: usize,
    optional: bool,
    value: Ty<'tcx>,
    body: Body<'tcx>,
}

enum Body<'tcx> {
    Item(String, &'tcx Expr<'tcx>),
    Row(String, Option<String>, &'tcx Expr<'tcx>),
    Insert {
        variant: String,
        field: Option<String>,
        key: &'tcx Expr<'tcx>,
        default: &'tcx Expr<'tcx>,
        before: Option<(String, &'tcx Expr<'tcx>)>,
    },
    Forward {
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        implementor: Ty<'tcx>,
    },
    Walk(Walk<'tcx>),
}

struct Walk<'tcx> {
    // Each guard returns the owner itself (true) or nothing (false).
    guards: Vec<(&'tcx Expr<'tcx>, bool)>,
    tokens: &'tcx Expr<'tcx>,
    list: String,
    map: String,
    field: Option<String>,
    index: DefId,
}

fn lent_value<'tcx>(tcx: TyCtxt<'tcx>, sig: ty::FnSig<'tcx>) -> Option<SlotMethod<'tcx>> {
    let mut inputs = sig
        .inputs()
        .iter()
        .enumerate()
        .filter_map(|(at, input)| match input.kind() {
            ty::Ref(_, value, hir::Mutability::Mut) => Some((at, *value)),
            _ => None,
        });
    let (input, value) = inputs.next()?;
    let (output, optional) = match sig.output().kind() {
        ty::Adt(def, args) if tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
            (args.type_at(0), true)
        }
        _ => (sig.output(), false),
    };
    let ty::Ref(_, lent, hir::Mutability::Mut) = output.kind() else {
        return None;
    };
    (inputs.next().is_none()
        && *lent == value
        && value
            .ty_adt_def()
            .is_some_and(|def| def.is_enum() && def.did().is_local())
        && !value.has_non_region_param())
    .then_some(SlotMethod {
        value,
        input,
        optional,
    })
}

fn node<'tcx>(tcx: TyCtxt<'tcx>, id: hir::HirId) -> Option<&'tcx Expr<'tcx>> {
    match tcx.hir_node(id) {
        hir::Node::Expr(expr) => Some(expr),
        _ => None,
    }
}

fn full_range<'tcx>(tcx: TyCtxt<'tcx>, check: &TypeckResults<'tcx>, range: &Expr<'tcx>) -> bool {
    check
        .expr_ty(range)
        .ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::RangeFull))
}

fn plain<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    mut expr: &'tcx Expr<'tcx>,
) -> &'tcx Expr<'tcx> {
    loop {
        expr = match expr.kind {
            E::DropTemps(inner)
            | E::Use(inner, _)
            | E::Unary(hir::UnOp::Deref, inner)
            | E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner) => inner,
            E::Index(base, range, _) if full_range(tcx, check, range) => base,
            _ => return expr,
        }
    }
}

// String forwards to str only through a full range of its own receiver.
pub(super) fn string_forward<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    receiver: &'tcx Expr<'tcx>,
) -> Option<hir::HirId> {
    let source = plain(tcx, check, receiver);
    let ty = check.expr_ty(source).peel_refs();
    (check.expr_ty(receiver).peel_refs().is_str() && is_string(tcx, ty))
        .then(|| loan_path_local(check, source))?
}

pub(super) fn is_string<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    ty.ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
}

fn forward<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    methods: &HashMap<DefId, SlotMethod<'tcx>>,
) -> Option<(
    DefId,
    &'tcx Expr<'tcx>,
    Ty<'tcx>,
    SlotMethod<'tcx>,
    hir::HirId,
)> {
    let tcx = types.tcx;
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    let E::MethodCall(_, receiver, [target], _) = tail.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(tail.hir_id)?;
    let slot = methods.get(&method)?;
    let root = loan_path_local(check, target)?;
    let implementor = check.node_args(tail.hir_id).type_at(0);
    let source = plain(tcx, check, receiver);
    let local = loan_path_local(check, source)?;
    let owned = body
        .params
        .iter()
        .any(|param| matches!(param.pat.kind, PatKind::Binding(_, id, _, None) if id == local));
    // A full range of a String is its str; no other indexing may be skipped.
    let ty = check.expr_ty(source).peel_refs();
    let same = ty == implementor.peel_refs() || is_string(tcx, ty) && implementor.is_str();
    (slot.input == 1 && owned && local != root && same)
        .then(|| (method, source, implementor, slot.clone(), root))
}

fn option_ctor<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    item: crate::LangItem,
) -> bool {
    let E::Path(ref path) = expr.kind else {
        return false;
    };
    matches!(check.qpath_res(path, expr.hir_id), Res::Def(_, id) if tcx.is_lang_item(tcx.parent(id), item))
}

fn text_method<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    names: &[&str],
) -> bool {
    check.type_dependent_def_id(expr.hir_id).is_some_and(|id| {
        !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && names.contains(&tcx.item_name(id).as_str())
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_str())
    })
}

fn iterator_step<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    name: &str,
) -> bool {
    check.type_dependent_def_id(expr.hir_id).is_some_and(|id| {
        tcx.item_name(id).as_str() == name
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|owner| tcx.is_lang_item(owner, crate::LangItem::Iterator))
    })
}

fn literals(args: &[Expr<'_>]) -> bool {
    args.iter().all(|arg| matches!(arg.kind, E::Lit(_)))
}

fn closure<'tcx>(
    tcx: TyCtxt<'tcx>,
    expr: &Expr<'tcx>,
) -> Option<(Vec<hir::HirId>, &'tcx Expr<'tcx>)> {
    let E::Closure(closure) = expr.kind else {
        return None;
    };
    let body = tcx.hir_body(closure.body);
    let params = body
        .params
        .iter()
        .map(|param| entry_fold::by_value(param.pat))
        .collect::<Option<_>>()?;
    Some((params, body.value))
}

fn borrowed<'tcx>(expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
    match expr.kind {
        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner) => inner,
        _ => expr,
    }
}

// A fold that only moves one exclusive loan to a child per path segment. The
// segments come from pure text operations, so computing them first is the
// same; every step goes one level down, so the value bounds the recursion.
fn walk<'tcx>(types: &Types<'tcx>, key: Key<'tcx>, lent: &SlotMethod<'tcx>) -> Option<Walk<'tcx>> {
    let tcx = types.tcx;
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let [owner, text] = body.params else {
        return None;
    };
    let (owner, text) = (
        entry_fold::by_value(owner.pat)?,
        entry_fold::by_value(text.pat)?,
    );
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    if lent.input != 0 || !lent.optional {
        return None;
    }
    let mut guards = Vec::new();
    for stmt in block.stmts {
        let (hir::StmtKind::Expr(expr) | hir::StmtKind::Semi(expr)) = stmt.kind else {
            return None;
        };
        let E::If(cond, then, None) = expr.kind else {
            return None;
        };
        let mut test = cond;
        while let E::DropTemps(inner) | E::Unary(hir::UnOp::Not, inner) = test.kind {
            test = inner;
        }
        let E::MethodCall(_, receiver, args, _) = test.kind else {
            return None;
        };
        if !text_method(tcx, check, test, &["is_empty", "starts_with"])
            || !literals(args)
            || loan_path_local(check, receiver)? != text
        {
            return None;
        }
        let E::Block(then, None) = then.kind else {
            return None;
        };
        let exit = match (then.stmts, then.expr) {
            ([], Some(exit)) => exit,
            ([stmt], None) => {
                let (hir::StmtKind::Expr(exit) | hir::StmtKind::Semi(exit)) = stmt.kind else {
                    return None;
                };
                exit
            }
            _ => return None,
        };
        let E::Ret(Some(value)) = exit.kind else {
            return None;
        };
        guards.push((
            cond,
            match value.kind {
                E::Call(some, [value])
                    if option_ctor(tcx, check, some, crate::LangItem::OptionSome)
                        && loan_path_local(check, value) == Some(owner) =>
                {
                    true
                }
                _ if option_ctor(tcx, check, value, crate::LangItem::OptionNone) => false,
                _ => return None,
            },
        ));
    }
    let tail = block.expr?;
    let E::MethodCall(_, tokens, [start, step], _) = tail.kind else {
        return None;
    };
    if !iterator_step(tcx, check, tail, "try_fold") || loan_path_local(check, start)? != owner {
        return None;
    }
    let E::MethodCall(_, skip, [rewrite], _) = tokens.kind else {
        return None;
    };
    let E::MethodCall(_, split, [count], _) = skip.kind else {
        return None;
    };
    let E::MethodCall(_, source, [pattern], _) = split.kind else {
        return None;
    };
    let (parts, mut rewritten) = closure(tcx, rewrite)?;
    while let E::MethodCall(_, inner, args, _) = rewritten.kind {
        if !text_method(tcx, check, rewritten, &["replace"]) || !literals(args) {
            return None;
        }
        rewritten = inner;
    }
    if !iterator_step(tcx, check, tokens, "map")
        || !iterator_step(tcx, check, skip, "skip")
        || !text_method(tcx, check, split, &["split"])
        || !literals(std::slice::from_ref(count))
        || !literals(std::slice::from_ref(pattern))
        || loan_path_local(check, source)? != text
        || parts.as_slice() != [loan_path_local(check, rewritten)?]
        || !is_string(
            tcx,
            check.expr_ty(tokens).ty_adt_def().and_then(|_| {
                let E::Closure(closure) = rewrite.kind else {
                    return None;
                };
                Some(check.expr_ty(tcx.hir_body(closure.body).value))
            })?,
        )
    {
        return None;
    }
    let (inputs, step) = closure(tcx, step)?;
    let [target, token] = inputs.as_slice() else {
        return None;
    };
    let E::Match(subject, arms, hir::MatchSource::Normal) = step.kind else {
        return None;
    };
    if loan_path_local(check, subject)? != *target {
        return None;
    }
    let is_token = |expr: &'tcx Expr<'tcx>| {
        let source = borrowed(expr);
        loan_path_local(check, source) == Some(*token)
            && is_string(tcx, check.expr_ty(source).peel_refs())
    };
    let ty::Adt(_, value_args) = lent.value.kind() else {
        return None;
    };
    let (mut list, mut map) = (None, None);
    let [first, second, rest] = arms else {
        return None;
    };
    if arms.iter().any(|arm| arm.guard.is_some())
        || !matches!(rest.pat.kind, PatKind::Wild)
        || !option_ctor(tcx, check, rest.body, crate::LangItem::OptionNone)
    {
        return None;
    }
    for arm in [first, second] {
        let PatKind::TupleStruct(ref path, [payload], _) = arm.pat.kind else {
            return None;
        };
        let Res::Def(_, ctor) = check.qpath_res(path, arm.pat.hir_id) else {
            return None;
        };
        let variant = tcx.parent(ctor);
        let PatKind::Binding(_, payload, _, None) = payload.kind else {
            return None;
        };
        let name = ident(tcx.item_name(variant)).to_string();
        let field = lent
            .value
            .ty_adt_def()?
            .variant_with_id(variant)
            .fields
            .iter()
            .next()?;
        let storage = tcx
            .type_of(field.did)
            .instantiate(tcx, value_args)
            .skip_normalization();
        let E::MethodCall(_, receiver, [arg], _) = arm.body.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(arm.body.hir_id)?;
        if let ty::Adt(def, args) = storage.kind()
            && tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        {
            let E::Call(parse, [query]) = receiver.kind else {
                return None;
            };
            let ty::FnDef(index, _) = *check.expr_ty(parse).kind() else {
                return None;
            };
            let (at, lookup) = closure(tcx, arg)?;
            let E::MethodCall(_, vector, [position], _) = lookup.kind else {
                return None;
            };
            if !types.global_allocator(args)
                || args.type_at(0) != lent.value
                || !types.is_option_method(method)
                || tcx.item_name(method).as_str() != "and_then"
                || !index.is_local()
                || tcx.generics_of(index).count() != 0
                || !is_token(query)
                || !inherent_slice_method(
                    tcx,
                    check.type_dependent_def_id(lookup.hir_id)?,
                    &["get_mut"],
                )
                || !check.expr_ty(position).is_usize()
                || loan_path_local(check, vector)? != payload
                || at.as_slice() != [loan_path_local(check, position)?]
            {
                return None;
            }
            list = Some((name, index));
        } else {
            let (field, parts) = match types.tree_map_parts(storage) {
                Some(parts) => (None, parts),
                None => {
                    let ty::Adt(def, args) = storage.kind() else {
                        return None;
                    };
                    if !def.is_struct() || def.all_fields().count() != 1 {
                        return None;
                    }
                    let single = def.all_fields().next()?;
                    let inner = tcx
                        .type_of(single.did)
                        .instantiate(tcx, args)
                        .skip_normalization();
                    (
                        Some(ident(single.name).to_string()),
                        types.tree_map_parts(inner)?,
                    )
                }
            };
            let lookup = match field {
                None => inherent_tree_lookup(tcx, method),
                Some(_) => forwarding_tree_lookup(tcx, types, method),
            };
            if !lookup
                || !is_string(tcx, parts.0)
                || parts.1 != lent.value
                || loan_path_local(check, receiver)? != payload
                || !is_token(arg)
            {
                return None;
            }
            map = Some((name, field));
        }
    }
    let ((list, index), (map, field)) = (list?, map?);
    Some(Walk {
        guards,
        tokens,
        list,
        map,
        field,
        index,
    })
}

fn proof<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    methods: &HashMap<DefId, SlotMethod<'tcx>>,
) -> Option<VariantSlot<'tcx>> {
    let tcx = types.tcx;
    let lent = lent_value(tcx, sig)?;
    let make = |body| {
        Some(VariantSlot {
            input: lent.input,
            optional: lent.optional,
            value: lent.value,
            body,
        })
    };
    if let Some((method, receiver, implementor, slot, root)) = forward(types, key, methods) {
        let body = tcx.hir_body_owned_by(key.id.expect_local());
        let PatKind::Binding(_, id, _, None) = body.params.get(lent.input)?.pat.kind else {
            return None;
        };
        if id != root || slot.optional != lent.optional || slot.value != lent.value {
            return None;
        }
        return make(Body::Forward {
            method,
            receiver,
            implementor,
        });
    }
    let loan = loan_projection(tcx, types, key, sig)?;
    if loan.input != lent.input || loan.payload != lent.value {
        return None;
    }
    match loan.kind {
        LoanProjectionKind::EnumVariantIndexed(variant, index, _) => {
            make(Body::Item(variant, node(tcx, index)?))
        }
        LoanProjectionKind::EnumVariantKeyed(variant, Some(probe), _, field) if lent.optional => {
            make(Body::Row(variant, field, node(tcx, probe)?))
        }
        LoanProjectionKind::EnumVariantKeyedInsert(variant, probe, _, field, default, before)
            if !lent.optional =>
        {
            let before = match before {
                Some((variant, value)) => Some((variant, node(tcx, value)?)),
                None => None,
            };
            make(Body::Insert {
                variant,
                field,
                key: node(tcx, probe)?,
                default: node(tcx, default)?,
                before,
            })
        }
        _ => None,
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<VariantSlot<'tcx>> {
    let tcx = types.tcx;
    if types.variant_slots.is_empty() || !key.id.is_local() {
        return None;
    }
    if let Some(lent) = lent_value(tcx, sig)
        && types
            .variant_slots
            .values()
            .any(|slot| slot.value == lent.value)
        && let Some(walk) = walk(types, key, &lent)
    {
        return Some(VariantSlot {
            input: 0,
            optional: true,
            value: lent.value,
            body: Body::Walk(walk),
        });
    }
    let implements = tcx
        .trait_item_of(key.id)
        .is_some_and(|id| types.variant_slots.contains_key(&id));
    (implements || forward(types, key, &types.variant_slots).is_some())
        .then(|| proof(types, key, sig, &types.variant_slots))?
}

impl<'tcx> Types<'tcx> {
    pub(super) fn register_variant_slots(&mut self) {
        let tcx = self.tcx;
        let mut found = HashMap::new();
        for (&owner, imps) in &self.trait_implementations {
            if !owner.is_local() || tcx.generics_of(owner).count() != 1 || imps.is_empty() {
                continue;
            }
            let mut methods = HashMap::new();
            for item in tcx.associated_items(owner).in_definition_order() {
                if matches!(item.kind, ty::AssocKind::Fn { .. })
                    && tcx
                        .generics_of(item.def_id)
                        .own_params
                        .iter()
                        .all(|param| matches!(param.kind, ty::GenericParamDefKind::Lifetime))
                    && let Some(slot) =
                        lent_value(tcx, tcx.fn_sig(item.def_id).skip_binder().skip_binder())
                {
                    methods.insert(item.def_id, slot);
                }
            }
            let mut row = false;
            let proven = methods.keys().all(|method| {
                imps.iter().all(|&imp| {
                    let Some(&id) = tcx.impl_item_implementor_ids(imp).get(method) else {
                        return false;
                    };
                    let key = Key::original(id);
                    let Ok(sig) = normalized_signature(tcx, key) else {
                        return false;
                    };
                    let slot = proof(self, key, sig, &methods);
                    row |= matches!(
                        slot,
                        Some(VariantSlot {
                            body: Body::Row(..),
                            ..
                        })
                    );
                    slot.is_some()
                })
            });
            if proven && row {
                found.extend(methods);
            }
        }
        self.variant_slots = found;
    }

    fn slot_name(&self, value: Ty<'tcx>) -> Result<String, String> {
        let ty::Adt(def, args) = *value.kind() else {
            return Err("variant slot owner".into());
        };
        let ty = self.blood(value)?;
        let name = format!("BaSlot_{ty}");
        if self.witness_declarations.borrow().contains_key(&name) {
            return Ok(name);
        }
        let mut arms = Vec::new();
        for variant in def.variants() {
            if variant.fields.len() != 1 || variant.ctor.is_none() {
                continue;
            }
            let storage = variant
                .fields
                .iter()
                .next()
                .unwrap()
                .ty(self.tcx, args)
                .skip_normalization();
            let map = |ty| {
                self.tree_map_parts(ty)
                    .is_some_and(|(key, item)| is_string(self.tcx, key) && item == value)
            };
            let place = if self.vec_element(storage) == Some(value) {
                "baCopy[baAt]".to_string()
            } else if map(storage) {
                "baCopy[baAt].1".to_string()
            } else if let ty::Adt(wrapper, params) = *storage.kind()
                && wrapper.is_struct()
                && wrapper.all_fields().count() == 1
                && let Some(field) = wrapper.all_fields().next()
                && map(field.ty(self.tcx, params).skip_normalization())
            {
                format!("baCopy.{}[baAt].1", ident(field.name))
            } else {
                continue;
            };
            let variant = ident(variant.name);
            arms.push(format!(
                ".{variant} {{ field0: baParent }} => {{
            let baCopy = baParent.clone()
            baStore_{ty}(mut {place}, path, step + 1, move value)
            {ty}.{variant} {{ field0: move baCopy }}
        }}"
            ));
        }
        if arms.is_empty() {
            return Err("missing variant slot storage".into());
        }
        let arms = arms.join(",\n        ");
        self.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!(
                "pub struct {name} {{ value: {ty}, path: Vec<u64> }}
pub fn baStore_{ty}(mut root: {ty}, path: [u64], step: u64, move value: {ty}) {{
    if step == path.len() {{
        root = move value
    }} else {{
        let baAt = path[step]
        let baUpdated = match root {{
            {arms},
            _ => {{ assert false }}
        }}
        root = move baUpdated
    }}
}}"
            ),
        );
        Ok(name)
    }
}

impl<'tcx> VariantSlot<'tcx> {
    fn result(&self, types: &Types<'tcx>) -> Result<String, String> {
        let name = types.slot_name(self.value)?;
        Ok(if self.optional {
            format!("Option<{name}>")
        } else {
            name
        })
    }

    pub(super) fn signature(
        &self,
        types: &Types<'tcx>,
        f: &mut Function<'tcx>,
    ) -> Result<(), String> {
        f.output = self.result(types)?;
        if matches!(self.body, Body::Walk(_)) {
            f.params[0].1 = format!("[{}; 1]", types.blood(self.value)?);
        }
        f.effects.mutable.insert(self.input);
        f.shared_view_input = None;
        Ok(())
    }

    pub(super) fn render(
        &self,
        program: &Program<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
        owner: &str,
    ) -> Code {
        let types = &program.types;
        let name = types.slot_name(self.value)?;
        let lend = |place: String| {
            if self.optional {
                format!(".Some({place})")
            } else {
                place
            }
        };
        let missing = if self.optional {
            ".None"
        } else {
            "{ assert false }"
        };
        let pairs = |field: &Option<String>| {
            field
                .as_ref()
                .map_or("baLent".to_string(), |field| format!("baLent.{field}"))
        };
        let probe = |rows: &str| {
            format!(
                "let baAt: u64 = 0\n    while baAt < {rows}.len() && {rows}[baAt].0 < baKey {{ baAt = baAt + 1 }}"
            )
        };
        Ok(match &self.body {
            Body::Item(variant, index) => {
                let index = lower.expr(index)?;
                let item = lend(format!(
                    "{name} {{ value: baLent[baAt].clone(), path: [baAt] }}"
                ));
                format!("{{
    let baAt: u64 = {index}
    match {owner} {{ .{variant} {{ field0: baLent }} => if baAt < baLent.len() {{ {item} }} else {{ {missing} }}, _ => {missing} }}
}}")
            }
            Body::Row(variant, field, key) => {
                let key = lower.expr(key)?;
                let rows = pairs(field);
                let row = lend(format!(
                    "{name} {{ value: {rows}[baAt].1.clone(), path: [baAt] }}"
                ));
                let probe = probe(&rows);
                format!(
                    "{{
    let baKey: str = {key}
    match {owner} {{ .{variant} {{ field0: baLent }} => {{
    {probe}
    if baAt < {rows}.len() && {rows}[baAt].0 == baKey {{ {row} }} else {{ {missing} }}
    }}, _ => {missing} }}
}}"
                )
            }
            Body::Insert {
                variant,
                field,
                key,
                default,
                before,
            } => {
                let before = match before {
                    Some((from, value)) => {
                        let value = lower.expr(value)?;
                        format!(
                            "match {owner} {{ .{from} => {{ {owner} = {value} }}, _ => () }}\n    "
                        )
                    }
                    None => String::new(),
                };
                let (key, default) = (lower.expr(key)?, lower.expr(default)?);
                let (rows, ty, whole) = (
                    pairs(field),
                    types.blood(self.value)?,
                    types.blood(self.value)?,
                );
                let copy = field
                    .as_ref()
                    .map_or("baCopy".to_string(), |field| format!("baCopy.{field}"));
                let probe = probe(&rows);
                // The pattern binding is read-only, so a new key goes into a
                // copy that replaces the owner before its row is lent.
                format!("{{
    {before}let baKey: str = {key}
    let baDefault: {ty} = {default}
    let baGrown: Option<{whole}> = match {owner} {{ .{variant} {{ field0: baLent }} => {{
    {probe}
    if baAt < {rows}.len() && {rows}[baAt].0 == baKey {{ .None }} else {{
        let baCopy = (baLent).clone()
        match (try {copy}.insert(baAt, ((baKey).clone(), move baDefault))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
        .Some({whole}.{variant} {{ field0: move baCopy }})
    }}
    }}, _ => {{ assert false }} }}
    match move baGrown {{ .Some(baNext) => {{ {owner} = move baNext }}, .None => () }}
    match {owner} {{ .{variant} {{ field0: baLent }} => {{
    {probe}
    {name} {{ value: {rows}[baAt].1.clone(), path: [baAt] }}
    }}, _ => {{ assert false }} }}
}}")
            }
            Body::Walk(Walk {
                guards,
                tokens,
                list,
                map,
                field,
                index,
            }) => {
                let index = &program.functions[&Key::original(*index)];
                if index.todo.is_some() {
                    return Err("variant slot index".into());
                }
                let value = types.blood(self.value)?;
                let rows = pairs(field);
                let probe = probe(&rows);
                let helper = format!("baWalk_{value}");
                let body = format!("fn {helper}(baFrom: {value}, baPath: [str], move indices: Vec<u64>) -> Option<{name}> {{
    let baStep = indices.len()
    if baStep == baPath.len() {{ return .Some({name} {{ value: baFrom.clone(), path: move indices }}) }}
    match baFrom {{ .{list} {{ field0: baLent }} => match {}(baPath[baStep]) {{
        .Some(baAt) => if baAt < baLent.len() {{
            indices.push(baAt)
            {helper}(baLent[baAt], baPath, move indices)
        }} else {{ .None }},
        .None => .None
    }}, .{map} {{ field0: baLent }} => {{
        let baKey: str = baPath[baStep]
        {probe}
        if baAt < {rows}.len() && {rows}[baAt].0 == baKey {{
            indices.push(baAt)
            {helper}({rows}[baAt].1, baPath, move indices)
        }} else {{ .None }}
    }}, _ => .None }}
}}", index.name);
                types
                    .witness_declarations
                    .borrow_mut()
                    .insert(helper.clone(), body);
                let mut lines = Vec::new();
                for (cond, whole) in guards {
                    let cond = lower.expr(cond)?;
                    let exit = if *whole {
                        format!(".Some({name} {{ value: {owner}[0].clone(), path: [] }})")
                    } else {
                        ".None".into()
                    };
                    lines.push(format!("if {cond} {{ return {exit} }}"));
                }
                lines.extend(lower.text_items(tokens, "baPath")?);
                lines.push(format!("{helper}({owner}[0], baPath, [])"));
                format!("{{\n    {}\n}}", lines.join("\n    "))
            }
            Body::Forward {
                method,
                receiver,
                implementor,
            } => {
                let tcx = types.tcx;
                let receiver = lower.expr(receiver)?;
                if implementor.has_non_region_param() {
                    lower.slot_operation(*method, 1, types.blood(self.value)?, self.result(types)?);
                    let tr = trait_name(tcx, tcx.parent(*method));
                    return Ok(format!(
                        "{{\n    {tr}.{}({receiver}, mut {owner})\n}}",
                        tcx.item_name(*method)
                    ));
                }
                let env = ty::TypingEnv::fully_monomorphized();
                let target = ty::Instance::try_resolve(
                    tcx,
                    env,
                    *method,
                    tcx.mk_args(&[(*implementor).into()]),
                )
                .ok()
                .flatten()
                .ok_or("variant slot target")?;
                let target = &program.functions[&Key::original(target.def_id())];
                if target.todo.is_some() || target.variant_slot.is_none() {
                    return Err("variant slot target".into());
                }
                format!("{{\n    {}({receiver}, mut {owner})\n}}", target.name)
            }
        })
    }
}
