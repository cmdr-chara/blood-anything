//! Reading the original key creates a fresh strong reference.
use super::*;
use crate::program::direct_tail;

#[derive(PartialEq)]
enum Access {
    Direct,
    Shared,
    Optional,
    Insert(Initializer),
}

#[derive(PartialEq)]
enum Initializer {
    Default,
    Constructor { method: DefId, cell: bool },
}

pub(crate) struct ThreadLoad {
    key: DefId,
    access: Access,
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
            let access = prove_clone(types, check, args.type_at(0), callback, output)?;
            return Some(Self {
                key,
                access,
                callback: callback.hir_id,
                callee,
            });
        }
        None
    }

    pub(crate) fn output(&self, types: &Types<'_>) -> String {
        owner_type(types, self.key, self.access == Access::Optional)
    }

    pub(crate) fn forwards(&self, next: &Self, id: DefId) -> bool {
        self.callee == Some(id) && self.key == next.key && self.access == next.access
    }
}

// The selected Clone must be the standard operation on the Rc or Option
// itself. Cloning a Ref, a custom wrapper or a projected payload may have
// other observable behavior.
fn prove_clone<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    cell_ty: Ty<'tcx>,
    callback: &Expr<'tcx>,
    output: Ty<'tcx>,
) -> Option<Access> {
    let tcx = types.tcx;
    let direct =
        tcx.erase_and_anonymize_regions(cell_ty) == output && types.rc_target(output).is_some();
    if direct && clone_item(tcx, check, callback, output) {
        return Some(Access::Direct);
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
    if !unchanged(tcx, check, cloned) {
        return None;
    }
    let source = match cloned.kind {
        E::Call(item, [arg]) if direct && clone_item(tcx, check, item, output) => arg,
        E::MethodCall(_, receiver, [], _)
            if tcx.is_lang_item(
                check.type_dependent_def_id(cloned.hir_id)?,
                crate::LangItem::CloneFn,
            ) && tcx.erase_and_anonymize_regions(check.node_args(cloned.hir_id).type_at(0))
                == output =>
        {
            receiver
        }
        _ => return None,
    };
    if direct {
        if check.expr_adjustments(source).iter().any(|adj| {
            !matches!(
                adj.kind,
                Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            )
        }) {
            return None;
        }
        return matches!(source.kind, E::Path(ref path)
            if check.qpath_res(path, source.hir_id) == Res::Local(handle))
        .then_some(Access::Direct);
    }
    let ty::Adt(cell, args) = *cell_ty.kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::RefCell, cell.did()) {
        return None;
    }
    let stored = tcx.erase_and_anonymize_regions(args.type_at(0));
    let (guard, access, method) = if stored == output {
        let access = if types.option_payload(output).is_some() {
            Access::Optional
        } else {
            Access::Shared
        };
        (source, access, "borrow")
    } else if types.option_payload(stored) == Some(output) {
        let (guard, init) = lazy_slot(types, check, source, output)?;
        (guard, Access::Insert(init), "borrow_mut")
    } else {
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
        || tcx.item_name(borrow).as_str() != method
    {
        return None;
    }
    Some(access)
}

fn clone_item<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    callback: &Expr<'tcx>,
    output: Ty<'tcx>,
) -> bool {
    let E::Path(ref path) = callback.kind else {
        return false;
    };
    let ty::FnDef(id, args) = *check.expr_ty(callback).kind() else {
        return false;
    };
    check.qpath_res(path, callback.hir_id) == Res::Def(DefKind::AssocFn, id)
        && tcx.is_lang_item(id, crate::LangItem::CloneFn)
        && tcx.erase_and_anonymize_regions(args.skip_binder().type_at(0)) == output
        && check.expr_adjustments(callback).is_empty()
}

