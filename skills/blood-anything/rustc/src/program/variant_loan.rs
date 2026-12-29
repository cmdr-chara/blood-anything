//! Structural checks for required mutable loans from enum payloads.
use super::{
    LoanProjectionKind, adjusted_deref, direct_tail, loan_param_position, loan_path_local,
};
use crate::types::{Types, ident};
use hir::{
    Expr, PatKind,
    def::{DefKind, Res},
    def_id::DefId,
};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeckResults};

// The failure path becomes a Blood trap. Prove the panic and all its
// arguments inert, including any formatter Rust dispatches before aborting.
pub(super) fn inert_panic<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
    owner: DefId,
) -> bool {
    use crate::LangItem;
    use hir::ExprKind as E;
    use hir::intravisit::{Visitor, walk_expr};

    struct Scan<'a, 'tcx> {
        types: &'a Types<'tcx>,
        check: &'a TypeckResults<'tcx>,
        owner: DefId,
        formatter: Option<hir::HirId>,
        valid: bool,
    }

    impl<'tcx> Scan<'_, 'tcx> {
        fn inert_format(&self, value: Ty<'tcx>, debug: bool) -> Option<()> {
            let tcx = self.types.tcx;
            let value = value.peel_refs();
            if value.is_primitive_ty() || value.is_str() {
                return Some(());
            }
            if !value.ty_adt_def()?.did().is_local() {
                return None;
            }
            let symbol = if debug {
                rustc_span::sym::Debug
            } else {
                rustc_span::sym::Display
            };
            let tr = tcx.get_diagnostic_item(symbol)?;
            let method = tcx
                .associated_items(tr)
                .in_definition_order()
                .find(|item| matches!(item.kind, ty::AssocKind::Fn { .. }))?;
            let env = ty::TypingEnv::post_analysis(tcx, self.owner);
            let args = tcx.mk_args(&[value.into()]);
            let target = ty::Instance::try_resolve(tcx, env, method.def_id, args).ok()??;
            let local = target.def_id().as_local()?;
            let body = tcx.hir_maybe_body_owned_by(local)?;
            let PatKind::Binding(_, formatter, _, None) = body.params.get(1)?.pat.kind else {
                return None;
            };
            // Only allow reads, matches and literal writes to this
            // formatter. Nested formatting would need another proof.
            let mut scan = Scan {
                types: self.types,
                check: tcx.typeck(local),
                owner: target.def_id(),
                formatter: Some(formatter),
                valid: true,
            };
            scan.visit_expr(body.value);
            scan.valid.then_some(())
        }

        fn inert_call(&self, id: DefId, expr: &Expr<'tcx>, args: &[Expr<'tcx>]) -> bool {
            let tcx = self.types.tcx;
            let output = self.check.expr_ty(expr);
            if matches!(tcx.def_kind(id), DefKind::Ctor(..)) {
                return !self
                    .types
                    .has_observable_drop(output, ty::TypingEnv::post_analysis(tcx, self.owner));
            }
            if !tcx
                .lang_items()
                .clone_fn()
                .is_some_and(|item| id.krate == item.krate)
                || tcx.trait_of_assoc(id).is_some()
            {
                return false;
            }
            if tcx.is_lang_item(id, LangItem::Panic) || tcx.is_lang_item(id, LangItem::PanicFmt) {
                return true;
            }
            let Some(def) = output.ty_adt_def() else {
                return false;
            };
            let name = tcx.item_name(id);
            if tcx.is_lang_item(def.did(), LangItem::FormatArguments) {
                return matches!(name.as_str(), "new" | "from_str");
            }
            let [arg] = args else { return false };
            tcx.is_lang_item(def.did(), LangItem::FormatArgument)
                && matches!(name.as_str(), "new_debug" | "new_display")
                && self
                    .inert_format(self.check.expr_ty(arg), name.as_str() == "new_debug")
                    .is_some()
        }
    }

    impl<'tcx> Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if !self.valid || adjusted_deref(self.check, expr) {
                self.valid = false;
                return;
            }
            let tcx = self.types.tcx;
            self.valid = match expr.kind {
                E::Lit(_)
                | E::Path(_)
                | E::Field(..)
                | E::DropTemps(_)
                | E::Use(..)
                | E::AddrOf(_, hir::Mutability::Not, _) => true,
                E::Unary(hir::UnOp::Deref, base) => {
                    matches!(self.check.expr_ty(base).kind(), ty::Ref(..))
                }
                E::Match(..) => self.formatter.is_some(),
                E::Array(_) | E::Tup(_) => !self.types.has_observable_drop(
                    self.check.expr_ty(expr),
                    ty::TypingEnv::post_analysis(tcx, self.owner),
                ),
                E::Call(fun, args) if self.formatter.is_none() => {
                    matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                        if self.inert_call(id, expr, args))
                }
                E::MethodCall(_, receiver, [arg], _) if self.formatter.is_some() => {
                    loan_path_local(self.check, receiver) == self.formatter
                        && matches!(arg.kind, E::Lit(_))
                        && self
                            .check
                            .type_dependent_def_id(expr.hir_id)
                            .is_some_and(|id| {
                                tcx.lang_items()
                                    .clone_fn()
                                    .is_some_and(|item| id.krate == item.krate)
                                    && tcx.trait_of_assoc(id).is_none()
                                    && tcx.item_name(id).as_str() == "write_str"
                            })
                }
                E::Block(block, _) => block.stmts.iter().all(|stmt| match stmt.kind {
                    hir::StmtKind::Item(_) => true,
                    hir::StmtKind::Semi(inner) => self.check.expr_ty(inner).is_never(),
                    hir::StmtKind::Let(local) => {
                        local.els.is_none()
                            && matches!(local.pat.kind, PatKind::Binding(_, _, _, None))
                            && local.init.is_some_and(|init| {
                                !self.types.has_observable_drop(
                                    self.check.expr_ty(init),
                                    ty::TypingEnv::post_analysis(tcx, self.owner),
                                )
                            })
                    }
                    _ => false,
                }),
                _ => false,
            };
            if self.valid {
                walk_expr(self, expr);
            }
        }
    }

    // Closure bodies can have the expected reference type on the outer
    // block. Check the actual tail call, then walk the entire block.
    let mut tail = expr;
    loop {
        match tail.kind {
            E::Block(block, _) => {
                tail = match (block.expr, block.stmts) {
                    (Some(inner), _) => inner,
                    (
                        None,
                        [
                            hir::Stmt {
                                kind: hir::StmtKind::Semi(inner),
                                ..
                            },
                        ],
                    ) => inner,
                    _ => return false,
                };
            }
            E::DropTemps(inner) | E::Use(inner, _) => tail = inner,
            _ => break,
        }
    }
    if !check.expr_ty(tail).is_never() || !matches!(tail.kind, E::Call(..)) {
        return false;
    }
    let mut scan = Scan {
        types,
        check,
        owner,
        formatter: None,
        valid: true,
    };
    scan.visit_expr(expr);
    scan.valid
}

