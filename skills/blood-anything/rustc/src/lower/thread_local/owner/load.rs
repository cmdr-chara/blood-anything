//! Reading the original cell creates a fresh strong reference. Only the
//! caller that returns it directly can currently consume this result.
use super::*;
use crate::program::direct_tail;

pub(crate) struct ThreadLoad {
    key: DefId,
    optional: bool,
    callback: hir::HirId,
    callee: Option<DefId>,
}

impl ThreadLoad {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let optional = types.option_payload(output);
        types.rc_target(optional.unwrap_or(output))?;
        let tcx = types.tcx;
        let output = tcx.erase_and_anonymize_regions(output);
        let mut callee = None;
        let mut seen = HashSet::new();
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            if body
                .params
                .iter()
                .any(|p| !tcx.type_is_copy_modulo_regions(env, check.pat_ty(p.pat)))
            {
                return None;
            }
            let tail = direct_tail(body.value)?;
            if tcx.erase_and_anonymize_regions(check.expr_ty(tail)) != output
                || !unchanged(tcx, check, tail)
            {
                return None;
            }
            if let E::Call(function, args) = tail.kind {
                let E::Path(ref path) = function.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, function.hir_id) else {
                    return None;
                };
                if args.iter().any(|arg| !inert(check, arg)) {
                    return None;
                }
                callee.get_or_insert(target);
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                continue;
            }
            let E::MethodCall(_, receiver, [callback], _) = tail.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(tail.hir_id)?;
            let (key, args, _) =
                thread_key(tcx, check, method, receiver, check.expr_ty(receiver)).ok()??;
            if tcx.item_name(method).as_str() != "with" {
                return None;
            }
            prove_clone(tcx, check, args.type_at(0), callback, output)?;
            return Some(Self {
                key,
                optional: optional.is_some(),
                callback: callback.hir_id,
                callee,
            });
        }
        None
    }

    pub(crate) fn output(&self, types: &Types<'_>) -> String {
        owner_type(types, self.key, self.optional)
    }

    pub(crate) fn forwards(&self, next: &Self, id: DefId) -> bool {
        self.callee == Some(id) && self.key == next.key && self.optional == next.optional
    }
}

// The selected Clone must be the standard operation on the Rc or Option
// itself. Cloning a Ref, a custom wrapper or a projected payload may have
// other observable behavior.
fn prove_clone<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    cell_ty: Ty<'tcx>,
    callback: &Expr<'tcx>,
    output: Ty<'tcx>,
) -> Option<()> {
    let ty::Adt(cell, args) = *cell_ty.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::RefCell, cell.did())
        || tcx.erase_and_anonymize_regions(args.type_at(0)) != output
    {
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
    let mut cloned = action.value;
    while let E::Block(_, None) = cloned.kind {
        cloned = direct_tail(cloned)?;
    }
    let E::MethodCall(_, guard, [], _) = cloned.kind else {
        return None;
    };
    let E::MethodCall(_, target, [], _) = guard.kind else {
        return None;
    };
    let E::Path(ref path) = target.kind else {
        return None;
    };
    let borrow = check.type_dependent_def_id(guard.hir_id)?;
    if check.qpath_res(path, target.hir_id) != Res::Local(handle)
        || tcx.trait_of_assoc(borrow).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(borrow)?)
            .skip_binder()
            .ty_adt_def()?
            != cell
        || tcx.item_name(borrow).as_str() != "borrow"
        || !tcx.is_lang_item(
            check.type_dependent_def_id(cloned.hir_id)?,
            crate::LangItem::CloneFn,
        )
        || tcx.erase_and_anonymize_regions(check.node_args(cloned.hir_id).type_at(0)) != output
        || !unchanged(tcx, check, cloned)
    {
        return None;
    }
    Some(())
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower::thread_local) fn load_owner(
        &mut self,
        key: DefId,
        callback: &Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(proof) = self.program.functions[&self.key]
            .thread_load
            .as_ref()
            .filter(|load| load.key == key && load.callback == callback.hir_id)
        else {
            return Ok(None);
        };
        let service = format!("BaThreadLoad{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local service name collision".into());
        }
        let owner = owner_type(&self.program.types, key, false);
        // A conflict traps in borrow before a guard is installed. For
        // optional slots false means a successfully borrowed empty slot.
        let result = if proof.optional { " -> bool" } else { "" };
        let decl = format!(
            "pub service {service} {{\n    fn borrow(){result};\n    fn retain() -> {owner};\n    fn release();\n}}"
        );
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(decl);
        self.effects.needs.insert(service.clone());
        let release = format!("defer {service}.release()");
        let lines = if proof.optional {
            let present = self.unique_local("baPresent".into());
            [
                format!("let {present} = {service}.borrow()"),
                release,
                format!("if {present} {{ .Some(move {service}.retain()) }} else {{ .None }}"),
            ]
        } else {
            [
                format!("{service}.borrow()"),
                release,
                format!("{service}.retain()"),
            ]
        };
        Ok(Some(block(&lines)))
    }
}
