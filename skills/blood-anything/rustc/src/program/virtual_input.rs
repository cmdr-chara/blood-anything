//! A borrowed Rust object can stay with its owner when the only capability
//! required by the body is one bound virtual method. The adapter lends a
//! callback bound to that object's field for the duration of this call.
use super::*;
use hir::ExprKind as E;
use hir::intravisit::{self, Visitor};
use rustc_middle::ty::adjustment::{Adjust, Adjustment, DerefAdjustKind, PointerCoercion};

// A borrowed Box can lend its payload directly to one trait method. The
// owner stays with the caller. No other use may observe or replace the box.
pub(super) fn boxed_receiver<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<(String, hir::HirId)> {
    let ty::Ref(_, owner, _) = *sig.inputs().first()?.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    if !def.is_box() || !types.global_allocator(args) {
        return None;
    }
    let inner = args.type_at(0);
    if !matches!(inner.kind(), ty::Param(_))
        || sig.inputs()[1..].iter().any(|ty| ty.has_non_region_param())
        || sig.output().has_non_region_param()
        || sig.output().walk().any(|arg| arg.as_region().is_some()
            || arg.as_type().is_some_and(|ty| ty.is_ref() || ty.is_raw_ptr()))
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let call = direct_tail(body.value)?;
    let E::MethodCall(_, receiver, arguments, _) = call.kind else {
        return None;
    };
    let E::Unary(hir::UnOp::Deref, boxed) = receiver.kind else {
        return None;
    };
    let E::Unary(hir::UnOp::Deref, base) = boxed.kind else {
        return None;
    };
    let check = types.tcx.typeck_body(body.id());
    let method = check.type_dependent_def_id(call.hir_id)?;
    types.tcx.trait_of_assoc(method)?;
    if arguments.len() != body.params.len() - 1
        || !arguments.iter().zip(&body.params[1..]).all(|(arg, param)| {
            matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
                if loan_path_local(check, arg) == Some(id))
        })
        || loan_path_local(check, base) != Some(root)
        || !only_borrow_uses(body, root, &HashSet::from([base.hir_id]))
        || check.expr_ty(boxed) != owner
        || check.expr_ty(receiver) != inner
        || !matches!(check.expr_adjustments(receiver), [a] if matches!(a.kind, Adjust::Borrow(_))
            && matches!(a.target.kind(), ty::Ref(_, ty, _) if *ty == inner))
    {
        return None;
    }
    Some((types.blood(inner).ok()?, receiver.hir_id))
}

pub(crate) fn builtin_reborrow(adjustments: &[Adjustment<'_>]) -> bool {
    adjustments.iter().all(|a| {
        matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_))
    })
}

pub(crate) fn object_reborrow(adjustments: &[Adjustment<'_>]) -> bool {
    match adjustments {
        [prefix @ .., last] if matches!(last.kind, Adjust::Pointer(PointerCoercion::Unsize)) =>
            builtin_reborrow(prefix),
        _ => builtin_reborrow(adjustments),
    }
}

// The signature only proposes a representation. The body must still prove
// the Display delegation and account for every use of the erased parameter.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FormatObject {
    Render,
    Forward(hir::HirId),
}

pub(super) fn format_object<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<FormatObject> {
    let [input, object] = sig.inputs() else { return None };
    let ty::Ref(_, inner, hir::Mutability::Not) = *object.kind() else { return None };
    let ty::Dynamic(preds, ..) = inner.kind() else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = body.params[1].pat.kind
        else { return None };
    if preds.principal()?.def_id().is_local() || !types.tcx.is_mir_available(id) {
        return None;
    }
    if let Some(tail) = direct_tail(body.value)
        && let E::Call(_, [argument]) = tail.kind
        && types.format_arguments(types.tcx.typeck(id.expect_local()).expr_ty(argument))
        && !input.is_ref()
        && types.is_copy(*input)
        && types.tcx.generics_of(id).count() == 0
    {
        return Some(FormatObject::Render);
    }
    Some(FormatObject::Forward(key))
}

// A shared trait object passed straight through to a static operation
// on a type parameter needs no closed enum of implementors. Keep the
// object borrowed and require the *pair* (object, result) to supply
// the operation. The other argument is still lowered in the usual way.
pub struct SharedOperation {
    pub call: hir::HirId,
    pub name: String,
    pub method: DefId,
    input: String,
}

