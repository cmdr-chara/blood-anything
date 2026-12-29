//! Registrations either reborrow the caller's object directly, or use
//! a live builder produced by a factory borrowing that object.
//! Each callback stays with its Rust DefId, including its monomorphization.
//! Blood threads a linear ticket through the calls in statement order.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::{Types, shared_str};

pub(crate) struct CallbackBuilder<'tcx> {
    receiver: DefId,
    owner: DefId,
    builders: usize,
    calls: Vec<Operation<'tcx>>,
    forward: Option<(DefId, hir::HirId)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Destination {
    Context,
    Builder,
}

// A single linear ticket retains the original context and every builder
// in declaration order. Shadowing a binding never releases an earlier one.
enum Operation<'tcx> {
    Create {
        factory: DefId,
        labels: &'tcx [Expr<'tcx>],
        slot: usize,
    },
    Install(Install<'tcx>),
}

#[derive(Clone)]
struct Install<'tcx> {
    slot: Option<usize>,
    method: DefId,
    labels: &'tcx [Expr<'tcx>],
    callback: DefId,
    captures_label: bool,
    capture: Option<LoopValue<'tcx>>,
    adapters: Vec<(DefId, DefId)>,
}

fn text(check: &TypeckResults<'_>, arg: &Expr<'_>) -> bool {
    shared_str(check.expr_ty(arg))
        && builtin_reborrow(check.expr_adjustments(arg))
        && match arg.kind {
            E::Lit(lit) => matches!(lit.node, LitKind::Str(..)),
            E::Path(ref path) => matches!(
                check.qpath_res(path, arg.hir_id),
                Res::Def(DefKind::Const, _)
            ),
            _ => false,
        }
}

// Reusing a label after constructing the builder must never compute an
// extra argument, execute user code or drop a temporary on the Blood side.
fn label<'tcx>(types: &Types<'tcx>, check: &TypeckResults<'tcx>, arg: &Expr<'tcx>) -> bool {
    if text(check, arg) {
        return true;
    }
    if !check.expr_adjustments(arg).is_empty()
        || !types
            .option_payload(check.expr_ty(arg))
            .is_some_and(shared_str)
    {
        return false;
    }
    let (ctor, item) = match arg.kind {
        E::Call(ctor, [value]) if text(check, value) => (ctor, crate::LangItem::OptionSome),
        E::Path(_) => (arg, crate::LangItem::OptionNone),
        _ => return false,
    };
    let E::Path(ref path) = ctor.kind else {
        return false;
    };
    matches!(check.qpath_res(path, ctor.hir_id), Res::Def(DefKind::Ctor(..), id)
        if types.tcx.is_lang_item(types.tcx.parent(id), item))
}

// A local adapter may wrap a callback before handing it to the builder.
// Keep the complete path so a provider uses the original Rust wrappers,
// including the conversion performed when the stored callback runs.
struct Registration<'tcx> {
    target: DefId,
    args: ty::GenericArgsRef<'tcx>,
    base: &'tcx Expr<'tcx>,
    labels: &'tcx [Expr<'tcx>],
    callback: &'tcx Expr<'tcx>,
}

