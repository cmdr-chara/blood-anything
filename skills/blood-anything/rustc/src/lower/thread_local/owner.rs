//! Transfer a parameter to a real thread-local slot. Linear tickets retain
//! the allocation, vtable and Drop glue. Copyable function pointers instead
//! use a stable handle so the previous callback can be returned intact.
use super::*;
use crate::lower::cell_path::unchanged;
use crate::program::builtin_reborrow;
use crate::types::Types;

enum Transfer {
    Assign { wrap: bool },
    Exchange,
}

pub(crate) struct ThreadOwner {
    pub index: usize,
    key: DefId,
    optional: bool,
    transfer: Transfer,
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

fn callback_value<'tcx>(tcx: TyCtxt<'tcx>, inner: Ty<'tcx>) -> bool {
    match *inner.kind() {
        ty::FnPtr(..) => true,
        ty::Adt(def, args) if def.is_struct() && args.is_empty() => {
            let fields = &def.non_enum_variant().fields;
            !fields.is_empty()
                && fields.iter().all(|field| {
                    matches!(tcx.type_of(field.did).skip_binder().kind(), ty::FnPtr(..))
                })
        }
        _ => false,
    }
}

pub(super) fn resolves<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    site: hir::HirId,
    id: DefId,
) -> bool {
    let env = ty::TypingEnv::post_analysis(tcx, site.owner.def_id);
    ty::Instance::try_resolve(tcx, env, id, check.node_args(site))
        .is_ok_and(|instance| instance.is_some_and(|item| item.def_id() == id))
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
        if input.has_non_region_param() || input.has_escaping_bound_vars() {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
        let exchange = optional.is_some()
            && callback_value(tcx, inner)
            && tcx.type_is_copy_modulo_regions(env, input);
        if !exchange
            && (!matches!(inner.kind(), ty::Adt(def, _) if !def.is_union())
                || !input.needs_drop(tcx, env))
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
            let expr = if exchange {
                // Unlike assignment, the old value must flow out of each
                // wrapper unchanged. Reject discarded or transformed results.
                let tail = access::tail(check, body.value)?;
                if !unchanged(tcx, check, tail)
                    || tcx.erase_and_anonymize_regions(check.expr_ty(tail)) != erased
                {
                    return None;
                }
                tail
            } else {
                first(body.value)?
            };
            // Follow direct local calls with inert arguments only. The regular
            // call lowering also requires the callee to carry the same proof.
            if let E::Call(callee, args) = expr.kind {
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                if exchange && !resolves(tcx, check, callee.hir_id, id) {
                    return None;
                }
                position = args
                    .iter()
                    .position(|arg| local(tcx, check, arg, binding))?;
                for (i, arg) in args.iter().enumerate() {
                    if i == position {
                        continue;
                    }
                    if !inert(check, arg) || exchange && access::local(arg, binding) {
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
            let transfer = if exchange {
                if !builtin_reborrow(check.expr_adjustments(receiver))
                    || !resolves(tcx, check, expr.hir_id, method)
                {
                    return None;
                }
                exchange_slot(tcx, check, args.type_at(0), callback, binding, erased)?;
                Transfer::Exchange
            } else {
                let wrap = assignment(types, check, args.type_at(0), callback, binding, erased)?;
                Transfer::Assign { wrap }
            };
            return Some(Self {
                index,
                key,
                optional: optional.is_some(),
                transfer,
                site: forwarded.unwrap_or(callback.hir_id),
            });
        }
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        if self.exchanges() {
            let handle = callback_handle(types, self.key);
            return format!("Option<{handle}>");
        }
        owner_type(types, self.key, self.optional)
    }

    pub(crate) fn exchanges(&self) -> bool {
        matches!(self.transfer, Transfer::Exchange)
    }

    pub(crate) fn forwards(&self, next: &Self, arg: hir::HirId) -> bool {
        self.site == arg
            && self.key == next.key
            && self.optional == next.optional
            && self.exchanges() == next.exchanges()
    }
}

pub(super) fn callback_handle(types: &Types<'_>, key: DefId) -> String {
    let handle = format!("BaThreadCallback{}", key.index.as_u32());
    types
        .witness_declarations
        .borrow_mut()
        .entry(handle.clone())
        .or_insert_with(|| format!("pub struct {handle} {{ ticket: u64 }}"));
    handle
}

fn exchange_slot<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    state: Ty<'tcx>,
    callback: &Expr<'tcx>,
    binding: hir::HirId,
    input: Ty<'tcx>,
) -> Option<()> {
    let ty::Adt(cell, contents) = *state.kind() else {
        return None;
    };
    let E::Closure(closure) = callback.kind else {
        return None;
    };
    let body = tcx.hir_body(closure.body);
    let call = access::tail(check, body.value)?;
    let (method, site, target, value) = match call.kind {
        E::MethodCall(_, target, [value], _) => (
            check.type_dependent_def_id(call.hir_id)?,
            call.hir_id,
            target,
            value,
        ),
        E::Call(callee, [target, value]) if let E::Path(ref path) = callee.kind => {
            let Res::Def(DefKind::AssocFn, method) = check.qpath_res(path, callee.hir_id) else {
                return None;
            };
            (method, callee.hir_id, target, value)
        }
        _ => return None,
    };
    (tcx.is_diagnostic_item(sym::Cell, cell.did())
        && tcx.erase_and_anonymize_regions(contents.type_at(0)) == input
        && access::local(target, access::binding(body)?)
        && builtin_reborrow(check.expr_adjustments(target))
        && local(tcx, check, value, binding)
        && unchanged(tcx, check, call)
        && tcx.trait_of_assoc(method).is_none()
        && tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .skip_binder()
            .ty_adt_def()?
            == cell
        && tcx.item_name(method).as_str() == "replace"
        && resolves(tcx, check, site, method))
    .then_some(())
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
        let kind = if owner.exchanges() {
            "Exchange"
        } else {
            "Store"
        };
        let service = format!("BaThread{kind}{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local service name collision".into());
        }
        let (signature, value) = match owner.transfer {
            // The host exchanges actual pointers in the current thread's
            // Cell. Returning a handle neither invokes nor consumes it.
            Transfer::Exchange => (format!("fn replace(value: {ty}) -> {ty}"), param.clone()),
            Transfer::Assign { wrap } => {
                // Consume before entering LocalKey::with. Assign under the
                // guard so the old value drops before the borrow ends.
                let (payload, value) = if wrap {
                    (format!("Option<{ty}>"), format!(".Some(move {param})"))
                } else {
                    (ty.clone(), param.clone())
                };
                (
                    format!("fn replace(move value: {payload})"),
                    format!("move {value}"),
                )
            }
        };
        let declaration = format!("pub service {service} {{\n    {signature};\n}}");
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations
            .entry(service.clone())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("incompatible thread-local owner".into());
        }
        self.effects.needs.insert(service.clone());
        Ok(Some(format!("{service}.replace({value})")))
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
