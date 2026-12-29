//! A shared field reference points at the actual slot or buffer in its
//! host. A strong owner requires an explicit clone or successful upgrade.
use super::*;

#[derive(PartialEq)]
pub(super) struct Handle {
    kind: Kind,
    optional: bool,
}

#[derive(PartialEq)]
enum Kind {
    RcSlot,
    RcOwner,
    Upgrade {
        guarded: bool,
        message: Option<rustc_span::Symbol>,
    },
    Field,
    Payload,
    Slice,
}

pub(super) fn tied(types: &Types<'_>, body: &hir::Body<'_>) -> bool {
    let sig = types
        .tcx
        .fn_sig(body.id().hir_id.owner.def_id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let Some(&first) = sig.inputs().first() else {
        return false;
    };
    let ty::Ref(region, _, hir::Mutability::Not) = *first.kind() else {
        return false;
    };
    let out = types.option_payload(sig.output()).unwrap_or(sig.output());
    matches!(region.kind(), ty::ReBound(..))
        && matches!(*out.kind(), ty::Ref(r, _, hir::Mutability::Not) if r == region)
}

// The only overloaded step must be the standard shared Vec dereference.
// Follow rustc's intermediate types, allowing builtin shared reborrows.
fn vec_slice_adjustments<'tcx>(
    check: &TypeckResults<'tcx>,
    tail: &Expr<'_>,
    vector: Ty<'tcx>,
    slice: Ty<'tcx>,
) -> bool {
    let mut current = check.expr_ty(tail);
    for adj in check.expr_adjustments(tail) {
        let valid = match (&adj.kind, *current.kind()) {
            (Adjust::Deref(DerefAdjustKind::Builtin), ty::Ref(_, inner, hir::Mutability::Not)) => {
                adj.target == inner
            }
            (Adjust::Deref(DerefAdjustKind::Overloaded(op)), _) => {
                op.mutbl == hir::Mutability::Not && current == vector && adj.target == slice
            }
            (Adjust::Borrow(ty::adjustment::AutoBorrow::Ref(..)), _) => {
                matches!(*adj.target.kind(), ty::Ref(_, t, hir::Mutability::Not) if t == current)
            }
            _ => false,
        };
        if !valid {
            return false;
        }
        current = adj.target;
    }
    matches!(*current.kind(), ty::Ref(_, t, hir::Mutability::Not) if t == slice)
}

impl Handle {
    pub(super) fn borrowed(&self) -> bool {
        !matches!(self.kind, Kind::RcOwner | Kind::Upgrade { .. })
    }

