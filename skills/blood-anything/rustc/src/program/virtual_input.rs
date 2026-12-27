//! A borrowed Rust object can stay with its owner when the only capability
//! required by the body is one bound virtual method. The adapter lends a
//! callback bound to that object's field for the duration of this call.
use super::*;
use hir::ExprKind as E;
use hir::intravisit::{self, Visitor};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};

struct Uses<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    binding: hir::HirId,
    env: ty::TypingEnv<'tcx>,
    method: Option<(Option<rustc_span::Symbol>, DefId, String)>,
    sites: Vec<hir::HirId>,
    forwarded_only: bool,
    invalid: bool,
}

impl<'tcx> Uses<'_, 'tcx> {
    fn scalar(&self, ty: Ty<'tcx>) -> Option<String> {
        if ty.is_bool() || ty.is_char() || (ty.is_numeric() && !wide_int(ty)) {
            self.types.blood(ty).ok()
        } else {
            None
        }
    }

    fn virtual_call(&mut self, base: &'tcx hir::Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let hir::Node::Expr(parent) = tcx.parent_hir_node(base.hir_id) else {
            return None;
        };
        if let E::Call(fun, args) = parent.kind {
            if self.forwarded_only || fun.hir_id != base.hir_id {
                return None;
            }
            return self.callable_object(fun, parent, args);
        }
        let (field, name, call) = if let E::Field(_, name) = parent.kind {
            let hir::Node::Expr(call) = tcx.parent_hir_node(parent.hir_id) else {
                return None;
            };
            if !self
                .check
                .expr_adjustments(base)
                .iter()
                .all(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
            {
                return None;
            }
            (parent, Some(name.name), call)
        } else {
            (base, None, parent)
        };
        let E::MethodCall(_, receiver, args, _) = call.kind else {
            return None;
        };
        if receiver.hir_id != field.hir_id {
            return None;
        }
        // Do not replace user-defined Deref, field extraction or an inherent
        // method on the handle with a call through the object's vtable.
        let stored = self.check.expr_ty(field);
        if self.types.is_partial_view(stored) && args.is_empty() {
            let method = self.check.type_dependent_def_id(call.hir_id)?;
            let output = self.check.expr_ty(call);
            let ty::Ref(_, record, hir::Mutability::Not) = *output.kind() else {
                return None;
            };
            if name.is_none()
                || record.ty_adt_def().is_none()
                || !matches!(
                    self.check.expr_ty(base).kind(),
                    ty::Ref(_, _, hir::Mutability::Not)
                )
                || !matches!(*self.check.expr_ty_adjusted(receiver).kind(),
                    ty::Ref(_, owner, hir::Mutability::Not) if owner == stored)
                || !self
                    .check
                    .expr_adjustments(receiver)
                    .iter()
                    .all(|a| matches!(a.kind, Adjust::Borrow(_)))
                || !self.types.snapshot_cloneable_data(record)
                || !record.is_freeze(tcx, self.env)
            {
                return None;
            }
            forwarded_virtual_getter(self.types, method)?;
            let signature = format!("() -> {}", self.types.blood(record).ok()?);
            return self.record(call, name, method, signature);
        }
        if self.forwarded_only {
            return None;
        }
        let object = match *stored.kind() {
            ty::Ref(_, inner, _) => inner,
            _ => self.types.shared_handle_target(stored)?,
        };
        let principal = crate::types::dynamic(object)?;
        let ty::Ref(_, target, access) = *self.check.expr_ty_adjusted(receiver).kind() else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        if target != object || tcx.trait_of_assoc(method) != Some(principal) {
            return None;
        }
        // An exclusive receiver is usable only through a real mutable loan.
        // The callback closes over this loan for the entire invocation.
        if access == hir::Mutability::Mut
            && !matches!(stored.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        {
            return None;
        }
        let substitutions = self.check.node_args(call.hir_id);
        let instance = ty::Instance::try_resolve(tcx, self.env, method, substitutions).ok()??;
        if !matches!(instance.def, ty::InstanceKind::Virtual(..)) {
            return None;
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate(tcx, substitutions)
            .skip_binder();
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || args.len() + 1 != sig.inputs().len()
            || !matches!(*sig.inputs()[0].kind(), ty::Ref(_, _, m) if m == access)
        {
            return None;
        }
        let inputs = sig.inputs()[1..]
            .iter()
            .zip(args)
            .map(|(&ty, arg)| self.argument(arg, ty))
            .collect::<Option<Vec<_>>>()?;
        let output = self.check.expr_ty(call);
        if !self.callback_result(output) {
            return None;
        }
        let output = self.types.blood(output).ok()?;
        let signature = format!("({}) -> {output}", inputs.join(", "));
        self.record(call, name, method, signature)
    }

    // Only call syntax on an actual Fn/FnMut object. A single Blood
    // callback keeps the same captured state across all invocations.
    fn callable_object(
        &mut self,
        fun: &'tcx hir::Expr<'tcx>,
        call: &'tcx hir::Expr<'tcx>,
        args: &'tcx [hir::Expr<'tcx>],
    ) -> Option<()> {
        let tcx = self.types.tcx;
        let ty::Ref(_, object, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let ty::Dynamic(predicates, _) = *object.kind() else {
            return None;
        };
        let principal = predicates.principal()?;
        let kind = tcx.fn_trait_kind_from_def_id(principal.def_id())?;
        if !matches!(kind, ty::ClosureKind::Fn | ty::ClosureKind::FnMut) {
            return None;
        }
        let tuple = principal.skip_binder().args.type_at(0);
        let ty::Tuple(params) = tuple.kind() else {
            return None;
        };
        if params.len() != args.len() {
            return None;
        }
        let inputs = args
            .iter()
            .zip(params.iter())
            .map(|(arg, param)| self.argument(arg, param))
            .collect::<Option<Vec<_>>>()?;
        let output = self.check.expr_ty(call);
        if !self.callback_result(output) {
            return None;
        }
        let result = self.types.blood(output).ok()?;
        let signature = format!("({}) -> {result}", inputs.join(", "));
        self.record(call, None, principal.def_id(), signature)
    }

    fn argument(&self, arg: &hir::Expr<'tcx>, param: Ty<'tcx>) -> Option<String> {
        let tcx = self.types.tcx;
        let expected = crate::types::erase_bound_regions(tcx, param);
        let actual = tcx.erase_and_anonymize_regions(self.check.expr_ty_adjusted(arg));
        if expected != actual {
            return None;
        }
        let source = self.check.expr_ty(arg);
        if crate::types::shared_str(actual) {
            if !crate::types::shared_str(source)
                && !matches!(source.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if inner.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String)))
            {
                return None;
            }
        } else if !self.check.expr_adjustments(arg).is_empty()
            || !self.types.is_copy(actual)
            || !(self.types.inert_snapshot_element(actual) || self.scalar_record(actual, 0))
            || wide_int(actual)
        {
            return None;
        }
        self.types.blood(actual).ok()
    }

    // A returned record crosses the callback boundary by value. Inspect
    // the fields themselves, since a Copy struct can still contain loans.
    fn scalar_record(&self, ty: Ty<'tcx>, depth: usize) -> bool {
        let ty::Adt(def, args) = *ty.kind() else {
            return false;
        };
        let tcx = self.types.tcx;
        depth < 16
            && def.did().is_local()
            && (def.is_struct() || def.is_enum())
            && args.is_empty()
            && !def.has_dtor(tcx)
            && self.types.slice_snapshot_element(ty)
            && def.all_fields().all(|field| {
                let member = field.ty(tcx, args).skip_normalization();
                self.scalar(member).is_some() || self.scalar_record(member, depth + 1)
            })
    }

    fn callback_result(&self, output: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        match *output.kind() {
            ty::Adt(def, args) if tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.callback_result(args.type_at(0))
            }
            ty::Adt(def, _) => {
                tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || self.scalar_record(output, 0)
            }
            ty::Tuple(fields) => fields.iter().all(|field| self.callback_result(field)),
            _ => self.scalar(output).is_some(),
        }
    }

    fn record(
        &mut self,
        call: &hir::Expr<'_>,
        name: Option<rustc_span::Symbol>,
        method: DefId,
        signature: String,
    ) -> Option<()> {
        let identity = (name, method, signature);
        if self
            .method
            .as_ref()
            .is_some_and(|previous| *previous != identity)
        {
            return None;
        }
        self.method = Some(identity);
        self.sites.push(call.hir_id);
        Some(())
    }
}

impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if self.invalid {
            return;
        }
        match expr.kind {
            E::Closure(closure) => {
                self.invalid = self
                    .types
                    .tcx
                    .closure_captures(closure.def_id)
                    .iter()
                    .any(|capture| capture.get_root_variable() == self.binding);
            }
            E::Path(ref path)
                if self.check.qpath_res(path, expr.hir_id) == Res::Local(self.binding) =>
            {
                self.invalid = self.virtual_call(expr).is_none();
            }
            _ => intravisit::walk_expr(self, expr),
        }
    }
}

pub(super) fn callback<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    index: usize,
    input: Ty<'tcx>,
    forwarded_only: bool,
) -> Option<(String, Vec<hir::HirId>)> {
    // The adapter keeps the original shared or exclusive borrow alive.
    let ty::Ref(_, owner, _) = *input.kind() else {
        return None;
    };
    if crate::types::dynamic(owner).is_none() && !owner.ty_adt_def()?.is_struct() {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = body.params[index].pat.kind
    else {
        return None;
    };
    let mut uses = Uses {
        types,
        check: types.tcx.typeck_body(body.id()),
        binding,
        env: ty::TypingEnv::post_analysis(types.tcx, body.value.hir_id.owner.def_id),
        method: None,
        sites: Vec::new(),
        forwarded_only,
        invalid: false,
    };
    uses.visit_expr(body.value);
    if uses.invalid {
        return None;
    }
    Some((uses.method?.2, uses.sites))
}

// A dependency can hide its trait object behind shared handles. Bind only
// the virtual method, and only if the entire forwarding path consists of
// shared field projections, standard handle derefs and an unchanged return.
fn forwarded_virtual_getter<'tcx>(types: &Types<'tcx>, method: DefId) -> Option<()> {
    use rustc_middle::mir::{self, Operand, Rvalue, StatementKind, TerminatorKind};
    let tcx = types.tcx;
    if method.is_local()
        || tcx.generics_of(method).count() != 0
        || !tcx.is_mir_available(method)
        || tcx.fn_sig(method).skip_binder().safety().is_unsafe()
    {
        return None;
    }
    let body = tcx.optimized_mir(method);
    if body.arg_count != 1 {
        return None;
    }
    let mut sources = HashSet::from([body.args_iter().next()?]);
    let mut block = mir::START_BLOCK;
    let mut seen = HashSet::new();
    let mut returned = None;
    while seen.insert(block) {
        let data = &body.basic_blocks[block];
        for statement in &data.statements {
            match &statement.kind {
                StatementKind::StorageLive(_)
                | StatementKind::StorageDead(_)
                | StatementKind::Nop => {}
                StatementKind::Assign(assign) if returned.is_none() => {
                    let (dest, Rvalue::Ref(_, mir::BorrowKind::Shared, place)) = &**assign else {
                        return None;
                    };
                    let [mir::ProjectionElem::Deref, fields @ ..] = place.projection.as_ref()
                    else {
                        return None;
                    };
                    if !sources.contains(&place.local)
                        || !fields
                            .iter()
                            .all(|p| matches!(p, mir::ProjectionElem::Field(..)))
                    {
                        return None;
                    }
                    sources.insert(dest.as_local()?);
                }
                _ => return None,
            }
        }
        match &data.terminator().kind {
            TerminatorKind::Goto { target } => block = *target,
            TerminatorKind::Call {
                func,
                args,
                destination,
                target: Some(target),
                unwind: mir::UnwindAction::Continue,
                ..
            } if returned.is_none() && args.len() == 1 => {
                let (Operand::Move(place) | Operand::Copy(place)) = &args[0].node else {
                    return None;
                };
                if !sources.contains(&place.as_local()?) {
                    return None;
                }
                let ty::FnDef(id, args) = *func.ty(&body.local_decls, tcx).kind() else {
                    return None;
                };
                let args = args.skip_binder();
                let receiver = args.types().next()?;
                if tcx.trait_of_assoc(id) == Some(tcx.lang_items().deref_trait()?)
                    && types.shared_handle_target(receiver).is_some()
                {
                    sources.insert(destination.as_local()?);
                } else {
                    let principal = crate::types::dynamic(receiver)?;
                    let env = ty::TypingEnv::fully_monomorphized();
                    let instance = ty::Instance::try_resolve(tcx, env, id, args).ok()??;
                    if tcx.trait_of_assoc(id) != Some(principal)
                        || !matches!(instance.def, ty::InstanceKind::Virtual(..))
                        || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
                    {
                        return None;
                    }
                    returned = Some(destination.as_local()?);
                }
                block = *target;
            }
            TerminatorKind::Return if returned == Some(mir::RETURN_PLACE) => return Some(()),
            _ => return None,
        }
    }
    None
}