impl<'tcx> Registration<'tcx> {
    fn resolve(
        check: &Checked<'tcx>,
        owner: DefId,
        builder: Ty<'tcx>,
        destination: Destination,
        call: &'tcx Expr<'tcx>,
    ) -> Option<Self> {
        let tcx = check.tcx;
        let (target, site, base, operands) = match call.kind {
            E::MethodCall(_, recv, operands, _) if destination == Destination::Builder => {
                let method = check.type_dependent_def_id(call.hir_id)?;
                if tcx.trait_of_assoc(method).is_some()
                    || tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder() != builder
                    || !tcx.visibility(method).is_public()
                {
                    return None;
                }
                (method, call.hir_id, recv, operands)
            }
            E::Call(fun, [recv, operands @ ..]) => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, helper) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if !helper.is_local() || !check.expr_adjustments(fun).is_empty() {
                    return None;
                }
                (helper, fun.hir_id, recv, operands)
            }
            _ => return None,
        };
        let [labels @ .., callback] = operands else {
            return None;
        };
        let args = check.node_args(site);
        let raw = tcx.fn_sig(target).instantiate_identity().skip_binder();
        let ty::Param(param) = *raw.inputs().last()?.kind() else {
            return None;
        };
        let callable = tcx.param_env(target).caller_bounds().any(|clause| {
            let Some(bound) = clause.as_trait_clause() else {
                return false;
            };
            let bound = bound.skip_binder();
            matches!(bound.self_ty().kind(),ty::Param(p) if *p == param)
                && tcx.fn_trait_kind_from_def_id(bound.def_id()).is_some()
        });
        let borrow = match destination {
            Destination::Builder => hir::Mutability::Not,
            Destination::Context => hir::Mutability::Mut,
        };
        if !callable
            || track_caller(tcx, target)
            || !builtin_reborrow(check.expr_adjustments(base))
            || !matches!(*check.expr_ty_adjusted(base).kind(),ty::Ref(_, t, mode) if t == builder && mode == borrow)
            || !check.expr_adjustments(call).is_empty()
            || !check.expr_adjustments(callback).is_empty()
            || args.has_non_region_param()
            || !args.iter().all(|arg| arg.as_type().is_some())
        {
            return None;
        }
        let instance =
            ty::Instance::try_resolve(tcx, ty::TypingEnv::post_analysis(tcx, owner), target, args)
                .ok()??;
        if !matches!(instance.def, ty::InstanceKind::Item(id) if id == target) {
            return None;
        }
        let signature = tcx
            .fn_sig(target)
            .instantiate(tcx, args)
            .skip_normalization()
            .skip_binder();
        let output = signature.output();
        // Direct providers call the public function with a fresh &mut
        // for each statement. Reject escaping borrows and any additional
        // type arguments not identified by the callback itself.
        if destination == Destination::Context
            && (!tcx.visibility(target).is_public()
                || !output.is_unit()
                || args.len() != 1
                || !matches!(*signature.inputs().first()?.kind(), ty::Ref(region, ty, hir::Mutability::Mut)
                    if region.is_bound() && ty == builder))
        {
            return None;
        }
        if signature.c_variadic()
            || signature.safety().is_unsafe()
            || !(output.is_unit()
                || matches!(*output.kind(), ty::Ref(_, target, hir::Mutability::Not) if target==builder))
            || signature.inputs().last().copied()? != check.expr_ty(callback)
        {
            return None;
        }
        Some(Self {
            target,
            args,
            base,
            labels,
            callback,
        })
    }

    fn adapter(&self, tcx: TyCtxt<'tcx>, owner: DefId, builder: Ty<'tcx>) -> Option<(Self, DefId)> {
        let body = tcx.hir_maybe_body_owned_by(self.target.as_local()?)?;
        let check = Checked {
            tcx,
            raw: Some(tcx.typeck_body(body.id())),
            args: Some(self.args),
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let next = match (block.stmts, block.expr) {
            ([statement], None) if let StmtKind::Semi(expr) = statement.kind => expr,
            _ => direct_tail(body.value)?,
        };
        let step = Self::resolve(&check, owner, builder, Destination::Builder, next)?;
        if parameter(body, step.base) != Some(0)
            || step.labels.len() != self.labels.len()
            || step.labels.iter().enumerate().any(|(index, label)| {
                parameter(body, label) != Some(index + 1)
                    || !shared_str(check.expr_ty(label))
                    || !builtin_reborrow(check.expr_adjustments(label))
            })
        {
            return None;
        }
        let E::Closure(wrapper) = step.callback.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = body.params.last()?.pat.kind
        else {
            return None;
        };
        let [capture] = tcx.closure_captures(wrapper.def_id) else {
            return None;
        };
        if track_caller(tcx, wrapper.def_id.to_def_id())
            || !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
            || capture.get_root_variable() != id
            || !capture.place.projections.is_empty()
            || check.instantiate(capture.place.base_ty) != check.pat_ty(body.params.last()?.pat)
        {
            return None;
        }
        Some((step, wrapper.def_id.to_def_id()))
    }
}

#[derive(Clone, Copy)]
enum LoopValue<'tcx> {
    Literal(&'tcx Expr<'tcx>),
    Variant(DefId, usize),
}