    fn prove_upgrade<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        tail: &'tcx Expr<'tcx>,
        rc: Ty<'tcx>,
        optional: bool,
    ) -> Option<(CellPath, Self)> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let (call, message) = if optional {
            (tail, None)
        } else {
            let E::MethodCall(_, base, [arg], _) = tail.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(tail.hir_id)?;
            let E::Lit(lit) = arg.kind else { return None };
            let LitKind::Str(text, _) = lit.node else {
                return None;
            };
            if !types.is_option_method(method)
                || tcx.item_name(method).as_str() != "expect"
                || !builtin_reborrow(check.expr_adjustments(arg))
            {
                return None;
            }
            (base, Some(text))
        };
        let (field, weak) = types.weak_upgrade(check, call, rc)?;
        let (path, guarded) =
            if check.expr_ty(field) == weak && builtin_reborrow(check.expr_adjustments(field)) {
                (CellPath::field(types, body, field)?, false)
            } else {
                // A failing expect must not release a guard before its panic.
                if message.is_some() {
                    return None;
                }
                let (path, payload) = CellPath::prove(types, body, field, "borrow")?;
                if payload != weak {
                    return None;
                }
                (path, true)
            };
        Some((
            path,
            Self {
                kind: Kind::Upgrade { guarded, message },
                optional,
            },
        ))
    }

    pub(super) fn prove_rc<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        tail: &'tcx Expr<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<(CellPath, Self)> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let inner = types.option_payload(result);
        let output = inner.unwrap_or(result);
        let optional = inner.is_some();
        let borrowed = output.is_ref();
        let expected = match *output.kind() {
            ty::Ref(_, rc, hir::Mutability::Not) if tied(types, body) => rc,
            _ => output,
        };
        let target = types.rc_target(expected)?;
        if target.is_str() || target.has_non_region_param() {
            return None;
        }
        // Reject handles carrying a second, unrelated loan in their payload.
        let sig = tcx
            .fn_sig(body.id().hir_id.owner.def_id)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let rc = types
            .option_payload(sig.output())
            .unwrap_or(sig.output())
            .peel_refs();
        if types
            .rc_target(rc)?
            .walk()
            .any(|a| a.as_region().is_some_and(|r| !r.is_static()))
        {
            return None;
        }
        if !borrowed
            && let Some(handle) = Self::prove_upgrade(types, body, tail, expected, optional)
        {
            return Some(handle);
        }
        let place = match tail.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field)
                if borrowed && !optional && check.expr_adjustments(field).is_empty() =>
            {
                field
            }
            E::MethodCall(_, field, [], _) => {
                let method = check.type_dependent_def_id(tail.hir_id)?;
                let ty = check.expr_ty(field);
                if !builtin_reborrow(check.expr_adjustments(field))
                    || !matches!(*check.expr_ty_adjusted(field).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == ty)
                {
                    return None;
                }
                if borrowed {
                    if !optional
                        || !types.is_option_method(method)
                        || tcx.item_name(method).as_str() != "as_ref"
                    {
                        return None;
                    }
                } else if !tcx.is_lang_item(method, crate::LangItem::CloneFn)
                    || check.node_args(tail.hir_id).type_at(0) != ty
                {
                    return None;
                }
                field
            }
            E::Call(fun, [arg]) if !borrowed => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field) = arg.kind else {
                    return None;
                };
                let ty::FnDef(method, args) = *check.expr_ty(fun).kind() else {
                    return None;
                };
                if check.qpath_res(path, fun.hir_id) != Res::Def(DefKind::AssocFn, method)
                    || !tcx.is_lang_item(method, crate::LangItem::CloneFn)
                    || args.skip_binder().type_at(0) != check.expr_ty(field)
                    || !check.expr_adjustments(fun).is_empty()
                    || !check.expr_adjustments(field).is_empty()
                    || !builtin_reborrow(check.expr_adjustments(arg))
                    || check.expr_ty_adjusted(arg) != check.expr_ty(arg)
                {
                    return None;
                }
                field
            }
            _ => return None,
        };
        let field = check.expr_ty(place);
        let handle = if optional {
            types.option_payload(field)?
        } else {
            field
        };
        // Standard Rc with the global allocator and Option<Rc<_>> have
        // unique standard Clone implementations, including for dyn targets.
        if tcx.erase_and_anonymize_regions(handle) != tcx.erase_and_anonymize_regions(expected) {
            return None;
        }
        Some((
            CellPath::field(types, body, place)?,
            Self {
                kind: if borrowed {
                    Kind::RcSlot
                } else {
                    Kind::RcOwner
                },
                optional,
            },
        ))
    }

    // The lifetime on each public signature still names the source even
    // where type checking has already erased it on the expressions.
    pub(super) fn prove_loan<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        tail: &'tcx Expr<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<(CellPath, Self)> {
        let tcx = types.tcx;
        let id = body.id().hir_id.owner.def_id;
        if !tied(types, body) || track_caller(tcx, id.to_def_id()) {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let sig = tcx
            .fn_sig(id)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let declared = types.option_payload(sig.output()).unwrap_or(sig.output());
        let ty::Ref(_, target, hir::Mutability::Not) = *declared.kind() else {
            return None;
        };
        if target.has_aliases()
            || target.has_non_region_param()
            || target
                .walk()
                .any(|a| a.as_region().is_some_and(|r| !r.is_static()))
            || types.rc_target(target).is_some()
            || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(tail))
                != tcx.erase_and_anonymize_regions(result)
        {
            return None;
        }
        let optional = types.option_payload(result).is_some();
        let (place, kind) = match tail.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field)
                if !optional && check.expr_adjustments(field).is_empty() =>
            {
                let value = check.expr_ty(field);
                let kind = if let ty::Slice(element) = *target.kind() {
                    if types.vec_element(value)? != element
                        || !matches!(*value.kind(), ty::Adt(_, args) if types.global_allocator(args))
                        || !vec_slice_adjustments(check, tail, value, target)
                    {
                        return None;
                    }
                    Kind::Slice
                } else if value == target
                    && value.ty_adt_def().is_some()
                    && builtin_reborrow(check.expr_adjustments(tail))
                {
                    Kind::Field
                } else {
                    return None;
                };
                (field, kind)
            }
            E::MethodCall(_, field, [], _)
                if optional && check.expr_adjustments(tail).is_empty() =>
            {
                let method = check.type_dependent_def_id(tail.hir_id)?;
                let value = check.expr_ty(field);
                if !types.is_option_method(method)
                    || tcx.item_name(method).as_str() != "as_ref"
                    || types.option_payload(value)? != target
                    || target.ty_adt_def().is_none()
                    || !builtin_reborrow(check.expr_adjustments(field))
                    || !matches!(*check.expr_ty_adjusted(field).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == value)
                {
                    return None;
                }
                (field, Kind::Payload)
            }
            _ => return None,
        };
        let path = CellPath::field(types, body, place)?;
        // Retain the established ABI for fields available in a partial view.
        if types.nested_view_getter(body, result).is_some()
            || types.snapshot_ref(declared)
                && types
                    .input_type(body, 0, check.pat_ty(body.params.first()?.pat), None)
                    .is_ok()
        {
            return None;
        }
        Some((path, Self { kind, optional }))
    }

    fn suffix(&self, path: &CellPath) -> String {
        let kind = match self.kind {
            Kind::RcSlot => "RcFieldSlot",
            Kind::RcOwner => "RcFieldOwner",
            Kind::Upgrade { guarded: true, .. } => "WeakCell",
            Kind::Upgrade {
                message: Some(_), ..
            } => "WeakExpect",
            Kind::Upgrade { .. } => "WeakField",
            Kind::Field => "FieldLoan",
            Kind::Payload => "PayloadLoan",
            Kind::Slice => "SliceLoan",
        };
        format!("{kind}{}", path.name())
    }

    pub(super) fn output(&self, types: &Types<'_>, path: &CellPath) -> Code {
        let name = format!("Ba{}", self.suffix(path));
        let decl = format!("pub linear struct {name} {{ ticket: u64 }}");
        if types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting field ticket".into());
        }
        if self.optional {
            Ok(format!("Option<{name}>"))
        } else {
            Ok(name)
        }
    }

    pub(super) fn lower(&self, lower: &mut Lower<'_, '_>, path: &CellPath) -> Code {
        let suffix = self.suffix(path);
        let name = format!("Ba{suffix}");
        let provider = format!("BaGet{suffix}");
        if lower.unique_local(provider.clone()) != provider {
            return Err("shadowed field provider".into());
        }
        let result = self.output(&lower.program.types, path)?;
        let field = path.describe(lower.tcx);
        let method = if self.borrowed() { "borrow" } else { "retain" };
        let input = &lower.program.functions[&lower.key].params[0].0;
        let contract = match self.kind {
            Kind::Upgrade { guarded, message } => {
                let source = if guarded {
                    "Borrow the RefCell and upgrade its Weak before releasing the guard."
                } else {
                    "Upgrade the original Weak once."
                };
                let expired = if message.is_some() {
                    "\n    fn expired(message: str);"
                } else {
                    ""
                };
                let declaration = format!(
                    "pub service {provider} {{
    // {field}
    // {source} Outer None means unwind, inner None means expired.
    // Release drops the strong owner. Drain live tickets on host unwind.
    fn upgrade(token: u64) -> Option<Option<{name}>>;{expired}
    fn release(move value: {name});
}}"
                );
                let mut value = format!(
                    "match move {provider}.upgrade({input}.token) {{ .Some(v) => move v, .None => {{ assert false }} }}"
                );
                if let Some(text) = message {
                    let literal = string_literal(text.as_str())?;
                    let upgraded = lower.unique_local("baUpgraded".into());
                    value = format!(
                        "let {upgraded} = {value}\n    match move {upgraded} {{ .Some(owner) => move owner, .None => {{ {provider}.expired({literal}); assert false }} }}"
                    );
                }
                return Self::emit(lower, provider, declaration, value);
            }
            Kind::RcOwner => "Clone the Rc once. Release drops the returned owner.",
            Kind::RcSlot => {
                "Lend the physical Rc slot within the receiver's lifetime. Release ends this loan."
            }
            Kind::Field => "Lend the physical field until release within the receiver's lifetime.",
            Kind::Payload => {
                "Lend the present payload until release within the receiver's lifetime."
            }
            Kind::Slice => {
                "Lend the original buffer and length until release within the receiver's lifetime."
            }
        };
        let decl = format!(
            "pub service {provider} {{
    // {field}
    // {contract} Drain live tickets on host unwind.
    fn {method}(token: u64) -> {result};
    fn release(move value: {name});
}}"
        );
        Self::emit(
            lower,
            provider.clone(),
            decl,
            format!("move {provider}.{method}({input}.token)"),
        )
    }

    fn emit(lower: &mut Lower<'_, '_>, provider: String, decl: String, value: String) -> Code {
        if lower
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(provider.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting field access".into());
        }
        lower.effects.needs.insert(provider);
        Ok(format!("{{\n    {value}\n}}"))
    }
}
