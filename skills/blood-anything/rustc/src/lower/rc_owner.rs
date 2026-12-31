//! Entry points that return a single-field owner of an Rc<RefCell<T>>.
//! No alias is observable before a fresh allocation escapes. The host
//! consumes the linear initializer exactly once to allocate an unborrowed
//! cell. Retaining an existing token increments its strong count without
//! accessing the payload, even when a RefMut is already live.
use super::rc_dispatch::parameter;
use super::*;
use crate::program::{Function, builtin_reborrow};
use crate::types::Types;

pub(crate) enum RcOwner<'tcx> {
    Fresh(&'tcx Expr<'tcx>),
    Retain,
}

fn tail<'tcx>(tcx: TyCtxt<'tcx>, body: &'tcx hir::Body<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let value = block.expr?;
    let check = tcx.typeck_body(body.id());
    (body.params.len() == 1
        && block.stmts.is_empty()
        && check.expr_adjustments(body.value).is_empty()
        && check.expr_adjustments(value).is_empty())
    .then_some(value)
}

fn slot<'tcx>(types: &Types<'tcx>, owner: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let tcx = types.tcx;
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx) || args.len() != 1 {
        return None;
    }
    let [field] = def.non_enum_variant().fields.raw.as_slice() else {
        return None;
    };
    let rc = field.ty(tcx, args).skip_normalization();
    let ty::Adt(cell, payload) = *types.rc_target(rc)?.kind() else {
        return None;
    };
    (tcx.is_diagnostic_item(sym::RefCell, cell.did()) && payload.type_at(0) == args[0].as_type()?)
        .then_some(rc)
}

// Prove the entire local Clone implementation, including its receiver.
// A Clone bound on the wrapper does not imply shared allocation identity.
fn clone_field<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    wrapper: DefId,
) -> Option<()> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let record = tail(tcx, body)?;
    let owner = check.expr_ty(record);
    let rc = slot(types, owner)?;
    let E::Struct(_, [field], hir::StructTailExpr::None) = record.kind else {
        return None;
    };
    let call = field.expr;
    let E::MethodCall(_, place, [], _) = call.kind else {
        return None;
    };
    let E::Field(base, _) = place.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    if owner.ty_adt_def()?.did() != wrapper
        || parameter(body, base) != Some(0)
        || !matches!(*check.expr_ty(base).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == owner)
        || check.expr_ty_adjusted(base) != owner
        || !builtin_reborrow(check.expr_adjustments(base))
        || check.expr_ty(place) != rc
        || !builtin_reborrow(check.expr_adjustments(place))
        || !check.expr_adjustments(call).is_empty()
        || !tcx.is_lang_item(method, crate::LangItem::CloneFn)
        || check.node_args(call.hir_id).type_at(0) != rc
    {
        return None;
    }
    let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
    let implementation =
        ty::Instance::try_resolve(tcx, env, method, check.node_args(call.hir_id)).ok()??;
    (implementation.def_id().krate == rc.ty_adt_def()?.did().krate).then_some(())
}