impl<'tcx> LoopValue<'tcx> {
    fn prove(
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Option<Self> {
        let ty = check.expr_ty(value);
        if !check.expr_adjustments(value).is_empty() {
            return None;
        }
        match value.kind {
            E::Lit(_) if scalar(ty) && (ty.is_bool() || ty.is_integral()) => {
                Some(Self::Literal(value))
            }
            E::Path(ref path) => {
                let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, value.hir_id) else {
                    return None;
                };
                let ty::Adt(def, args) = *ty.kind() else {
                    return None;
                };
                if !def.is_enum() || !args.is_empty() {
                    return None;
                }
                let index = def
                    .variants()
                    .iter()
                    .position(|v| v.ctor_def_id() == Some(ctor) && v.fields.is_empty())?;
                Some(Self::Variant(tcx.parent(ctor), index))
            }
            _ => None,
        }
    }
}

struct LabelLoop<'tcx> {
    key: hir::HirId,
    captured: Option<hir::HirId>,
    values: Vec<(&'tcx Expr<'tcx>, Option<LoopValue<'tcx>>)>,
    call: &'tcx Expr<'tcx>,
}

// Only allow a shared slice whose complete backing array is known. Its
// initializer and destructor are inert even if registration unwinds.
type LabelSlices<'tcx> = HashMap<hir::HirId, &'tcx [Expr<'tcx>]>;

fn label_slice<'tcx>(
    check: &TypeckResults<'tcx>,
    local: &'tcx hir::LetStmt<'tcx>,
) -> Option<(hir::HirId, &'tcx [Expr<'tcx>])> {
    let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = local.pat.kind else {
        return None;
    };
    let init = local.init?;
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, array) = init.kind else {
        return None;
    };
    let E::Array(values) = array.kind else {
        return None;
    };
    let ty::Ref(_, slice, hir::Mutability::Not) = *check.pat_ty(local.pat).kind() else {
        return None;
    };
    if local.els.is_some()
        || !matches!(*slice.kind(), ty::Slice(element) if shared_str(element))
        || !matches!(*check.expr_ty(array).kind(), ty::Array(element, _) if shared_str(element))
        || !check.expr_adjustments(array).is_empty()
        || !check.expr_adjustments(init).iter().all(|a| {
            matches!(
                a.kind,
                Adjust::Deref(DerefAdjustKind::Builtin)
                    | Adjust::Borrow(_)
                    | Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
            )
        })
        || !values.iter().all(|value| text(check, value))
    {
        return None;
    }
    Some((id, values))
}