impl SharedOperation {
    pub(super) fn signature<'tcx>(
        &self,
        types: &Types<'tcx>,
        function: &mut Function<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Result<(), String> {
        let output = types.signature_type(sig.output())?;
        let source = types.signature_type(sig.inputs()[0])?;
        let object = if output == "BaObject" || source == "BaObject" {
            "BaObject2"
        } else {
            "BaObject"
        };
        if matches!(sig.output().kind(), ty::Param(_)) {
            function.generics.push(output.clone());
        }
        function.generics.push(format!("{object}: {}<{output}>", self.name));
        function.output = output;
        function.params = vec![
            ("source".into(), source),
            ("object".into(), object.into()),
        ];
        types.witness_declarations.borrow_mut().insert(
            self.name.clone(),
            format!(
                "pub trait {}<Output> {{\n    fn invoke(input: {}, object: Self) -> Output\n}}",
                self.name, self.input
            ),
        );
        Ok(())
    }
}

pub(super) fn shared_operation<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
) -> Option<SharedOperation> {
    let tcx = types.tcx;
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    let [source, object] = sig.inputs() else { return None };
    let ty::Ref(_, data, hir::Mutability::Not) = *source.kind() else { return None };
    let ty::Ref(_, erased, hir::Mutability::Not) = *object.kind() else { return None };
    let principal = crate::types::dynamic(erased)?;
    let env = ty::TypingEnv::post_analysis(tcx, id);
    if principal.is_local()
        || tcx.generics_of(id).count() != 1
        || !matches!(sig.output().kind(), ty::Param(p) if p.index == 0)
        || !data.ty_adt_def()?.did().is_local()
        || data.has_non_region_param()
        || !data.is_freeze(tcx, env)
        || !types.snapshot_cloneable_data(data)
        || types.is_partial_view(data)
        || track_caller(tcx, id)
        || sig.safety().is_unsafe()
    {
        return None;
    }
    let [first, second] = body.params else { return None };
    let E::Block(block, None) = body.value.kind else { return None };
    let call = block.expr?;
    let E::Call(fun, [input, arg]) = call.kind else { return None };
    let E::MethodCall(_, base, [], _) = input.kind else { return None };
    let check = tcx.typeck(id.expect_local());
    let projection = check.type_dependent_def_id(input.hir_id)?;
    let direct = |param: &hir::Param<'tcx>, expr: &Expr<'tcx>| {
        matches!((param.pat.kind, expr.kind),
            (PatKind::Binding(hir::BindingMode::NONE, key, _, None), E::Path(ref path))
            if check.qpath_res(path, expr.hir_id) == Res::Local(key))
    };
    // Only the ordinary projection call may evaluate code before dispatch.
    // The object passes through with its original principal and auto traits.
    if !block.stmts.is_empty()
        || !matches!(fun.kind, E::Path(_))
        || !direct(first, base)
        || !direct(second, arg)
        || !projection.is_local()
        || track_caller(tcx, projection)
        || tcx.trait_of_assoc(projection).is_some()
        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(base)) != *source
        || !builtin_reborrow(check.expr_adjustments(base))
        || tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg)) != *object
        || !object_reborrow(check.expr_adjustments(arg))
        || [fun, input, call].iter().any(|e| !check.expr_adjustments(e).is_empty())
    {
        return None;
    }

    // The method must be fully determined by Self. Borrowing a Copy,
    // Freeze payload for the call cannot suppress an observable drop.
    let ty::FnDef(method, args) = *check.expr_ty(fun).kind() else { return None };
    let args = args.skip_binder();
    let owner = tcx.trait_of_assoc(method)?;
    let operation = normalized_signature(tcx, Key::original(method)).ok()?;
    let payload = check.expr_ty(input);
    if owner.is_local()
        || args.len() != 1
        || args.type_at(0) != sig.output()
        || operation.safety().is_unsafe()
        || operation.c_variadic()
        || operation.output() != tcx.types.self_param
        || operation.inputs() != [tcx.erase_and_anonymize_regions(payload), *object]
        || track_caller(tcx, method)
        || check.expr_ty(call) != sig.output()
        || payload.has_non_region_param()
        || payload.is_ref()
        || !tcx.type_is_copy_modulo_regions(env, payload)
        || !payload.is_freeze(tcx, env)
    {
        return None;
    }
    Some(SharedOperation {
        call: call.hir_id,
        name: format!(
            "BaShared_{}_{}",
            tcx.def_path_str(owner).replace("::", "_"),
            ident(tcx.item_name(method))
        ),
        method,
        input: types.signature_type(payload).ok()?,
    })
}