// Only reconstruct closed values. In particular, a block in the default
// or replacement could return a different loan before the probe completes.
fn closed_value<'tcx>(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>) -> bool {
    use hir::ExprKind as E;
    match expr.kind {
        E::Lit(_) => true,
        E::Path(ref path) => matches!(
            check.qpath_res(path, expr.hir_id),
            Res::Def(DefKind::Ctor(..) | DefKind::Const { .. }, _)
        ),
        E::Call(fun, args) => {
            matches!(fun.kind, E::Path(_))
                && matches!(check.expr_ty(fun).kind(), ty::FnDef(..))
                && args.iter().all(|arg| closed_value(check, arg))
        }
        _ => false,
    }
}

// The shape `if let Variant = *owner { *owner = replacement }` with no
// else branch: an inert re-varianting of the owner before the probe. The
// pattern must be a nullary variant of the owner enum and the assignment
// target exactly the owner place.
fn owner_variant_replacement<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    stmt: &hir::Stmt<'tcx>,
    root: hir::HirId,
) -> Option<(String, &'tcx hir::Expr<'tcx>)> {
    let (hir::StmtKind::Semi(expr) | hir::StmtKind::Expr(expr)) = stmt.kind else {
        return None;
    };
    let mut cursor = expr;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
        cursor = inner;
    }
    let hir::ExprKind::If(cond, then, None) = cursor.kind else {
        return None;
    };
    let mut cond = cond;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cond.kind {
        cond = inner;
    }
    let hir::ExprKind::Let(let_expr) = cond.kind else {
        return None;
    };
    let mut scrutinee = let_expr.init;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = scrutinee.kind {
        scrutinee = inner;
    }
    if let hir::ExprKind::Unary(hir::UnOp::Deref, inner) = scrutinee.kind {
        scrutinee = inner;
    }
    if loan_path_local(check, scrutinee) != Some(root) {
        return None;
    }
    // The pattern is a nullary variant of the owner enum.
    let variant = match let_expr.pat.kind {
        PatKind::Expr(pat_expr) => {
            let hir::PatExprKind::Path(ref qpath) = pat_expr.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(qpath, pat_expr.hir_id) else {
                return None;
            };
            let variant_did = tcx.parent(ctor);
            if tcx.def_kind(variant_did) != DefKind::Variant {
                return None;
            }
            ident(tcx.item_name(variant_did))
        }
        PatKind::TupleStruct(ref qpath, [], _) => {
            let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(qpath, let_expr.pat.hir_id)
            else {
                return None;
            };
            let variant_did = tcx.parent(ctor);
            if tcx.def_kind(variant_did) != DefKind::Variant {
                return None;
            }
            ident(tcx.item_name(variant_did))
        }
        _ => return None,
    };
    // The then block is exactly the assignment of a replacement to the
    // owner place, with nothing else in it.
    let hir::ExprKind::Block(then_block, _) = then.kind else {
        return None;
    };
    // The assignment is either the bare tail of the block or its single
    // semicolon-terminated statement.
    let mut assign = match (then_block.expr, then_block.stmts) {
        (Some(tail), []) => tail,
        (
            None,
            [
                hir::Stmt {
                    kind: hir::StmtKind::Semi(inner) | hir::StmtKind::Expr(inner),
                    ..
                },
            ],
        ) => inner,
        _ => return None,
    };
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = assign.kind {
        assign = inner;
    }
    let hir::ExprKind::Assign(place, replacement, _) = assign.kind else {
        return None;
    };
    let mut place = place;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = place.kind {
        place = inner;
    }
    let hir::ExprKind::Unary(hir::UnOp::Deref, target) = place.kind else {
        return None;
    };
    if loan_path_local(check, target) != Some(root) || !closed_value(check, replacement) {
        return None;
    }
    Some((variant, replacement))
}