impl<'tcx> LabelLoop<'tcx> {
    // Only rustc's for-loop desugaring over an array or slice of constant &str.
    // Creating the array and dropping the unvisited suffix cannot run
    // user code, including when an installation has already unwound.
    fn prove(
        tcx: TyCtxt<'tcx>,
        check: &TypeckResults<'tcx>,
        expr: &'tcx Expr<'tcx>,
        slices: &LabelSlices<'tcx>,
    ) -> Option<Self> {
        let E::Match(head, [arm], MatchSource::ForLoopDesugar) = expr.kind else {
            return None;
        };
        let E::Call(into_iter, [array]) = head.kind else {
            return None;
        };
        let E::Loop(block, None, LoopSource::ForLoop, _) = arm.body.kind else {
            return None;
        };
        let (next, some) = Lower::for_loop_step(block).ok()?;
        let E::Call(next_fn, [_]) = next.kind else {
            return None;
        };
        let PatKind::Struct(_, [field], _) = some.pat.kind else {
            return None;
        };
        if !matches!(check.expr_ty(into_iter).kind(), ty::FnDef(id, _) if tcx.is_lang_item(*id, crate::LangItem::IntoIterIntoIter))
            || !matches!(check.expr_ty(next_fn).kind(), ty::FnDef(id, _) if tcx.is_lang_item(*id, crate::LangItem::IteratorNext))
            || !check.expr_adjustments(array).is_empty()
        {
            return None;
        }
        let E::Block(body, None) = some.body.kind else {
            return None;
        };
        let call = match (body.stmts, body.expr) {
            ([statement], None) if let StmtKind::Semi(expr) = statement.kind => expr,
            _ => direct_tail(some.body)?,
        };
        let (key, captured) = match field.pat.kind {
            PatKind::Tuple([name, data], dots) if dots.as_opt_usize().is_none() => {
                let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = data.kind else {
                    return None;
                };
                let env = ty::TypingEnv::post_analysis(tcx, expr.hir_id.owner.def_id);
                if !shared_str(check.pat_ty(name))
                    || !tcx.type_is_copy_modulo_regions(env, check.pat_ty(data))
                {
                    return None;
                }
                (name, Some(id))
            }
            _ => (field.pat, None),
        };
        let key_ty = check.pat_ty(key);
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = key.kind else {
            return None;
        };
        let items = match array.kind {
            E::Array(items) if shared_str(key_ty) => items,
            E::Path(ref path)
                if captured.is_none()
                    && matches!(*key_ty.kind(), ty::Ref(_, element, hir::Mutability::Not) if shared_str(element)) =>
            {
                let Res::Local(id) = check.qpath_res(path, array.hir_id) else {
                    return None;
                };
                *slices.get(&id)?
            }
            _ => return None,
        };
        let mut values = Vec::new();
        for item in items {
            let (name, data) = if captured.is_some() {
                let E::Tup([name, data]) = item.kind else {
                    return None;
                };
                if !check.expr_adjustments(item).is_empty() {
                    return None;
                }
                (name, Some(LoopValue::prove(tcx, check, data)?))
            } else {
                (item, None)
            };
            if !text(check, name) {
                return None;
            }
            values.push((name, data));
        }
        (!values.is_empty()).then_some(Self {
            key,
            captured,
            values,
            call,
        })
    }
}

struct Registrar<'tcx> {
    check: &'tcx TypeckResults<'tcx>,
    owner: DefId,
    binding: hir::HirId,
    object: Ty<'tcx>,
    builders: HashMap<hir::HirId, (Ty<'tcx>, usize)>,
    slices: LabelSlices<'tcx>,
    calls: Vec<Operation<'tcx>>,
}

impl<'tcx> Registrar<'tcx> {
    fn sequence(
        &mut self,
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        block: &'tcx hir::Block<'tcx>,
    ) -> Option<()> {
        for step in block.stmts {
            match step.kind {
                StmtKind::Item(_) => {}
                StmtKind::Let(local) => {
                    if let Some((id, values)) = label_slice(self.check, local) {
                        self.slices.insert(id, values);
                    } else {
                        self.create(types, body, local)?;
                    }
                }
                StmtKind::Semi(call) | StmtKind::Expr(call) => self.install(types.tcx, call)?,
            }
        }
        if let Some(call) = block.expr {
            self.install(types.tcx, call)?;
        }
        self.calls
            .iter()
            .any(|op| matches!(op, Operation::Install(_)))
            .then_some(())
    }

    fn create(
        &mut self,
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Option<()> {
        let tcx = types.tcx;
        let check = self.check;
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = local.pat.kind else {
            return None;
        };
        let init = local.init?;
        let E::Call(fun, [base, labels @ ..]) = init.kind else {
            return None;
        };
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::Fn, factory) = check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        let builder = check.expr_ty(init);
        let ty::Adt(def, params) = *builder.kind() else {
            return None;
        };
        if local.els.is_some()
            || !def.is_struct()
            || !params.is_empty()
            || !tcx.visibility(factory).is_public()
            || track_caller(tcx, factory)
            || tcx.generics_of(factory).count() != 0
            || !check.expr_adjustments(fun).is_empty()
            || !check.expr_adjustments(init).is_empty()
            || parameter(body, base) != Some(0)
            || check.expr_ty_adjusted(base) != check.pat_ty(body.params.first()?.pat)
            || !builtin_reborrow(check.expr_adjustments(base))
            || !labels.iter().all(|arg| label(types, check, arg))
        {
            return None;
        }
        // Inspect the lifetime binder before normalizing away regions.
        let sig = tcx.fn_sig(factory).instantiate_identity().skip_binder();
        if sig.c_variadic()
            || sig.safety().is_unsafe()
            || sig.output() != builder
            || !matches!(*sig.inputs().first()?.kind(), ty::Ref(region, target, hir::Mutability::Mut)
                    if region.is_bound() && target == self.object)
        {
            return None;
        }

        let instance = ty::Instance::try_resolve(
            tcx,
            ty::TypingEnv::post_analysis(tcx, self.owner),
            factory,
            check.node_args(fun.hir_id),
        )
        .ok()??;
        if !matches!(instance.def, ty::InstanceKind::Item(id) if id == factory) {
            return None;
        }
        let slot = self.builders.len();
        self.builders.insert(binding, (builder, slot));
        self.calls.push(Operation::Create {
            factory,
            labels,
            slot,
        });
        Some(())
    }

