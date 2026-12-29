//! A shared getter creates an owned temporary. A fallible function borrows
//! it to decode a Copy enum. Keep the temporary alive across the match,
//! including construction of an error in a mismatched arm.
use super::*;

pub(super) struct Decoded<'tcx> {
    pub(super) subject: &'tcx Expr<'tcx>,
    pub(super) error: DefId,
    getter: DefId,
    index: &'tcx Expr<'tcx>,
    decode: DefId,
    failure: DefId,
    arms: Vec<Branch<'tcx>>,
}

struct Branch<'tcx> {
    pattern: &'tcx Pat<'tcx>,
    value: &'tcx Expr<'tcx>,
    label: Option<&'tcx Expr<'tcx>>,
}

impl<'tcx> Proof<'_, 'tcx> {
    fn operation(&self, fun: &'tcx Expr<'tcx>) -> Option<DefId> {
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        let tcx = self.types.tcx;
        if !tcx.generics_of(id).own_params.is_empty() || track_caller(tcx, id) {
            return None;
        }
        let sig = normalized_signature(tcx, Key::original(id)).ok()?;
        (!sig.safety().is_unsafe() && !sig.c_variadic()).then_some(id)
    }

    fn copied(&self, value: &'tcx Expr<'tcx>) -> bool {
        let check = self.check;
        if !check.expr_adjustments(value).is_empty() {
            return false;
        }
        match value.kind {
            E::Path(ref path) => matches!(check.qpath_res(path, value.hir_id), Res::Local(_)),
            E::Tup(values) => values.iter().all(|x| self.copied(x)),
            E::Cast(inner, _) => {
                scalar(check.expr_ty(inner)) && scalar(check.expr_ty(value)) && self.copied(inner)
            }
            E::Lit(_) => scalar(check.expr_ty(value)),
            E::Call(fun, args) if let E::Path(ref path) = fun.kind => {
                matches!(
                    check.qpath_res(path, fun.hir_id),
                    Res::Def(DefKind::Ctor(..), _)
                ) && args.iter().all(|arg| self.copied(arg))
            }
            _ => false,
        }
    }

    fn branch(
        &self,
        arm: &'tcx hir::Arm<'tcx>,
        failure: &mut Option<DefId>,
    ) -> Option<Branch<'tcx>> {
        let pattern = arm.pat;
        let check = self.check;
        let tcx = self.types.tcx;
        if arm.guard.is_some() || !check.expr_adjustments(arm.body).is_empty() {
            return None;
        }
        match pattern.kind {
            PatKind::Wild => (),
            PatKind::Expr(p)
                if let PatExprKind::Path(ref path) = p.kind
                    && matches!(
                        check.qpath_res(path, p.hir_id),
                        Res::Def(DefKind::Ctor(..), _)
                    ) =>
            {
                ()
            }
            PatKind::TupleStruct(_, items, dots)
                if dots.as_opt_usize().is_none()
                    && items.iter().all(|item| {
                        matches!(
                            item.kind,
                            PatKind::Wild | PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                        )
                    }) =>
            {
                ()
            }
            _ => return None,
        }
        let E::Call(fun, [value]) = arm.body.kind else {
            return None;
        };
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        let variant = tcx.parent(ctor);
        if tcx.is_lang_item(variant, crate::LangItem::ResultOk) && self.copied(value) {
            return Some(Branch {
                pattern,
                value,
                label: None,
            });
        }
        let E::Call(function, [base, index, label]) = value.kind else {
            return None;
        };
        let id = self.operation(function)?;
        if !tcx.is_lang_item(variant, crate::LangItem::ResultErr)
            || !check.expr_adjustments(value).is_empty()
            || parameter(self.body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty_adjusted(base) != check.expr_ty(base)
            || check.expr_ty(index) != tcx.types.usize
            || !check.expr_adjustments(index).is_empty()
            || !(parameter(self.body, index).is_some() || matches!(index.kind, E::Lit(_)))
            || !matches!(label.kind,E::Lit(l) if matches!(l.node,LitKind::Str(..)))
            || !builtin_reborrow(check.expr_adjustments(label))
            || check.expr_ty_adjusted(label) != check.expr_ty(label)
            || *failure.get_or_insert(id) != id
        {
            return None;
        }
        Some(Branch {
            pattern,
            value: index,
            label: Some(label),
        })
    }

    pub(super) fn decode(
        &self,
        owner: Ty<'tcx>,
        payload: Ty<'tcx>,
        error: Ty<'tcx>,
        forward: Option<(DefId, HirId)>,
    ) -> Option<DynamicField<'tcx>> {
        let check = self.check;
        let tcx = self.types.tcx;
        let tail = direct_tail(self.body.value)?;
        let E::Match(subject, arms, MatchSource::Normal) = tail.kind else {
            return None;
        };
        let E::Match(head, _, MatchSource::TryDesugar(_)) = subject.kind else {
            return None;
        };
        let E::Call(_, [operation]) = head.kind else {
            return None;
        };
        let E::Call(fun, [arg]) = operation.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, source) = arg.kind else {
            return None;
        };
        let (getter, index) = self.getter(source, owner)?;
        let decode = self.operation(fun)?;
        let (key, err) = result_parts(tcx, check.expr_ty(operation))?;
        let ty::Adt(def, args) = *error.kind() else {
            return None;
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.body.id().hir_id.owner.def_id);
        if !args.is_empty()
            || !tcx.visibility(def.did()).is_public()
            || self.types.blood(error).is_ok()
            || err != error
            || !key.ty_adt_def()?.is_enum()
            || !tcx.type_is_copy_modulo_regions(env, key)
            || !tcx.type_is_copy_modulo_regions(env, payload)
            || self.types.borrowed(key)
            || self.types.borrowed(payload)
            || self.types.contains_static_text(key)
            || self.types.contains_static_text(payload)
            || self.types.borrowed(check.expr_ty(source))
            || self.types.blood(key).is_err()
            || self.types.blood(payload).is_err()
            || !builtin_reborrow(check.expr_adjustments(arg))
            || check.expr_ty_adjusted(arg) != check.expr_ty(arg)
            || [tail, subject, operation, source]
                .iter()
                .any(|e| !check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        let mut failure = None;
        let arms = arms
            .iter()
            .map(|arm| self.branch(arm, &mut failure))
            .collect::<Option<Vec<_>>>()?;
        Some(DynamicField {
            input: owner.ty_adt_def()?.did(),
            source: Source::Decode(Box::new(Decoded {
                subject,
                error: def.did(),
                getter,
                index,
                decode,
                failure: failure?,
                arms,
            })),
            payload,
            forward,
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn decode_body(&mut self, proof: &Decoded<'tcx>) -> Code {
        let name = format!(
            "BaDecode{}Via{}Error{}",
            identity(proof.getter),
            identity(proof.decode),
            identity(proof.failure)
        );
        if self.unique_local(name.clone()) != name {
            return Err("shadowed decode provider".into());
        }
        let lease = format!("{name}Lease");
        let error = format!("BaDynamicError{}", identity(proof.error));
        let key = self.ty(self.check.expr_ty(proof.subject))?;
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\n\npub service {name} {{
    // {}. Keep the owned temporary until release or host unwind.
    fn get(token: u64, index: u64) -> {lease};
    // {} borrows the temporary.
    fn decode(ticket: u64) -> std.Result<{key}, {error}>;
    // {} on the original input, with the temporary still alive.
    fn failure(token: u64, index: u64, label: str) -> {error};
    // Drop after moving the result into its return place.
    fn release(move value: {lease});
}}",
            self.tcx.def_path_str(proof.getter),
            self.tcx.def_path_str(proof.decode),
            self.tcx.def_path_str(proof.failure)
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting decode service".into());
        }
        self.effects.needs.insert(name.clone());
        let input = &self.program.functions[&self.key].params[0].0;
        let lease_var = self.unique_local("baTemp".into());
        let key_var = self.unique_local("baKey".into());
        let err_var = self.unique_local("baErr".into());
        let index = self.expr(proof.index)?;
        let mut arms = Vec::new();
        for arm in &proof.arms {
            let pattern = self.arm_pattern(arm.pattern)?;
            let value = self.expr(arm.value)?;
            let out = if let Some(label) = arm.label {
                format!(
                    ".Err(move {name}.failure({input}.token, {value}, {}))",
                    self.expr(label)?
                )
            } else {
                format!(".Ok({value})")
            };
            arms.push(format!("{pattern} => {out}"));
        }
        let arms = arms.join(",\n            ");
        Ok(format!(
            "{{
    let {lease_var}: {lease} = move {name}.get({input}.token, {index})
    defer {{ {name}.release(move {lease_var}) }}
    match move {name}.decode({lease_var}.ticket) {{
        .Err({err_var}) => .Err(move {err_var}),
        .Ok({key_var}) => match {key_var} {{
            {arms}
        }}
    }}
}}"
        ))
    }
}
