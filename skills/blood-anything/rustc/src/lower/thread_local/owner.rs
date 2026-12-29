//! A linear ticket carries one owned Rust value. Only admit an unconditional
//! move from a parameter to a real thread-local slot. The host retains the
//! allocation, vtable and Drop glue, including when TLS initialization fails.
use super::*;
use crate::lower::cell_path::unchanged;
use crate::types::Types;

pub(crate) struct ThreadOwner {
    pub index: usize,
    key: DefId,
    optional: bool,
    wrap: bool,
    site: hir::HirId,
}

fn local<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'_>,
    id: hir::HirId,
) -> bool {
    matches!(expr.kind, E::Path(ref path) if check.qpath_res(path, expr.hir_id) == Res::Local(id))
        && unchanged(tcx, check, expr)
}

// Blocks may introduce scopes, but evaluating a sibling expression before
// consuming the ticket could unwind and require a different Drop path.
fn first<'tcx>(mut expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    while let E::Block(block, None) = expr.kind {
        expr = match block.stmts.first().map(|s| s.kind) {
            Some(StmtKind::Semi(e) | StmtKind::Expr(e)) => e,
            Some(_) => return None,
            None => block.expr?,
        };
    }
    Some(expr)
}

fn inert(check: &TypeckResults<'_>, arg: &Expr<'_>) -> bool {
    check.expr_adjustments(arg).is_empty()
        && match arg.kind {
            E::Lit(_) => true,
            E::Path(ref path) => matches!(check.qpath_res(path, arg.hir_id), Res::Local(_)),
            _ => false,
        }
}

impl ThreadOwner {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        index: usize,
        input: Ty<'tcx>,
    ) -> Option<Self> {
        let optional = types.option_payload(input);
        let tcx = types.tcx;
        let inner = optional.unwrap_or(input);
        if !matches!(inner.kind(), ty::Adt(def, _) if !def.is_union())
            || input.has_non_region_param()
            || input.has_escaping_bound_vars()
            || !input.needs_drop(
                tcx,
                ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id),
            )
        {
            return None;
        }
        let erased = tcx.erase_and_anonymize_regions(input);
        let mut seen = HashSet::new();
        let mut position = index;
        let mut forwarded = None;
        loop {
            if !seen.insert(body.id()) {
                return None;
            }
            let check = tcx.typeck_body(body.id());
            let param = body.params.get(position)?;
            let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
                return None;
            };
            let env = ty::TypingEnv::post_analysis(tcx, binding.owner.def_id);
            // Check the declaration too. HIR expression types may erase
            // regions, while higher-ranked arguments inside dyn Fn remain
            // valid as long as the owner has no escaping lifetime.
            let id = binding.owner.def_id.to_def_id();
            if !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
                return None;
            }
            let declared = *tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_binder()
                .inputs()
                .get(position)?;
            if track_caller(tcx, id)
                || declared.has_non_region_param()
                || declared.has_escaping_bound_vars()
                || declared.walk().any(|arg| {
                    arg.as_region()
                        .is_some_and(|region| matches!(region.kind(), ty::ReEarlyParam(_)))
                })
                || tcx.erase_and_anonymize_regions(check.pat_ty(param.pat)) != erased
                || body.params.iter().enumerate().any(|(i, p)| {
                    i != position
                        && (!matches!(
                            p.pat.kind,
                            PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                        ) || !tcx.type_is_copy_modulo_regions(env, check.pat_ty(p.pat)))
                })
            {
                return None;
            }
            let expr = first(body.value)?;
            // Follow direct local calls with inert arguments only. The regular
            // call lowering also requires the callee to carry the same proof.
            if let E::Call(callee, args) = expr.kind {
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                position = args
                    .iter()
                    .position(|arg| local(tcx, check, arg, binding))?;
                for (i, arg) in args.iter().enumerate() {
                    if i == position {
                        continue;
                    }
                    if !inert(check, arg) {
                        return None;
                    }
                }
                forwarded.get_or_insert(args[position].hir_id);
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let E::MethodCall(_, receiver, [callback], _) = expr.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(expr.hir_id)?;
            let (key, args, _) =
                thread_key(tcx, check, method, receiver, check.expr_ty(receiver)).ok()??;
            if tcx.item_name(method).as_str() != "with" {
                return None;
            }
            let wrap = assignment(types, check, args.type_at(0), callback, binding, erased)?;
            return Some(Self {
                index,
                key,
                optional: optional.is_some(),
                wrap,
                site: forwarded.unwrap_or(callback.hir_id),
            });
        }
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        owner_type(types, self.key, self.optional)
    }

    pub(crate) fn forwards(&self, next: &Self, arg: hir::HirId) -> bool {
        self.site == arg && self.key == next.key && self.optional == next.optional
    }
}