// A required loan of the same type as its owner can be carried as a
// two-element vector. Prove that its second slot can be reconstructed.
pub(super) fn insertion<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    root: hir::HirId,
    owner: Ty<'tcx>,
) -> Option<LoanProjectionKind> {
    let tcx = types.tcx;
    let id = body.id().hir_id.owner.def_id.to_def_id();
    // Leading statements may only be inert variant replacements of the
    // owner in the shape `if let Variant = *owner { *owner = replacement }`:
    // the extraction performs them on the owned copy before probing, and
    // the writeback then carries exactly the state the borrow would have.
    // At most one is currently recognized.
    let hir::ExprKind::Block(block, _) = body.value.kind else {
        return None;
    };
    let mut premutation = None;
    for stmt in block.stmts {
        let Some((variant, replacement)) = owner_variant_replacement(tcx, check, stmt, root) else {
            return None;
        };
        if premutation.replace((variant, replacement.hir_id)).is_some() {
            return None;
        }
    }
    let Some(mut tail) = block.expr else {
        return None;
    };
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
        tail = inner;
    }
    let hir::ExprKind::Match(scrutinee, arms, source) = tail.kind else {
        return None;
    };
    if !matches!(source, hir::MatchSource::Normal | hir::MatchSource::Postfix) {
        return None;
    }
    let mut scrutinee = scrutinee;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = scrutinee.kind {
        scrutinee = inner;
    }
    if let hir::ExprKind::Unary(hir::UnOp::Deref, inner) = scrutinee.kind {
        scrutinee = inner;
    }
    if loan_path_local(check, scrutinee) != Some(root) {
        return None;
    }
    let [matched, fallback] = arms else {
        return None;
    };
    if fallback.guard.is_some()
        || !matches!(fallback.pat.kind, PatKind::Wild)
        || !inert_panic(types, check, fallback.body, id)
    {
        return None;
    }
    let (name, key_id, param, field, default) =
        loan_keyed_insert_variant_binding(tcx, types, check, matched, owner, body)?;
    // Temporary copies drop where Rust never runs a destructor.
    if types.handwritten_clone_data(owner)
        || types.has_observable_drop(owner, ty::TypingEnv::post_analysis(tcx, id))
    {
        return None;
    }
    Some(LoanProjectionKind::EnumVariantKeyedInsert(
        name,
        key_id,
        param,
        field,
        default,
        premutation,
    ))
}