// Evaluation of the initializer argument itself must be inert, including
// on a hit. On a miss the provider must run the selected construction
// under the same RefMut and leave the slot empty on unwind.
fn lazy_slot<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    source: &'tcx Expr<'tcx>,
    output: Ty<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Initializer)> {
    let tcx = types.tcx;
    let E::MethodCall(_, slot, args, _) = source.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(source.hir_id)?;
    if !types.is_option_method(method) {
        return None;
    }
    match (tcx.item_name(method).as_str(), args) {
        ("get_or_insert_default", []) => Some((slot, Initializer::Default)),
        ("get_or_insert_with", [init]) if matches!(init.kind, E::Path(_)) => {
            let ty::FnDef(id, args) = *check.expr_ty(init).kind() else {
                return None;
            };
            (tcx.is_diagnostic_item(sym::default_fn, id)
                && tcx.erase_and_anonymize_regions(args.skip_binder().type_at(0)) == output
                && check.expr_adjustments(init).is_empty())
            .then_some((slot, Initializer::Default))
        }
        ("get_or_insert_with", [init]) if let E::Closure(closure) = init.kind => {
            let body = tcx.hir_body(closure.body);
            if !body.params.is_empty() || !check.expr_adjustments(init).is_empty() {
                return None;
            }
            let mut value = body.value;
            while let E::Block(_, None) = value.kind {
                value = direct_tail(value)?;
            }
            let inner = unwrap_new(tcx, check, value, sym::Rc)?;
            let payload = types.rc_target(output)?;
            let cell = payload
                .ty_adt_def()
                .is_some_and(|def| tcx.is_diagnostic_item(sym::RefCell, def.did()));
            let contents = if cell {
                unwrap_new(tcx, check, inner, sym::RefCell)?
            } else {
                inner
            };
            let E::Call(factory, []) = contents.kind else {
                return None;
            };
            let E::Path(ref path) = factory.kind else {
                return None;
            };
            let Res::Def(DefKind::AssocFn, method) = check.qpath_res(path, factory.hir_id) else {
                return None;
            };
            let result = check.expr_ty(contents);
            if !check.expr_adjustments(contents).is_empty() || track_caller(tcx, method) {
                return None;
            }
            // A concrete inherent fn returning Self is determined by the
            // key's payload type and the method. Exclude generic arguments
            // that could select a different implementation for the same key.
            if !tcx.is_diagnostic_item(sym::default_fn, method)
                && (tcx.trait_of_assoc(method).is_some()
                    || tcx.generics_of(method).count() != 0
                    || tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder() != result)
            {
                return None;
            }
            Some((slot, Initializer::Constructor { method, cell }))
        }
        _ => None,
    }
}

fn unwrap_new<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
    item: rustc_span::Symbol,
) -> Option<&'tcx Expr<'tcx>> {
    let E::Call(ctor, [value]) = expr.kind else {
        return None;
    };
    let E::Path(ref path) = ctor.kind else {
        return None;
    };
    let Res::Def(DefKind::AssocFn, id) = check.qpath_res(path, ctor.hir_id) else {
        return None;
    };
    let owner = tcx
        .type_of(tcx.impl_of_assoc(id)?)
        .skip_binder()
        .ty_adt_def()?;
    (tcx.is_diagnostic_item(item, owner.did())
        && tcx.trait_of_assoc(id).is_none()
        && tcx.item_name(id).as_str() == "new"
        && check.expr_adjustments(expr).is_empty())
    .then_some(value)
}