fn owner_type(types: &Types<'_>, key: DefId, optional: bool) -> String {
    thread_ticket(
        types,
        format!("BaOpaqueThreadOwner{}", key.index.as_u32()),
        optional,
    )
}

fn thread_ticket(types: &Types<'_>, owner: String, optional: bool) -> String {
    types
        .witness_declarations
        .borrow_mut()
        .entry(owner.clone())
        .or_insert_with(|| format!("pub linear struct {owner} {{ ticket: u64 }}"));
    if optional {
        format!("Option<{owner}>")
    } else {
        owner
    }
}

mod load;
pub(crate) use load::ThreadLoad;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn transfer_owner(
        &mut self,
        key: DefId,
        callback: &Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let function = &self.program.functions[&self.key];
        let Some(owner) = function
            .thread_owner
            .as_ref()
            .filter(|owner| owner.site == callback.hir_id && owner.key == key)
        else {
            return Ok(None);
        };
        let (param, ty) = &function.params[owner.index];
        let service = format!("BaThreadStore{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local service name collision".into());
        }
        let (payload, value) = if owner.wrap {
            (format!("Option<{ty}>"), format!(".Some(move {param})"))
        } else {
            (ty.clone(), param.clone())
        };
        // The provider consumes a ticket before entering LocalKey::with.
        // It assigns under borrow_mut(), dropping the old value under that
        // guard. On a conflict the incoming owner drops during unwinding.
        let declaration =
            format!("pub service {service} {{\n    fn replace(move value: {payload});\n}}");
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations
            .entry(service.clone())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("incompatible thread-local owner".into());
        }
        self.effects.needs.insert(service.clone());
        Ok(Some(format!("{service}.replace(move {value})")))
    }
}

// Prove that the only callback effect is a standard RefCell assignment.
// Return whether the RHS constructs a fresh Some around the captured owner.
fn assignment<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    cell_ty: Ty<'tcx>,
    callback: &Expr<'tcx>,
    binding: hir::HirId,
    erased: Ty<'tcx>,
) -> Option<bool> {
    let tcx = types.tcx;
    let ty::Adt(cell, contents) = *cell_ty.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::RefCell, cell.did()) {
        return None;
    }
    let E::Closure(closure) = callback.kind else {
        return None;
    };
    let action = tcx.hir_body(closure.body);
    let [slot] = action.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = slot.pat.kind else {
        return None;
    };
    let mut assignment = action.value;
    while let E::Block(block, None) = assignment.kind {
        assignment = match (block.stmts, block.expr) {
            ([], Some(tail)) => tail,
            ([stmt], None) if let StmtKind::Semi(e) = stmt.kind => e,
            _ => return None,
        };
    }
    let E::Assign(lhs, rhs, _) = assignment.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, guard) = lhs.kind else {
        return None;
    };
    let E::MethodCall(_, target, [], _) = guard.kind else {
        return None;
    };
    let E::Path(ref target_path) = target.kind else {
        return None;
    };
    let borrow = check.type_dependent_def_id(guard.hir_id)?;
    let payload = contents.type_at(0);
    if check.qpath_res(target_path, target.hir_id) != Res::Local(handle)
        || tcx.erase_and_anonymize_regions(check.expr_ty(target).peel_refs())
            != tcx.erase_and_anonymize_regions(cell_ty)
        || tcx.trait_of_assoc(borrow).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(borrow)?)
            .skip_binder()
            .ty_adt_def()?
            != cell
        || tcx.item_name(borrow).as_str() != "borrow_mut"
        || tcx.erase_and_anonymize_regions(check.expr_ty(lhs))
            != tcx.erase_and_anonymize_regions(payload)
        || tcx.erase_and_anonymize_regions(check.expr_ty(rhs))
            != tcx.erase_and_anonymize_regions(payload)
        || !unchanged(tcx, check, rhs)
    {
        return None;
    }
    match rhs.kind {
        E::Call(ctor, [value])
            if let E::Path(ref path) = ctor.kind
                && let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, ctor.hir_id)
                && tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionSome)
                && types.option_payload(erased).is_none()
                && types.option_payload(tcx.erase_and_anonymize_regions(payload))
                    == Some(erased)
                && local(tcx, check, value, binding) =>
        {
            Some(true)
        }
        _ if tcx.erase_and_anonymize_regions(payload) == erased
            && local(tcx, check, rhs, binding) =>
        {
            Some(false)
        }
        _ => None,
    }
}