    fn install(&mut self, tcx: TyCtxt<'tcx>, call: &'tcx Expr<'tcx>) -> Option<()> {
        let check = self.check;
        let owner = self.owner;
        let mut call = call;
        while let E::DropTemps(inner) = call.kind {
            call = inner;
        }
        let iteration = LabelLoop::prove(tcx, check, call, &self.slices);
        let call = iteration.as_ref().map_or(call, |it| it.call);
        let site = Checked {
            tcx,
            raw: Some(check),
            args: None,
        };
        let (base, destination) = match call.kind {
            E::MethodCall(_, recv, ..) => (recv, Destination::Builder),
            E::Call(_, [recv, ..]) => match recv.kind {
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, local)
                    if check.expr_adjustments(local).is_empty() =>
                {
                    (local, Destination::Builder)
                }
                _ => (recv, Destination::Context),
            },
            _ => return None,
        };
        let E::Path(ref path) = base.kind else {
            return None;
        };
        let Res::Local(binding) = check.qpath_res(path, base.hir_id) else {
            return None;
        };
        let (builder, slot) = match destination {
            Destination::Context if binding == self.binding => (self.object, None),
            Destination::Context => return None,
            Destination::Builder => {
                let &(ty, slot) = self.builders.get(&binding)?;
                (ty, Some(slot))
            }
        };
        let mut step = Registration::resolve(&site, owner, builder, destination, call)?;
        let labels = step.labels;
        if let Some(it) = &iteration {
            let [label] = labels else { return None };
            if !matches!(label.kind, E::Path(ref path) if check.qpath_res(path, label.hir_id) == Res::Local(it.key))
                || !shared_str(check.expr_ty_adjusted(label))
                || !builtin_reborrow(check.expr_adjustments(label))
            {
                return None;
            }
        } else if !labels.iter().all(|arg| text(check, arg)) {
            return None;
        }
        let callback = step.callback;
        // A zero-sized closure can still depend on its enclosing
        // type parameters. Only a concrete function item is reusable
        // across different instantiations of a generic parent.
        let mut captures_label = false;
        let captured = iteration.as_ref().and_then(|it| it.captured);
        let target = match (callback.kind, *check.expr_ty(callback).kind()) {
            (E::Closure(c), ty::Closure(target, _))
                if tcx.generics_of(owner).count() == 0 && !track_caller(tcx, target) =>
            {
                match tcx.closure_captures(c.def_id) {
                    [] if captured.is_none() => {}
                    [capture]
                        if Some(capture.get_root_variable()) == captured
                            && capture.place.projections.is_empty()
                            && matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue) => {}
                    [capture]
                        if captured.is_none()
                            && iteration
                                .as_ref()
                                .is_some_and(|it| it.key == capture.get_root_variable())
                            && capture.place.projections.is_empty()
                            && shared_str(capture.place.base_ty)
                            && matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue) =>
                    {
                        captures_label = true;
                    }
                    _ => return None,
                }
                target
            }
            (E::Path(_), ty::FnDef(target, args))
                if captured.is_none()
                    && matches!(tcx.def_kind(target), DefKind::Fn | DefKind::AssocFn)
                    && tcx.trait_of_assoc(target).is_none()
                    && args.skip_binder().is_empty()
                    && !track_caller(tcx, target) =>
            {
                target
            }
            _ => return None,
        };
        let mut adapters = Vec::new();
        while destination == Destination::Builder && tcx.def_kind(step.target) == DefKind::Fn {
            if adapters.iter().any(|&(id, _)| id == step.target) {
                return None;
            }
            let (next, wrapper) = step.adapter(tcx, owner, builder)?;
            adapters.push((step.target, wrapper));
            step = next;
        }
        let install = Install {
            slot,
            method: step.target,
            labels,
            callback: target,
            captures_label,
            capture: None,
            adapters,
        };
        if let Some(it) = iteration {
            for (value, capture) in it.values {
                self.calls.push(Operation::Install(Install {
                    labels: std::slice::from_ref(value),
                    capture,
                    ..install.clone()
                }));
            }
        } else {
            self.calls.push(Operation::Install(install));
        }
        Some(())
    }
}