// The inherent `BTreeMap::entry` probe.
fn inherent_tree_entry(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.trait_of_assoc(id).is_none()
        && tcx.opt_item_name(id).is_some_and(|name| name.as_str() == "entry")
        && tcx.impl_of_assoc(id).is_some_and(|imp| {
            let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            matches!(self_ty.kind(), ty::Adt(def, _) if tcx.is_diagnostic_item(rustc_span::sym::BTreeMap, def.did()))
        })
}

// Resolve entry operations against the actual enum returned by the
// standard tree probe. Its two field types identify the leaf receivers.
fn entry_method_is_std(tcx: TyCtxt<'_>, method: DefId, receiver: DefId, name: &str) -> bool {
    method.krate == receiver.krate
        && tcx.trait_of_assoc(method).is_none()
        && tcx.item_name(method).as_str() == name
        && tcx.impl_of_assoc(method).is_some_and(|imp| {
            tcx.type_of(imp)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                .is_some_and(|def| def.did() == receiver)
        })
}

fn forwards_to_entry_leaf<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    entry: ty::AdtDef<'tcx>,
    depth: usize,
) -> bool {
    if depth > 6 {
        return false;
    }
    if !method.is_local() {
        return entry.variants().iter().any(|variant| {
            let [field] = variant.fields.raw.as_slice() else {
                return false;
            };
            let ty = tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            ty.ty_adt_def().is_some_and(|def| {
                entry_method_is_std(tcx, method, def.did(), "insert")
                    || entry_method_is_std(tcx, method, def.did(), "into_mut")
            })
        });
    }
    let Some(body) = method
        .as_local()
        .and_then(|local| tcx.hir_maybe_body_owned_by(local))
    else {
        return false;
    };
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    let Some(tail) = direct_tail(body.value) else {
        return false;
    };
    let mut tail = tail;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
        tail = inner;
    }
    let hir::ExprKind::MethodCall(_, receiver, args, _) = tail.kind else {
        return false;
    };
    let Some(callee) = check.type_dependent_def_id(tail.hir_id) else {
        return false;
    };
    // The receiver peels field projections down to the self parameter.
    let self_binding = match body.params.first().map(|param| param.pat.kind) {
        Some(PatKind::Binding(_, binding, _, None)) => binding,
        _ => return false,
    };
    let mut cursor = receiver;
    loop {
        if adjusted_deref(check, cursor) {
            return false;
        }
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if let hir::ExprKind::Field(inner, _) = cursor.kind {
            cursor = inner;
            continue;
        }
        break;
    }
    if loan_path_local(check, cursor) != Some(self_binding) {
        return false;
    }
    if body.params.len() != args.len() + 1
        || args.iter().zip(&body.params[1..]).any(|(arg, param)| {
            !matches!(param.pat.kind, PatKind::Binding(_, binding, _, None)
                if loan_path_local(check, arg) == Some(binding) && !adjusted_deref(check, arg))
        })
    {
        return false;
    }
    forwards_to_entry_leaf(tcx, callee, entry, depth + 1)
}

