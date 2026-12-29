//! A shared method returns an opaque enum. The provider owns the result
//! and any constructed key until the end of the Rust match, including on
//! unwind. Only infallible scalar operations can leave that scope, or a
//! standard UTF-8 copy made by the provider while it still owns the Rc.
use super::*;
use crate::types::shared_str;

pub(in crate::lower) struct KeyedRead<'tcx> {
    pub(in crate::lower) site: HirId,
    getter: DefId,
    constructor: Option<DefId>,
    key: &'tcx Expr<'tcx>,
    variant: DefId,
    payload: Ty<'tcx>,
    select: Select<'tcx>,
}

enum Select<'tcx> {
    Scalar {
        binding: HirId,
        value: &'tcx Expr<'tcx>,
        fallback: &'tcx Expr<'tcx>,
    },
    Boolean(bool),
    Text,
}

fn literal(expr: &Expr<'_>) -> bool {
    matches!(expr.kind, E::Lit(_))
        || matches!(expr.kind, E::Unary(UnOp::Neg, arg) if matches!(arg.kind, E::Lit(_)))
}

impl<'tcx> Proof<'_, 'tcx> {
    fn keyed_signature(&self, id: DefId) -> Option<ty::FnSig<'tcx>> {
        let tcx = self.types.tcx;
        if tcx.trait_of_assoc(id).is_some()
            || track_caller(tcx, id)
            || !tcx.visibility(id).is_public()
            || tcx.generics_of(id).count() != 0
        {
            return None;
        }
        let sig = normalized_signature(tcx, Key::original(id)).ok()?;
        (!sig.safety().is_unsafe() && !sig.c_variadic()).then_some(sig)
    }

    fn key_argument(&self, arg: &'tcx Expr<'tcx>) -> Option<(Option<DefId>, &'tcx Expr<'tcx>)> {
        let check = self.check;
        if !builtin_reborrow(check.expr_adjustments(arg))
            || check.expr_ty(arg) != check.expr_ty_adjusted(arg)
        {
            return None;
        }
        let (constructor, key) = match arg.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, tmp) => {
                let E::Call(fun, [key]) = tmp.kind else {
                    return None;
                };
                let id = direct_function(check, fun)?;
                let sig = self.keyed_signature(id)?;
                if !check.expr_adjustments(tmp).is_empty()
                    || !check.expr_adjustments(fun).is_empty()
                    || sig.inputs() != [check.expr_ty(key)]
                    || sig.output() != check.expr_ty(tmp)
                    || !matches!(sig.output().kind(), ty::Adt(..))
                {
                    return None;
                }
                (Some(id), key)
            }
            _ => (None, arg),
        };
        if !shared_str(check.expr_ty(key))
            || !builtin_reborrow(check.expr_adjustments(key))
            || check.expr_ty_adjusted(key) != check.expr_ty(key)
        {
            return None;
        }
        match key.kind {
            E::Path(ref path) if matches!(check.qpath_res(path, key.hir_id), Res::Local(_)) => {}
            E::Lit(l) if matches!(l.node, LitKind::Str(..)) => {}
            _ => return None,
        }
        Some((constructor, key))
    }

    fn keyed_text(&self, binding: HirId, yes: &Expr<'_>, no: &Expr<'_>) -> Option<Select<'tcx>> {
        let tcx = self.types.tcx;
        let check = self.check;
        let E::Call(some, [value]) = yes.kind else {
            return None;
        };
        let E::MethodCall(_, text, [], _) = value.kind else {
            return None;
        };
        let E::Path(ref path) = text.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(value.hir_id)?;
        for (expr, item) in [
            (some, crate::LangItem::OptionSome),
            (no, crate::LangItem::OptionNone),
        ] {
            let E::Path(ref path) = expr.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, expr.hir_id) else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(id), item) {
                return None;
            }
        }
        (tcx.is_diagnostic_item(rustc_span::Symbol::intern("to_string_method"), method)
            && check.qpath_res(path, text.hir_id) == Res::Local(binding)
            && self.types.rc_target(check.expr_ty(text))?.is_str()
            && builtin_reborrow(check.expr_adjustments(text))
            && check.expr_adjustments(value).is_empty())
        .then_some(Select::Text)
    }

    fn select_payload(
        &self,
        pat: &'tcx Pat<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: &'tcx Expr<'tcx>,
        payload: Ty<'tcx>,
    ) -> Option<Select<'tcx>> {
        let check = self.check;
        if !check.expr_adjustments(yes).is_empty() || !check.expr_adjustments(no).is_empty() {
            return None;
        }
        if let PatKind::Expr(p) = pat.kind
            && let PatExprKind::Lit {
                ref lit,
                negated: false,
            } = p.kind
            && let LitKind::Bool(test) = lit.node
            && matches!(yes.kind, E::Lit(l) if matches!(l.node, LitKind::Bool(true)))
            && matches!(no.kind, E::Lit(l) if matches!(l.node, LitKind::Bool(false)))
        {
            return payload.is_bool().then_some(Select::Boolean(test));
        }
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = pat.kind else {
            return None;
        };
        if check.pat_ty(pat) != payload {
            return None;
        }
        if !scalar(payload) {
            return self.keyed_text(binding, yes, no);
        }
        let source = match yes.kind {
            E::Cast(source, _) => source,
            _ => yes,
        };
        let E::Path(ref path) = source.kind else {
            return None;
        };
        (check.qpath_res(path, source.hir_id) == Res::Local(binding)
            && check.expr_adjustments(source).is_empty()
            && scalar(check.expr_ty(yes))
            && literal(no))
        .then_some(Select::Scalar {
            binding,
            value: yes,
            fallback: no,
        })
    }

    pub(super) fn keyed_read(
        &self,
        call: &'tcx Expr<'tcx>,
        arg: &'tcx Expr<'tcx>,
    ) -> Option<KeyedRead<'tcx>> {
        let check = self.check;
        let tcx = self.types.tcx;
        let tail = direct_tail(self.body.value)?;
        let E::Match(head, [yes, no], MatchSource::Normal) = tail.kind else {
            return None;
        };
        if head.hir_id != call.hir_id
            || yes.guard.is_some()
            || no.guard.is_some()
            || !matches!(no.pat.kind, PatKind::Wild)
            || !check.expr_adjustments(call).is_empty()
        {
            return None;
        }
        let getter = check.type_dependent_def_id(call.hir_id)?;
        let sig = self.keyed_signature(getter)?;
        let E::MethodCall(_, base, _, _) = call.kind else {
            return None;
        };
        let item = check.expr_ty(call);
        let ty::Adt(def, args) = *item.kind() else {
            return None;
        };
        if !def.is_enum()
            || !args.is_empty()
            || check.expr_ty(base).peel_refs().ty_adt_def()?.did() != self.read.owner
            || def.has_dtor(tcx)
            || self.types.blood(item).is_ok()
            || sig.inputs() != [check.expr_ty(base), check.expr_ty(arg)]
            || sig.output() != item
            || check.expr_ty_adjusted(base) != check.expr_ty(base)
        {
            return None;
        }
        let (constructor, key) = self.key_argument(arg)?;
        let PatKind::TupleStruct(ref path, [pat], _) = yes.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, yes.pat.hir_id) else {
            return None;
        };
        let variant = tcx.parent(id);
        let v = def.variants().iter().find(|v| v.def_id == variant)?;
        let [field] = v.fields.raw.as_slice() else {
            return None;
        };
        let payload = field.ty(tcx, args).skip_normalization();
        let select = self.select_payload(pat, yes.body, no.body, payload)?;
        Some(KeyedRead {
            site: tail.hir_id,
            getter,
            constructor,
            key,
            variant,
            payload,
            select,
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn keyed_read(&mut self, op: &KeyedRead<'tcx>) -> Code {
        let (receiver, input) = &self.program.functions[&self.key].params[0];
        let suffix = |id: DefId| format!("{}_{}", id.krate.as_u32(), id.index.as_u32());
        let mut service = format!("{input}Get{}", suffix(op.getter));
        let key = match op.constructor {
            Some(id) => {
                service.push_str(&format!("Via{}", suffix(id)));
                format!("&{}(key)", self.tcx.def_path_str(id))
            }
            None => "key".into(),
        };
        service.push_str(&format!("As{}", suffix(op.variant)));
        if self.unique_local(service.clone()) != service {
            return Err("shadowed keyed read service".into());
        }
        let ty = match op.select {
            Select::Text => "str".into(),
            _ => self.ty(op.payload)?,
        };
        let declaration = format!(
            "pub service {service} {{
    // {}(receiver, {key}), project {} before dropping the result and key.
    // Copy Rc<str> as UTF-8. Outer None signals unwind, inner None a different variant.
    fn read(token: u64, key: str) -> Option<Option<{ty}>>;
}}",
            self.tcx.def_path_str(op.getter),
            self.tcx.def_path_str(op.variant),
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("incompatible keyed read".into());
        }
        self.effects.needs.insert(service.clone());
        let arg = self.expr(op.key)?;
        let read = format!(
            "(match {service}.read({receiver}.token, {arg}) {{ .Some(v) => v, .None => {{ assert false }} }})"
        );
        match op.select {
            Select::Scalar {
                binding,
                value,
                fallback,
            } => {
                let local = self.local_name(binding);
                let present = self.expr(value)?;
                let absent = self.expr(fallback)?;
                Ok(format!(
                    "(match {read} {{ .Some({local}) => {present}, .None => {absent} }})"
                ))
            }
            Select::Boolean(test) => Ok(format!(
                "(match {read} {{ .Some(b) => b == {test}, .None => false }})"
            )),
            Select::Text => Ok(read),
        }
    }
}