impl<'tcx> CallbackBuilder<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, object, hir::Mutability::Mut) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(record, args) = *object.kind() else {
            return None;
        };
        if !record.is_struct() || !args.is_empty() {
            return None;
        }
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let id = body.id().hir_id.owner.def_id;
            let owner = id.to_def_id();
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let check = tcx.typeck_body(body.id());
            let (first, rest) = body.params.split_first()?;
            if track_caller(tcx, owner)
                || check.pat_ty(first.pat) != receiver
                || !check.expr_ty(body.value).is_unit()
                || rest.iter().any(|param| {
                    let ty = check.pat_ty(param.pat);
                    !scalar(ty)
                        && !(matches!(ty.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, ty))
                })
            {
                return None;
            }
            let E::Block(block, None) = body.value.kind else {
                return None;
            };
            let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = first.pat.kind else {
                return None;
            };
            let mut registrar = Registrar {
                check,
                owner,
                binding,
                object,
                builders: HashMap::new(),
                slices: LabelSlices::new(),
                calls: Vec::new(),
            };
            if registrar.sequence(types, body, block).is_some() {
                return Some(Self {
                    receiver: record.did(),
                    owner,
                    builders: registrar.builders.len(),
                    calls: registrar.calls,
                    forward,
                });
            }
            let tail = match (block.stmts, block.expr) {
                ([statement], None) if let StmtKind::Semi(expr) = statement.kind => Some(expr),
                _ => direct_tail(body.value),
            };
            if let Some(tail) = tail
                && let E::Call(fun, [base, args @ ..]) = tail.kind
                && let E::Path(ref path) = fun.kind
                && let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id)
            {
                if parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || check.expr_ty_adjusted(base) != receiver
                    || !check.expr_adjustments(fun).is_empty()
                    || !check.expr_adjustments(tail).is_empty()
                    || args.iter().any(|e| {
                        !check.expr_adjustments(e).is_empty()
                            || !(parameter(body, e).is_some_and(|i| i > 0)
                                || matches!(e.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((target, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                continue;
            }
            return None;
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        let name = format!("BaCallbackContext{}", identity(self.receiver));
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.owner == next.owner
            && self.receiver == next.receiver
            && args
                .first()
                .is_some_and(|a| self.forward == Some((id, a.hir_id)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn callback_builder_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &CallbackBuilder<'tcx>,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let direct = proof.builders == 0;
        let mixed = !direct
            && (proof.builders > 1
                || proof
                    .calls
                    .iter()
                    .any(|op| matches!(op, Operation::Install(step) if step.slot.is_none())));
        let paired = proof
            .calls
            .iter()
            .any(|op| matches!(op, Operation::Install(step) if step.capture.is_some()));
        let prefix = if paired {
            "BaPairedCallbacks"
        } else if mixed {
            "BaRegistrations"
        } else if direct {
            "BaContextCalls"
        } else {
            "BaCallbacks"
        };
        let service = format!("{prefix}{}", identity(proof.owner));
        let ticket = format!("BaBuilder{}", identity(proof.owner));
        let receiver = &self.program.functions[&self.key].params[0].0;
        let failure = if mixed {
            "Retain context and builders. Drop live builders in reverse order on release or during unwind before returning None."
        } else if !direct {
            "None means unwind after releasing the builder."
        } else {
            "Reborrow the context for each call. False means unwind."
        };
        let mut decl = format!(
            "pub service {service} {{\n    // {}: use original static labels and callbacks. {failure}\n",
            self.tcx.def_path_str(proof.owner)
        );
        let mut code = String::from("{\n");
        let mut current = format!("{receiver}.token");
        for (i, op) in proof.calls.iter().enumerate() {
            let (operation, origin, labels) = match op {
                Operation::Create {
                    factory,
                    labels,
                    slot,
                } => {
                    let name = if mixed {
                        decl.push_str(&format!("    // Keep builder {slot}.\n"));
                        format!("create{slot}")
                    } else {
                        "create".to_owned()
                    };
                    (name, self.tcx.def_path_str(*factory), *labels)
                }
                Operation::Install(step) => {
                    let operation = if mixed {
                        match step.slot {
                            Some(slot) => format!("install{i}On{slot}"),
                            None => format!("install{i}OnContext"),
                        }
                    } else {
                        format!("install{}", if direct { i + 1 } else { i })
                    };
                    if step.captures_label {
                        decl.push_str("    // Capture the original static label0 by value.\n");
                    }
                    for &(adapter, wrapper) in &step.adapters {
                        decl.push_str(&format!(
                            "    // via {} wrapping {}\n",
                            self.tcx.def_path_str(adapter),
                            self.tcx.def_path_str(wrapper)
                        ));
                    }
                    let method = self.tcx.def_path_str(step.method);
                    let callback = self.tcx.def_path_str(step.callback);
                    (operation, format!("{method} with {callback}"), step.labels)
                }
            };
            let input = if i == 0 || direct {
                "token: u64".to_owned()
            } else {
                format!("move value: {ticket}")
            };
            let mut params = vec![input];
            let mut values = vec![current.clone()];
            for (index, label) in labels.iter().enumerate() {
                let ty = self.program.types.blood(self.check.expr_ty(label))?;
                params.push(format!("label{index}: {ty}"));
                let value = self.expr(label)?;
                let local = self.unique_local(format!("baLabel{i}_{index}"));
                code.push_str(&format!("    let {local}: {ty} = {value}\n"));
                values.push(local);
            }
            if let Operation::Install(step) = op
                && let Some(data) = step.capture
            {
                let (ty, value) = match data {
                    LoopValue::Literal(expr) => (
                        self.program.types.blood(self.check.expr_ty(expr))?,
                        self.expr(expr)?,
                    ),
                    LoopValue::Variant(id, index) => {
                        decl.push_str(&format!(
                            "    // Capture {} by declaration index.\n",
                            self.tcx.def_path_str(id)
                        ));
                        ("u32".to_owned(), format!("{index}u32"))
                    }
                };
                let local = self.unique_local(format!("baCapture{i}"));
                code.push_str(&format!("    let {local}: {ty} = {value}\n"));
                params.push(format!("captured: {ty}"));
                values.push(local);
            }
            decl.push_str(&format!(
                "    // {origin}\n    fn {operation}({}) -> ",
                params.join(", ")
            ));
            let args = values.join(", ");
            if direct {
                decl.push_str("bool;\n");
                code.push_str(&format!("    assert {service}.{operation}({args})\n"));
                continue;
            }
            decl.push_str(&format!("Option<{ticket}>;\n"));
            let next = self.unique_local(format!("baBuilder{i}"));
            code.push_str(&format!(
                "    let {next}: {ticket} = match move {service}.{operation}({args}) {{ .Some(v) => move v, .None => {{ assert false }} }}\n"
            ));
            current = format!("move {next}");
        }
        let mut declarations = Vec::new();
        if !direct {
            decl.push_str(&format!("    fn release(move value: {ticket}) -> bool;\n"));
            code.push_str(&format!("    assert {service}.release({current})\n"));
            declarations.push((
                &ticket,
                format!("pub linear struct {ticket} {{ ticket: u64 }}"),
            ));
        }
        decl.push('}');
        code.push('}');
        declarations.push((&service, decl));
        for (name, declaration) in declarations {
            if self.unique_local(name.clone()) != *name
                || self
                    .program
                    .types
                    .witness_declarations
                    .borrow_mut()
                    .entry(name.clone())
                    .or_insert_with(|| declaration.clone())
                    != &declaration
            {
                return Err("conflicting callback builder witness".into());
            }
        }
        self.effects.needs.insert(service);
        Ok(code)
    }
}