// A local wrapper must probe its own map with the unchanged key and
// return both entry payloads without intervening effects.
fn rebinding_tree_entry<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    method: DefId,
) -> Option<ty::AdtDef<'tcx>> {
    let body = tcx.hir_maybe_body_owned_by(method.as_local()?)?;
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    // Item statements such as conditional `use` declarations are inert:
    // only the tail expression computes.
    let hir::ExprKind::Block(block, _) = body.value.kind else {
        return None;
    };
    if !block
        .stmts
        .iter()
        .all(|stmt| matches!(stmt.kind, hir::StmtKind::Item(_)))
    {
        return None;
    }
    let Some(mut tail) = block.expr else {
        return None;
    };
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
        tail = inner;
    }
    let hir::ExprKind::Match(scrutinee, arms, _) = tail.kind else {
        return None;
    };
    // Scrutinee: inherent btree entry on a field chain of the map receiver,
    // with a key derived only from the key parameter.
    let mut scrutinee = scrutinee;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = scrutinee.kind {
        scrutinee = inner;
    }
    let hir::ExprKind::MethodCall(_, map_receiver, [entry_key], _) = scrutinee.kind else {
        return None;
    };
    let Some(probe_method) = check.type_dependent_def_id(scrutinee.hir_id) else {
        return None;
    };
    if !inherent_tree_entry(tcx, probe_method) {
        return None;
    }
    let self_binding = match body.params.first().map(|param| param.pat.kind) {
        Some(PatKind::Binding(_, binding, _, None)) => binding,
        _ => return None,
    };
    let hir::ExprKind::Field(base, _) = map_receiver.kind else {
        return None;
    };
    if adjusted_deref(check, base) || loan_path_local(check, base) != Some(self_binding) {
        return None;
    }
    if !types.tree_map(check.expr_ty(map_receiver).peel_refs())
        || adjusted_deref(check, map_receiver)
    {
        return None;
    }
    // The caller supplied a String. Only accept the identity Into<String>
    // conversion, never an arbitrary zero-argument key transformation.
    let key = if let hir::ExprKind::MethodCall(_, base, [], _) = entry_key.kind {
        let conversion = check.type_dependent_def_id(entry_key.hir_id)?;
        if !tcx.is_diagnostic_item(rustc_span::sym::Into, tcx.trait_of_assoc(conversion)?)
            || adjusted_deref(check, base)
        {
            return None;
        }
        base
    } else {
        entry_key
    };
    if !matches!(key.kind, hir::ExprKind::Path(_))
        || loan_param_position(check, key, body) != Some(1)
        || adjusted_deref(check, key)
    {
        return None;
    }
    // Every arm constructs a variant around the entry binding unchanged.
    if arms.len() != 2 {
        return None;
    }
    for arm in arms {
        if arm.guard.is_some() {
            return None;
        }
        let bound = match arm.pat.kind {
            PatKind::TupleStruct(_, [inner], _) => match inner.kind {
                PatKind::Binding(_, binding, _, None) => binding,
                _ => return None,
            },
            _ => return None,
        };
        let mut construct = arm.body;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = construct.kind {
            construct = inner;
        }
        // Variant constructor applied either as a call or as a struct
        // expression with exactly one payload field, the binding unchanged.
        // The binding reaches the constructor behind any number of
        // transparent single-field constructor applications.
        let mut payload = construct;
        let binding = loop {
            if check
                .expr_ty(payload)
                .ty_adt_def()
                .is_some_and(|def| def.has_dtor(tcx))
            {
                return None;
            }
            while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = payload.kind
            {
                payload = inner;
            }
            let inner = match payload.kind {
                hir::ExprKind::Call(fun, [arg]) => {
                    let is_ctor = matches!(
                        check.expr_ty(fun).kind(),
                        ty::FnDef(id, _) if matches!(tcx.def_kind(*id), DefKind::Ctor(..))
                    );
                    if !is_ctor {
                        return None;
                    }
                    arg
                }
                hir::ExprKind::Struct(_, [field], hir::StructTailExpr::None) => field.expr,
                _ => break loan_path_local(check, payload),
            };
            payload = inner;
        };
        if binding != Some(bound) {
            return None;
        }
    }
    check.expr_ty(scrutinee).ty_adt_def()
}