#[derive(Clone)]
pub(crate) struct GetterTransform<'tcx> {
    pub owner: DefId,
    pub borrowed: Ty<'tcx>,
    pub steps: Vec<(DefId, ty::GenericArgsRef<'tcx>, Ty<'tcx>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Dispatch {
    Forwarded,
    Callback,
    MutableWitness,
}

struct Uses<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    binding: hir::HirId,
    env: ty::TypingEnv<'tcx>,
    method: Option<(Option<rustc_span::Symbol>, DefId, String)>,
    sites: Vec<hir::HirId>,
    transform: Option<GetterTransform<'tcx>>,
    dispatch: Dispatch,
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
        if self.dispatch == Dispatch::MutableWitness && !matches!(parent.kind, E::MethodCall(..)) {
            return None;
        }
        if let E::Call(fun, args) = parent.kind {
            if self.dispatch != Dispatch::Callback || fun.hir_id != base.hir_id {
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
            let output = if forwarded_virtual_getter(self.types, method).is_some() {
                self.check.expr_ty(call)
            } else {
                let transform = getter_transform(self.types, method)?;
                let borrowed = transform.borrowed;
                self.transform = Some(transform);
                borrowed
            };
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
            let signature = format!("() -> {}", self.types.blood(record).ok()?);
            return self.record(call, name, method, signature);
        }
        if self.dispatch == Dispatch::Forwarded {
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
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method).instantiate(tcx, substitutions).skip_normalization(),
        );
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || args.len() + 1 != sig.inputs().len()
            || !matches!(*sig.inputs()[0].kind(), ty::Ref(_, _, m) if m == access)
        {
            return None;
        }
        if self.dispatch == Dispatch::MutableWitness {
            if access != hir::Mutability::Mut
                || substitutions.len() != 1
                || substitutions.type_at(0) != object
                || self.types.borrowed(sig.output())
                || !self.check.expr_adjustments(receiver).iter().all(|adjustment| {
                    matches!(
                        adjustment.kind,
                        Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                    )
                })
            {
                return None;
            }
            self.sites.push(call.hir_id);
            return Some(());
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
        let tuple = tcx.instantiate_bound_regions_with_erased(principal).args.type_at(0);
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
        let expected = tcx.erase_and_anonymize_regions(param);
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
) -> Option<(String, Vec<hir::HirId>, Option<GetterTransform<'tcx>>)> {
    // The adapter keeps the original shared or exclusive borrow alive.
    let ty::Ref(_, owner, _) = *input.kind() else {
        return None;
    };
    if crate::types::dynamic(owner).is_none() && !owner.ty_adt_def()?.is_struct() {
        return None;
    }
    let dispatch = if forwarded_only {
        Dispatch::Forwarded
    } else {
        Dispatch::Callback
    };
    let uses = inspect_uses(types, body, index, dispatch)?;
    Some((uses.method?.2, uses.sites, uses.transform))
}

fn inspect_uses<'a, 'tcx>(
    types: &'a Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    index: usize,
    dispatch: Dispatch,
) -> Option<Uses<'a, 'tcx>> {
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
        transform: None,
        dispatch,
        invalid: false,
    };
    uses.visit_expr(body.value);
    (!uses.invalid && !uses.sites.is_empty()).then_some(uses)
}

// Pass only an explicit exclusive borrow of a local T or one direct
// field of an owned local. A deref coercion can change storage.
pub(crate) fn mutable_object_argument<'tcx>(
    check: &TypeckResults<'tcx>,
    arg: &'tcx hir::Expr<'tcx>,
) -> Option<(DefId, ty::ParamTy, &'tcx hir::Expr<'tcx>)> {
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = arg.kind else {
        return None;
    };
    if let E::Field(base, _) = place.kind {
        loan_path_local(check, base)?;
        if !check.expr_adjustments(base).is_empty()
            || !matches!(check.expr_ty(base).kind(), ty::Adt(def, _) if def.is_struct() && def.did().is_local())
        {
            return None;
        }
    } else {
        loan_path_local(check, place)?;
    }
    let ty::Param(param) = *check.expr_ty(place).kind() else {
        return None;
    };
    if !check.expr_adjustments(place).is_empty() || !object_reborrow(check.expr_adjustments(arg)) {
        return None;
    }
    let owner = mutable_object_trait(check.expr_ty_adjusted(arg))?;
    Some((owner, param, place))
}