impl<'tcx> RcOwner<'tcx> {
    fn prove(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let [input] = sig.inputs() else { return None };
        let rc = slot(types, sig.output())?;
        let check = tcx.typeck_body(body.id());
        let value = tail(tcx, body)?;
        if check.expr_ty(value) != sig.output() {
            return None;
        }
        if let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() {
            if owner != sig.output() {
                return None;
            }
            let target = match value.kind {
                E::Struct(..) => body,
                E::MethodCall(_, base, [], _) => {
                    let method = check.type_dependent_def_id(value.hir_id)?;
                    let args = check.node_args(value.hir_id);
                    if !tcx.is_lang_item(method, crate::LangItem::CloneFn)
                        || args.type_at(0) != owner
                        || parameter(body, base) != Some(0)
                        || !builtin_reborrow(check.expr_adjustments(base))
                    {
                        return None;
                    }
                    let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
                    let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
                    tcx.hir_maybe_body_owned_by(instance.def_id().as_local()?)?
                }
                _ => return None,
            };
            clone_field(types, target, owner.ty_adt_def()?.did())?;
            return Some(Self::Retain);
        }
        let E::Struct(_, [field], hir::StructTailExpr::None) = value.kind else {
            return None;
        };
        let cell = new_argument(tcx, check, field.expr, sym::Rc)?;
        let cursor = new_argument(tcx, check, cell, sym::RefCell)?;
        let E::MethodCall(_, source, [], _) = cursor.kind else {
            return None;
        };
        let into_iter = check.type_dependent_def_id(cursor.hir_id)?;
        // An explicitly equated projection can be a borrowed iterator
        // requiring a different return ABI. Use the open witness only.
        let ty::Alias(_, term) = check.expr_ty(cursor).kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = term.kind else {
            return None;
        };
        if !matches!(input.kind(), ty::Param(_))
            || !tcx.is_diagnostic_item(sym::IntoIterator, tcx.parent(def_id))
            || term.args.type_at(0) != *input
            || check.expr_ty(field.expr) != rc
            || check.expr_ty(cell) != types.rc_target(rc)?
            || !tcx.is_lang_item(into_iter, crate::LangItem::IntoIterIntoIter)
            || check.node_args(cursor.hir_id).type_at(0) != *input
            || parameter(body, source) != Some(0)
            || [field.expr, cell, cursor, source]
                .iter()
                .any(|e| !check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        Some(Self::Fresh(cursor))
    }

    pub(crate) fn signature(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
        function: &mut Function<'tcx>,
    ) -> Result<bool, String> {
        let Some(plan) = Self::prove(types, body, sig) else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = body.params[0].pat.kind
        else {
            return Ok(false);
        };
        let (input, output, witness, decl) = match plan {
            Self::Fresh(cursor) => {
                let state =
                    types.signature_type(types.tcx.typeck_body(body.id()).expr_ty(cursor))?;
                function.owned.insert(0);
                (
                    types.signature_type(sig.inputs()[0])?,
                    format!("BaFreshRcCell<{state}>"),
                    "BaFreshRcCell",
                    "pub linear struct BaFreshRcCell<T> { value: T }",
                )
            }
            Self::Retain => (
                "BaOwnedRcCell".into(),
                "BaOwnedRcCell".into(),
                "BaOwnedRcCell",
                "pub linear struct BaOwnedRcCell { token: u64 }\npub service BaRcOwners {\n    fn retain(token: u64);\n}",
            ),
        };
        for symbol in [witness, "BaRcOwners"] {
            if types.names.values().any(|n| n == symbol)
                || function
                    .generics
                    .iter()
                    .any(|p| p.split(':').next() == Some(symbol))
                || ident(name) == symbol
            {
                return Err("shadowed Rc owner witness".into());
            }
        }
        let mut declarations = types.witness_declarations.borrow_mut();
        if declarations
            .entry(witness.into())
            .or_insert_with(|| decl.into())
            != decl
        {
            return Err("conflicting Rc owner witness".into());
        }
        function.params.push((ident(name), input));
        function.output = output;
        function.erased_borrows = true;
        function.rc_owner = Some(plan);
        Ok(true)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn rc_owner_body(&mut self, plan: &RcOwner<'tcx>) -> Code {
        let f = &self.program.functions[&self.key];
        match plan {
            RcOwner::Fresh(cursor) => {
                let value = self.expr(cursor)?;
                Ok(block(&[format!("{} {{ value: move {value} }}", f.output)]))
            }
            RcOwner::Retain => {
                let name = &f.params[0].0;
                self.effects.needs.insert("BaRcOwners".into());
                Ok(block(&[
                    format!("BaRcOwners.retain({name}.token)"),
                    format!("BaOwnedRcCell {{ token: {name}.token }}"),
                ]))
            }
        }
    }
}

// The built-in derive visits exactly one field. The host holds try_borrow()
// for the whole call; None denotes a conflicting writer or saturated readers.
impl<'tcx> RcOwner<'tcx> {
    pub(crate) fn debug_payload(
        types: &Types<'tcx>,
        id: DefId,
        input: Ty<'tcx>,
    ) -> Option<Ty<'tcx>> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        let rc = slot(types, owner)?;
        let ty::Adt(_, args) = *owner.kind() else {
            return None;
        };
        let payload = args.type_at(0);
        let debug = tcx.get_diagnostic_item(sym::Debug)?;
        let imp = tcx.impl_of_assoc(id)?;
        if !matches!(payload.kind(), ty::Param(_))
            || !matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true })
            || !builtin_derived_impl(tcx, imp, debug, sym::Debug)
        {
            return None;
        }
        let implementation = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        if implementation.def_id != debug || implementation.self_ty() != owner {
            return None;
        }
        let fmt = tcx
            .associated_items(debug)
            .in_definition_order()
            .find(|f| f.name().as_str() == "fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, id);
        for ty in [rc, types.rc_target(rc)?] {
            let item = ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()]))
                .ok()??;
            if item.def_id().krate != ty.ty_adt_def()?.did().krate {
                return None;
            }
        }
        Some(payload)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn rc_debug_field(
        &mut self,
        buf: &str,
        inner: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let input = &self.program.functions[&self.key].params[0].0;
        let payload = self.unique_local("baPayload".into());
        lines.push(format!("{buf}.push(\"RefCell {{ value: \")"));
        lines.push(format!("match {input} {{ .Some({payload}) => {{"));
        self.fmt_debug_push_typed(buf, inner, payload, lines)?;
        lines.push(format!("}}, .None => {buf}.push(\"<borrowed>\"), }}"));
        lines.push(format!("{buf}.push(\" }}\")"));
        Ok(())
    }
}