fn loan_keyed_insert_variant_binding<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    arm: &hir::Arm<'tcx>,
    owner: Ty<'tcx>,
    fn_body: &hir::Body<'tcx>,
) -> Option<(String, hir::HirId, usize, Option<String>, hir::HirId)> {
    if arm.guard.is_some() {
        return None;
    }
    let PatKind::TupleStruct(ref path, [inner], dots) = arm.pat.kind else {
        return None;
    };
    if dots.as_opt_usize().is_some() {
        return None;
    }
    let PatKind::Binding(_, key, _, None) = inner.kind else {
        return None;
    };
    let binding_ty = check.node_type(key);
    let ty::Ref(_, map_ty, hir::Mutability::Mut) = binding_ty.kind() else {
        return None;
    };
    let direct = types.tree_map_parts(*map_ty);
    let (field, key_ty, value_ty) = if let Some((key_ty, value_ty)) = direct {
        (None, key_ty, value_ty)
    } else {
        let ty::Adt(def, args) = map_ty.kind() else {
            return None;
        };
        if !def.is_struct() || def.all_fields().count() != 1 {
            return None;
        }
        let single = def.all_fields().next()?;
        let field_ty = tcx
            .type_of(single.did)
            .instantiate(tcx, args)
            .skip_normalization();
        let Some((key_ty, value_ty)) = types.tree_map_parts(field_ty) else {
            return None;
        };
        (Some(ident(single.name).to_string()), key_ty, value_ty)
    };
    if value_ty != owner {
        return None;
    }
    let is_string = matches!(key_ty.kind(), ty::Adt(def, _) if tcx.is_lang_item(def.did(), crate::LangItem::String));
    if !is_string {
        return None;
    }
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, arm.pat.hir_id) else {
        return None;
    };
    let variant_did = tcx.parent(ctor);
    if tcx.def_kind(variant_did) != DefKind::Variant {
        return None;
    }
    // The arm body peels to `receiver.entry(key_expr).or_insert(default)`.
    let mut body = arm.body;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = body.kind {
        body = inner;
    }
    let hir::ExprKind::MethodCall(_, or_receiver, [default_expr], _) = body.kind else {
        return None;
    };
    let Some(or_insert) = check.type_dependent_def_id(body.hir_id) else {
        return None;
    };
    let mut entry_call = or_receiver;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = entry_call.kind {
        entry_call = inner;
    }
    let hir::ExprKind::MethodCall(_, receiver, [key_expr], _) = entry_call.kind else {
        return None;
    };
    let Some(entry_method) = check.type_dependent_def_id(entry_call.hir_id) else {
        return None;
    };
    if loan_path_local(check, receiver) != Some(key)
        || !check
            .expr_ty(key_expr)
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
        || adjusted_deref(check, or_receiver)
    {
        return None;
    }
    let entry = if inherent_tree_entry(tcx, entry_method) {
        check.expr_ty(or_receiver).ty_adt_def()?
    } else {
        rebinding_tree_entry(tcx, types, entry_method)?
    };
    let or_def = check.expr_ty(or_receiver).ty_adt_def()?;
    if !or_def.is_enum()
        || or_def.variants().len() != 2
        || or_def.has_dtor(tcx)
        || !entry.is_enum()
        || entry.variants().len() != 2
    {
        return None;
    }
    if or_insert.is_local() {
        // A local or_insert must forward transparently: the whole body is a
        // match on the entry parameter and every arm is exactly one method
        // call on the variant binding with the default parameter unchanged.
        let Some(or_body) = or_insert
            .as_local()
            .and_then(|local| tcx.hir_maybe_body_owned_by(local))
        else {
            return None;
        };
        let or_check = tcx.typeck(or_body.id().hir_id.owner.def_id);
        let Some(tail) = direct_tail(or_body.value) else {
            return None;
        };
        let mut tail = tail;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
            tail = inner;
        }
        let hir::ExprKind::Match(scrutinee, or_arms, _) = tail.kind else {
            return None;
        };
        if loan_path_local(or_check, scrutinee)
            != Some(match or_body.params.first().map(|param| param.pat.kind) {
                Some(PatKind::Binding(_, binding, _, None)) => binding,
                _ => return None,
            })
        {
            return None;
        }
        let default_param = match or_body.params.get(1).map(|param| param.pat.kind) {
            Some(PatKind::Binding(_, binding, _, None)) => binding,
            _ => return None,
        };
        if or_arms.len() != 2 {
            return None;
        }
        for or_arm in or_arms {
            if or_arm.guard.is_some() {
                return None;
            }
            let mut forward = or_arm.body;
            while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = forward.kind
            {
                forward = inner;
            }
            // Occupied forwards into the entry without touching the
            // default; vacant consumes it unchanged. Both shapes are the
            // same probe-or-insert on the map.
            let (forward_receiver, forward_args) = match forward.kind {
                hir::ExprKind::MethodCall(_, receiver, args, _) if args.len() <= 1 => {
                    (receiver, args)
                }
                _ => return None,
            };
            // The receiver is the entry variant binding of this arm.
            let bound = match or_arm.pat.kind {
                PatKind::TupleStruct(_, [bound], _) => match bound.kind {
                    PatKind::Binding(_, binding, _, None) => binding,
                    _ => return None,
                },
                PatKind::Struct(_, [field], _) => match field.pat.kind {
                    PatKind::Binding(_, binding, _, None) => binding,
                    _ => return None,
                },
                _ => return None,
            };
            if loan_path_local(or_check, forward_receiver) != Some(bound)
                || adjusted_deref(or_check, forward_receiver)
            {
                return None;
            }
            if let [forward_default] = forward_args {
                if loan_path_local(or_check, forward_default) != Some(default_param) {
                    return None;
                }
            }
            // The forwarded method must bottom out in the standard entry
            // leaf operations; anything else computes outside the probe.
            let Some(leaf_method) = or_check.type_dependent_def_id(forward.hir_id) else {
                return None;
            };
            if !forwards_to_entry_leaf(tcx, leaf_method, entry, 0) {
                return None;
            }
        }
    } else if !entry_method_is_std(tcx, or_insert, entry.did(), "or_insert") {
        return None;
    }
    if !closed_value(check, default_expr)
        || adjusted_deref(check, receiver)
        || adjusted_deref(check, key_expr)
        || adjusted_deref(check, default_expr)
    {
        return None;
    }
    // The probe compares string content, so the key expression must be a
    // str or String form of exactly one parameter: the plain path, or an
    // identity conversion of it. Only Clone and ToOwned preserve the
    // content bit-for-bit; both are sealed to the standard library for the
    // foreign string types by the orphan rules, so resolving the trait is
    // the whole proof.
    let param = loan_param_position(check, key_expr, fn_body).or_else(|| {
        let mut cursor = key_expr;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let hir::ExprKind::MethodCall(_, receiver, [], _) = cursor.kind else {
            return None;
        };
        let Some(method) = check.type_dependent_def_id(cursor.hir_id) else {
            return None;
        };
        let identity = tcx.trait_of_assoc(method).is_some_and(|tr| {
            tcx.is_lang_item(tr, crate::LangItem::Clone)
                || tcx.is_diagnostic_item(rustc_span::Symbol::intern("ToOwned"), tr)
        });
        if !identity {
            return None;
        }
        let text = check.expr_ty(receiver).peel_refs();
        if adjusted_deref(check, receiver)
            || !(text.is_str()
                || text
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String)))
        {
            return None;
        }
        loan_param_position(check, receiver, fn_body)
    })?;
    if !matches!(
        fn_body.params.get(param)?.pat.kind,
        PatKind::Binding(hir::BindingMode::NONE, _, _, None)
    ) {
        return None;
    }
    Some((
        ident(tcx.item_name(variant_did)),
        key_expr.hir_id,
        param,
        field,
        default_expr.hir_id,
    ))
}