// A callback cannot take an exclusive slice. Keep the object itself as a
// mutable trait witness when all uses dispatch through its principal vtable.
pub(super) fn mutable_witness<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    index: usize,
    input: Ty<'tcx>,
) -> Option<(DefId, Vec<hir::HirId>)> {
    let owner = mutable_object_trait(input)?;
    let uses = inspect_uses(types, body, index, Dispatch::MutableWitness)?;
    Some((owner, uses.sites))
}

fn mutable_object_trait(input: Ty<'_>) -> Option<DefId> {
    let ty::Ref(_, object, hir::Mutability::Mut) = *input.kind() else {
        return None;
    };
    let ty::Dynamic(predicates, _) = *object.kind() else {
        return None;
    };
    let principal = predicates.principal()?.skip_binder();
    if predicates.len() != 1 || !principal.args.is_empty() || principal.def_id.is_local() {
        return None;
    }
    Some(principal.def_id)
}

// A local alias with no other uses of its receiver can forward the bound
// callback unchanged. Analyze only the immediate callee, never recurse.
pub(super) fn forwarded_getter<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    input: Ty<'tcx>,
) -> Option<(String, DefId, hir::HirId)> {
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let call = block.expr?;
    let E::MethodCall(_, receiver, [], _) = call.kind else {
        return None;
    };
    let E::Path(ref path) = receiver.kind else {
        return None;
    };
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let target = check.type_dependent_def_id(call.hir_id)?;
    if !block.stmts.is_empty()
        || !matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Not))
        || check.qpath_res(path, receiver.hir_id) != Res::Local(binding)
        || !check.expr_adjustments(receiver).iter().all(|a| {
            matches!(
                a.kind,
                Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            )
        })
        || check.expr_ty_adjusted(receiver).peel_refs() != input.peel_refs()
        || tcx.trait_of_assoc(target).is_some()
        || tcx.generics_of(target).count() != 0
    {
        return None;
    }
    let callee = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
    let (signature, _, transform) = callback(types, callee, 0, input, true)?;
    transform?;
    Some((signature, target, receiver.hir_id))
}

// Follow an unbranched composition of unary calls. Every call consumes
// exactly the preceding result, so the receiver and the borrowed snapshot
// cannot be accessed elsewhere. Lower each transformation from its own MIR.
fn getter_transform<'tcx>(types: &Types<'tcx>, method: DefId) -> Option<GetterTransform<'tcx>> {
    use rustc_middle::mir::{self, Operand, StatementKind, TerminatorKind};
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
    let mut value = body.args_iter().next()?;
    let mut block = mir::START_BLOCK;
    let mut seen = HashSet::new();
    let mut borrowed = None;
    let mut steps = Vec::new();
    while seen.insert(block) {
        let data = &body.basic_blocks[block];
        if !data.statements.iter().all(|s| {
            matches!(
                s.kind,
                StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop
            )
        }) {
            return None;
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
            } if args.len() == 1 => {
                let (Operand::Move(place) | Operand::Copy(place)) = &args[0].node else {
                    return None;
                };
                if place.as_local()? != value {
                    return None;
                }
                let ty::FnDef(id, generics) = *func.ty(&body.local_decls, tcx).kind() else {
                    return None;
                };
                value = destination.as_local()?;
                let output = body.local_decls[value].ty;
                if borrowed.is_none() {
                    forwarded_virtual_getter(types, id)?;
                    borrowed = Some(output);
                } else {
                    if output.is_ref()
                        || types.is_partial_view(output)
                        || !types.snapshot_cloneable_data(output)
                        || !output.is_freeze(tcx, ty::TypingEnv::fully_monomorphized())
                        || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
                    {
                        return None;
                    }
                    if Some(id) == tcx.lang_items().clone_fn() {
                        if types.handwritten_clone_data(output) {
                            return None;
                        }
                    } else if !tcx.is_mir_available(id)
                        || tcx.trait_of_assoc(id).is_some()
                        || tcx.generics_of(id).count() != 0
                    {
                        return None;
                    }
                    steps.push((id, generics.skip_binder(), output));
                }
                block = *target;
            }
            TerminatorKind::Return if value == mir::RETURN_PLACE && !steps.is_empty() => {
                return Some(GetterTransform {
                    owner: method,
                    borrowed: borrowed?,
                    steps,
                });
            }
            _ => return None,
        }
    }
    None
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
