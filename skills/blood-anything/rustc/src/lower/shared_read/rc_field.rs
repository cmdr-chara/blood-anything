//! A shared field reference points at the actual Rc slot, not at its
//! allocation. Only an explicit Clone creates another strong owner.
use super::*;

#[derive(PartialEq)]
pub(super) struct Handle {
    pub(super) borrowed: bool,
    optional: bool,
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

impl Handle {
    pub(super) fn prove<'tcx>(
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
            Self { borrowed, optional },
        ))
    }

    fn suffix(&self, path: &CellPath) -> String {
        let kind = if self.borrowed { "Slot" } else { "Owner" };
        format!("RcField{kind}{}", path.name())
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
            return Err("conflicting Rc field ticket".into());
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
            return Err("shadowed Rc field provider".into());
        }
        let result = self.output(&lower.program.types, path)?;
        let field = path.describe(lower.tcx);
        let (method, contract) = if self.borrowed {
            (
                "borrow",
                "Lend the physical Rc slot within the receiver's lifetime. Release ends this loan.",
            )
        } else {
            (
                "retain",
                "Clone the Rc once. Release drops the returned owner.",
            )
        };
        let decl = format!(
            "pub service {provider} {{
    // {field}
    // {contract} Drain live tickets on host unwind.
    fn {method}(token: u64) -> {result};
    fn release(move value: {name});
}}"
        );
        if lower
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(provider.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting Rc field access".into());
        }
        lower.effects.needs.insert(provider.clone());
        let input = &lower.program.functions[&lower.key].params[0].0;
        Ok(format!(
            "{{\n    move {provider}.{method}({input}.token)\n}}"
        ))
    }
}