impl<'tcx> Lower<'_, 'tcx> {
    // The temporary Rc lives to the end of the full expression. Only
    // inert scalar operations may intervene between copying the field
    // and dropping first the Ref, then the strong owner.
    pub(in crate::lower) fn thread_owner_field(
        &mut self,
        field: &'tcx Expr<'tcx>,
        guard: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, handle, [], _) = guard.kind else {
            return Ok(None);
        };
        let E::Call(callee, []) = handle.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = callee.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, callee.hir_id) else {
            return Ok(None);
        };
        let key = Key::original(id);
        let Some(function) = self.program.functions.get(&key) else {
            return Ok(None);
        };
        let Some(load) = &function.thread_load else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let types = &self.program.types;
        let value = self.check.expr_ty(field);
        let body = tcx.hir_body_owned_by(self.id.expect_local());
        let read = direct_tail(body.value)
            .and_then(|e| crate::types::views::snapshot_field(tcx, self.check.hir(), e));
        let payload =
            types.rc_guard_payload(self.check.hir(), guard, self.check.expr_ty(handle), "borrow");
        if read.is_none_or(|e| e.hir_id != field.hir_id)
            || payload != Some(self.check.expr_ty_adjusted(guard))
            || !payload
                .and_then(|ty| ty.ty_adt_def())
                .is_some_and(|def| def.is_struct())
            || !(scalar(value) || value.is_floating_point())
            || !self.check.expr_adjustments(field).is_empty()
            || !function.params.is_empty()
            || tcx.generics_of(id).count() != 0
            || track_caller(tcx, id)
            || load.access == Access::Optional
        {
            return Err("unproved temporary thread-local owner projection".into());
        }
        let index = self.check.field_index(field.hir_id);
        let service = format!(
            "BaThreadField{}Key{}",
            index.as_usize(),
            load.key.index.as_u32()
        );
        if self.unique_local(service.clone()) != service {
            return Err("thread-local projection service name collision".into());
        }
        let E::Field(_, name) = field.kind else {
            unreachable!()
        };
        let method = format!("read_{}", name.name);
        let owner = load.output(types);
        let result = self.ty(value)?;
        // The provider takes ownership even on conflict. It borrows the
        // pointee of this ticket, never consulting the key a second time.
        let decl = format!(
            "pub service {service} {{\n    fn {method}(move owner: {owner}) -> Option<{result}>;\n}}"
        );
        types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(decl);
        self.effects.needs.insert(service.clone());
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![],
        });
        let projected = self.unique_local("baProjected".into());
        Ok(Some(format!(
            "match {service}.{method}(move {}()) {{ .Some({projected}) => {projected}, .None => {{ assert false }} }}",
            function.name
        )))
    }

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
        let (prefix, insert) = match proof.access {
            Access::Direct => ("BaThreadRetain".into(), None),
            Access::Insert(Initializer::Default) => {
                ("BaThreadDefault".into(), Some("insert_default".into()))
            }
            Access::Insert(Initializer::Constructor { method, cell }) => {
                let factory = self.tcx.item_name(method);
                let wrapper = if cell { "rc_cell" } else { "rc" };
                let prefix = format!(
                    "BaThreadInit{}_{}_Key",
                    method.krate.as_u32(),
                    method.index.as_u32()
                );
                (prefix, Some(format!("insert_{wrapper}_{factory}")))
            }
            _ => ("BaThreadLoad".into(), None),
        };
        let service = format!("{prefix}{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local service name collision".into());
        }
        let owner = owner_type(&self.program.types, key, false);
        // A conflict traps in borrow before a guard is installed. For
        // optional slots false means a successfully borrowed empty slot.
        let acquire = match &insert {
            Some(method) => Some(format!(
                "fn borrow_mut() -> bool;\n    fn {method}() -> bool;"
            )),
            None if proof.access == Access::Direct => None,
            None if proof.access == Access::Optional => Some("fn borrow() -> bool;".to_owned()),
            None => Some("fn borrow();".to_owned()),
        };
        let retain = format!("fn retain() -> {owner};");
        let methods = match acquire {
            None => retain,
            Some(borrow) => format!("{borrow}\n    {retain}\n    fn release();"),
        };
        let decl = format!("pub service {service} {{\n    {methods}\n}}");
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(decl);
        self.effects.needs.insert(service.clone());
        // A LocalKey<Rc<_>> needs no RefCell access. The provider enters
        // the actual key, including lazy initialization or TLS teardown,
        // and increments its strong count without borrowing the pointee.
        if proof.access == Access::Direct {
            return Ok(Some(format!("{service}.retain()")));
        }
        let release = format!("defer {service}.release()");
        let lines = if proof.access == Access::Optional {
            let present = self.unique_local("baPresent".into());
            [
                format!("let {present} = {service}.borrow()"),
                release,
                format!("if {present} {{ .Some(move {service}.retain()) }} else {{ .None }}"),
            ]
        } else if let Some(method) = insert {
            // Report an initializer panic after releasing the guard. Blood
            // traps do not guarantee execution of deferred statements.
            let ready = self.unique_local("baReady".into());
            return Ok(Some(block(&[
                format!("let {ready} = {service}.borrow_mut() || {service}.{method}()"),
                format!("if !{ready} {{ {service}.release() }}"),
                format!("assert {ready}"),
                release,
                format!("{service}.retain()"),
            ])));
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
