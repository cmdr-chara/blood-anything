//! An indexed function returns an optional Rc<str>. The provider keeps
//! the exact Rc alive until the Some branch copies the text and drops it.
use super::*;

pub(in crate::lower) struct TextRead<'tcx> {
    getter: DefId,
    index: &'tcx Expr<'tcx>,
    fallback: Option<&'tcx Expr<'tcx>>,
}

impl<'tcx> Proof<'_, 'tcx> {
    // Only the standard ToString on the closure's own Rc<str> (or a
    // literal for map_or_else) has no other observable effects here.
    fn text_conversion(&self, arg: &'tcx Expr<'tcx>, default: bool) -> Option<&'tcx Expr<'tcx>> {
        let E::Closure(closure) = arg.kind else {
            return None;
        };
        let check = self.check;
        let tcx = self.types.tcx;
        if !tcx.closure_captures(closure.def_id).is_empty()
            || !check.expr_adjustments(arg).is_empty()
        {
            return None;
        }
        let body = tcx.hir_body(closure.body);
        let value = direct_tail(body.value).unwrap_or(body.value);
        let E::MethodCall(_, text, [], _) = value.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(value.hir_id)?;
        if !tcx.is_diagnostic_item(rustc_span::Symbol::intern("to_string_method"), method)
            || !check.expr_adjustments(value).is_empty()
            || !check.expr_adjustments(body.value).is_empty()
        {
            return None;
        }
        if default {
            return (body.params.is_empty()
                && matches!(text.kind, E::Lit(l) if matches!(l.node, LitKind::Str(..))))
            .then_some(text);
        }
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
            return None;
        };
        let E::Path(ref path) = text.kind else {
            return None;
        };
        (check.qpath_res(path, text.hir_id) == Res::Local(binding)
            && self.types.rc_target(check.expr_ty(text))?.is_str())
        .then_some(text)
    }

    pub(super) fn text_read(
        &self,
        getter: DefId,
        call: &'tcx Expr<'tcx>,
    ) -> Option<(HirId, TextRead<'tcx>)> {
        let E::Call(_, [base, index]) = call.kind else {
            return None;
        };
        let check = self.check;
        let tcx = self.types.tcx;
        let item = self.types.option_payload(check.expr_ty(call))?;
        if !self.types.rc_target(item)?.is_str()
            || tcx.def_kind(getter) != DefKind::Fn
            || track_caller(tcx, getter)
            || !tcx.visibility(getter).is_public()
            || tcx
                .generics_of(getter)
                .own_params
                .iter()
                .any(|p| !matches!(p.kind, ty::GenericParamDefKind::Lifetime))
            || !check.expr_adjustments(call).is_empty()
            || check.expr_ty_adjusted(base) != check.expr_ty(base)
            || check.expr_ty(index) != tcx.types.usize
            || !self.inert(index)
        {
            return None;
        }
        let sig = normalized_signature(tcx, Key::original(getter)).ok()?;
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || sig.output() != check.expr_ty(call)
            || sig.inputs() != [check.expr_ty(base), tcx.types.usize]
        {
            return None;
        }
        let hir::Node::Expr(map) = tcx.parent_hir_node(call.hir_id) else {
            return None;
        };
        let E::MethodCall(_, receiver, args, _) = map.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(map.hir_id)?;
        if receiver.hir_id != call.hir_id
            || !self.types.is_option_method(method)
            || !check.expr_adjustments(map).is_empty()
        {
            return None;
        }
        let (conversion, fallback) = match (tcx.item_name(method).as_str(), args) {
            ("map", [convert]) => (convert, None),
            ("map_or_else", [default, convert]) => {
                (convert, Some(self.text_conversion(default, true)?))
            }
            _ => return None,
        };
        self.text_conversion(conversion, false)?;
        Some((
            map.hir_id,
            TextRead {
                getter,
                index,
                fallback,
            },
        ))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn indexed_text(&mut self, op: &TextRead<'tcx>) -> Code {
        let (receiver, _) = &self.program.functions[&self.key].params[0];
        let service = format!(
            "BaTextRead{}_{}",
            op.getter.krate.as_u32(),
            op.getter.index.as_u32()
        );
        if self.unique_local(service.clone()) != service {
            return Err("shadowed indexed text service".into());
        }
        let lease = format!("{service}Owner");
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}

pub service {service} {{
    // {}(receiver, index), retaining the original Rc<str> on Some.
    fn get(token: u64, index: u64) -> Option<{lease}>;
    // Copy the UTF-8 bytes, then drop exactly that strong reference.
    fn into_text(move owner: {lease}) -> str;
}}",
            self.tcx.def_path_str(op.getter),
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting indexed text service".into());
        }
        self.effects.needs.insert(service.clone());
        let index = self.expr(op.index)?;
        let owner = self.unique_local("baText".into());
        let copy = format!("{service}.into_text(move {owner})");
        let (none, some) = match op.fallback {
            Some(default) => (self.expr(default)?, copy),
            None => (
                "Option<str>.None".into(),
                format!("Option<str>.Some({copy})"),
            ),
        };
        Ok(format!(
            "(match move {service}.get({receiver}.token, {index}) {{ .None => {none}, .Some({owner}) => {some} }})"
        ))
    }
}
