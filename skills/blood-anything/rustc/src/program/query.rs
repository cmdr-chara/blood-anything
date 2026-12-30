//! A local method can construct a complete borrowed request while the
//! dependency that observes it has private state absent from its partial
//! view. Only abstract the call on that field. Its argument and all result
//! projections still have to lower through the ordinary HIR/MIR paths.
use super::*;
use hir::ExprKind as E;

pub(crate) struct Query {
    pub(crate) call: hir::HirId,
    pub(crate) input: DefId,
    pub(crate) witness: String,
    pub(crate) forward: Option<DefId>,
    pub(crate) fill: Option<Fill>,
    pub(crate) in_place: bool,
    pub(crate) record: Option<Record>,
    pub(crate) retained: Option<retained::Metadata>,
}

pub(crate) struct Record {
    pub(crate) site: hir::HirId,
    pub(crate) names: Vec<String>,
}

pub(crate) struct Fill {
    pub(crate) setup: hir::HirId,
    pub(crate) output: hir::HirId,
}

fn binding(param: &hir::Param<'_>) -> Option<hir::HirId> {
    let PatKind::Binding(hir::BindingMode::NONE, local, _, None) = param.pat.kind else {
        return None;
    };
    Some(local)
}

fn shared_bytes(ty: Ty<'_>) -> bool {
    crate::types::shared_str(ty)
        || (crate::types::shared_slice(ty)
            && matches!(ty.peel_refs().kind(), ty::Slice(t) if matches!(t.kind(),ty::Uint(ty::UintTy::U8))))
}

// Prove that only the independent source and scalar arguments contribute
// to the request. In particular no alias of the receiver or nested closure
// can observe a different field or substitute a second receiver.
fn producer<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    source: hir::HirId,
    scalar: hir::HirId,
    request: Ty<'tcx>,
) -> bool {
    let valid = |x| producer(types, check, x, source, scalar, request);
    let ty = check.expr_ty(expr);
    if !builtin_reborrow(check.expr_adjustments(expr)) {
        return false;
    }
    match expr.kind {
        E::Lit(_) => ty.is_primitive(),
        E::Path(_) => loan_path_local(check, expr).is_some_and(|p| p == source || p == scalar),
        E::Struct(_, fields, hir::StructTailExpr::None) => {
            types.integer_range(ty) && fields.iter().all(|f| valid(f.expr))
        }
        E::Call(fun, [arg]) => {
            ty == request
                && matches!(*check.expr_ty(fun).kind(), ty::FnDef(id, _) if !id.is_local())
                && loan_path_local(check, arg) == Some(source)
                && valid(arg)
        }
        E::MethodCall(_, recv, args, _) => {
            check
                .type_dependent_def_id(expr.hir_id)
                .is_some_and(|id| !id.is_local())
                && (ty == request || ty.is_primitive())
                && valid(recv)
                && args.iter().all(&valid)
        }
        _ => false,
    }
}

// Trace a fresh, owned output buffer from its allocation to the unique
// mutable reborrow and final transfer or iteration. Both the
// metadata read and the mutation use the same dependency field.
struct Buffer<'tcx> {
    call: &'tcx Expr<'tcx>,
    request: &'tcx Expr<'tcx>,
    setup: hir::HirId,
    getter: DefId,
    ty: Ty<'tcx>,
    output: hir::HirId,
}

// A borrowed flag slice is updated by the actual iterator, in its original
// order. Restrict the accesses to the output buffer and the indexed store.
// Lowering still has to resolve and evaluate next and IndexMut independently.
fn flags<'tcx>(
    check: &TypeckResults<'tcx>,
    loop_stmt: &'tcx hir::Stmt<'tcx>,
    tail: &'tcx Expr<'tcx>,
    buffer: hir::HirId,
    destination: hir::HirId,
) -> Option<()> {
    let hir::StmtKind::Expr(expr) = loop_stmt.kind else {
        return None;
    };
    let E::DropTemps(inner) = expr.kind else {
        return None;
    };
    let E::Match(head, [arm], hir::MatchSource::ForLoopDesugar) = inner.kind else {
        return None;
    };
    let E::Call(_, [iter]) = head.kind else {
        return None;
    };
    let E::MethodCall(_, source, [], _) = iter.kind else {
        return None;
    };
    let E::Loop(block, None, hir::LoopSource::ForLoop, _) = arm.body.kind else {
        return None;
    };
    let (_, some) = crate::lower::Lower::for_loop_step(block).ok()?;
    let PatKind::Struct(_, [field], _) = some.pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.pat.kind else {
        return None;
    };
    let E::Block(body, None) = some.body.kind else {
        return None;
    };
    let [stmt] = body.stmts else { return None };
    let hir::StmtKind::Semi(store) = stmt.kind else {
        return None;
    };
    let E::Assign(place, value, _) = store.kind else {
        return None;
    };
    let E::Index(base, index, _) = place.kind else {
        return None;
    };
    let E::Unary(hir::UnOp::Not, test) = tail.kind else {
        return None;
    };
    let E::MethodCall(_, result, [], _) = test.kind else {
        return None;
    };
    if body.expr.is_some()
        || !matches!(value.kind, E::Lit(_))
        || loan_path_local(check, source) != Some(buffer)
        || loan_path_local(check, result) != Some(buffer)
        || loan_path_local(check, index) != Some(key)
        || loan_path_local(check, base) != Some(destination)
        || !builtin_reborrow(check.expr_adjustments(source))
        || !builtin_reborrow(check.expr_adjustments(result))
        || !builtin_reborrow(check.expr_adjustments(base))
        || check.type_dependent_def_id(iter.hir_id)?.is_local()
        || check.type_dependent_def_id(test.hir_id)?.is_local()
        || check.expr_ty(iter) != check.expr_ty(head)
        || check.expr_ty(iter).ty_adt_def()?.did().is_local()
        || !check.expr_ty(test).is_bool()
    {
        return None;
    }
    Some(())
}

fn buffer<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    root: hir::HirId,
    block: &'tcx hir::Block<'tcx>,
    tail: &'tcx Expr<'tcx>,
    destination: Option<hir::HirId>,
    scalar: hir::HirId,
) -> Option<Buffer<'tcx>> {
    let tcx = types.tcx;
    let (request, output, write, post) = match (destination, block.stmts) {
        (None, [request, output, write]) => (request, output, write, None),
        (Some(dest), [output, request, setup, write, loop_stmt]) => {
            (request, output, write, Some((setup, loop_stmt, dest)))
        }
        _ => return None,
    };
    let hir::StmtKind::Let(req) = request.kind else {
        return None;
    };
    let hir::StmtKind::Let(out) = output.kind else {
        return None;
    };
    let hir::StmtKind::Semi(call) = write.kind else {
        return None;
    };
    let PatKind::Binding(mode, r, _, None) = req.pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, b, _, None) = out.pat.kind else {
        return None;
    };
    if let Some((setup, loop_stmt, dest)) = post {
        let hir::StmtKind::Semi(update) = setup.kind else {
            return None;
        };
        let E::MethodCall(_, recv, [arg], _) = update.kind else {
            return None;
        };
        if mode != hir::BindingMode::MUT
            || loan_path_local(check, recv) != Some(r)
            || loan_path_local(check, arg) != Some(scalar)
            || !builtin_reborrow(check.expr_adjustments(recv))
            || !check.expr_adjustments(arg).is_empty()
            || check.type_dependent_def_id(update.hir_id)?.is_local()
            || !check.expr_ty(update).is_unit()
        {
            return None;
        }
        flags(check, loop_stmt, tail, b, dest)?;
    } else {
        let E::Call(ctor, [returned]) = tail.kind else {
            return None;
        };
        let ty::FnDef(ctor_id, _) = *check.expr_ty(ctor).kind() else {
            return None;
        };
        if mode != hir::BindingMode::NONE
            || !matches!(ctor.kind, E::Path(_))
            || !ctor_id.is_local()
            || !matches!(tcx.def_kind(ctor_id), DefKind::Ctor(..))
            || loan_path_local(check, returned) != Some(b)
            || check.expr_ty(returned) != check.expr_ty(out.init?)
        {
            return None;
        }
    }
    let init = out.init?;
    let E::Call(alloc, [size]) = init.kind else {
        return None;
    };
    let ty::FnDef(alloc_id, _) = *check.expr_ty(alloc).kind() else {
        return None;
    };
    let E::MethodCall(_, reader, [], _) = size.kind else {
        return None;
    };
    let E::Field(base, _) = reader.kind else {
        return None;
    };
    let E::MethodCall(_, field, [request, output], _) = call.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, src) = request.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, dst) = output.kind else {
        return None;
    };
    let ty = check.expr_ty(init);
    let getter = check.type_dependent_def_id(size.hir_id)?;
    let args = check.node_args(size.hir_id);
    let reader_instance = ty::Instance::try_resolve(tcx, env, getter, args).ok()??;
    if req.els.is_some()
        || out.els.is_some()
        || !matches!(alloc.kind, E::Path(_))
        || alloc_id.is_local()
        || !tcx.is_mir_available(alloc_id)
        || !check.expr_ty(call).is_unit()
        || loan_path_local(check, src) != Some(r)
        || loan_path_local(check, dst) != Some(b)
        || loan_path_local(check, base) != Some(root)
        || check.field_index(field.hir_id) != check.field_index(reader.hir_id)
        || check.expr_ty(field) != check.expr_ty(reader)
        || check.expr_ty(src) != check.expr_ty(req.init?)
        || !check.expr_adjustments(req.init?).is_empty()
        || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(reader))
        || check.expr_ty_adjusted(field) != check.expr_ty_adjusted(reader)
        || !check.expr_adjustments(init).is_empty()
        || !builtin_reborrow(check.expr_adjustments(output))
        || check.expr_ty_adjusted(output) != check.expr_ty(output)
        || check.expr_ty(dst) != ty
        || !types.owned_snapshot_data(ty)
        || types.is_partial_view(ty)
        || !check.expr_adjustments(size).is_empty()
        || check.expr_ty(size) != tcx.types.usize
        || getter.is_local()
        || !matches!(reader_instance.def, ty::InstanceKind::Item(d) if d == getter)
        || tcx.trait_of_assoc(getter).is_some()
        || !tcx.is_mir_available(getter)
        || track_caller(tcx, getter)
        || !args.is_empty()
        || tcx.fn_sig(getter).skip_binder().safety().is_unsafe()
        || types.has_observable_drop(ty, env)
    {
        return None;
    }
    Some(Buffer {
        call,
        request: req.init?,
        setup: size.hir_id,
        getter,
        ty,
        output: b,
    })
}

pub(super) fn slice_record<'tcx>(types: &Types<'tcx>, data: Ty<'tcx>, output: Ty<'tcx>) -> bool {
    let tcx = types.tcx;
    (crate::types::shared_slice(data) || crate::types::shared_str(data))
        && types.option_payload(output).is_some_and(|t| {
            let ty::Adt(record, args) = *t.kind() else {
                return false;
            };
            record.did().is_local()
                && record.is_struct()
                && !record.repr().packed()
                && types.is_copy(t)
                && !types.is_partial_view(t)
                && record
                    .all_fields()
                    .filter(|field| field.ty(tcx, args).skip_normalization() == data)
                    .count()
                    == 1
                && record.all_fields().all(|field| {
                    let ty = field.ty(tcx, args).skip_normalization();
                    ty == data || ty.is_usize()
                })
        })
}

pub(super) enum Origin {
    Parameter(hir::HirId),
    Field(hir::HirId, hir::HirId),
}

// An optional result may retain a slice only via a local, transparent
// record constructor. Check the capture, the actual arguments and every
// initializer before constructing the record directly at the projection.
pub(super) fn record<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    origin: Origin,
    payload: Ty<'tcx>,
    callback: &'tcx Expr<'tcx>,
) -> Option<Record> {
    let tcx = types.tcx;
    let E::Closure(closure) = callback.kind else {
        return None;
    };
    let [capture] = tcx.closure_captures(closure.def_id) else {
        return None;
    };
    let body = tcx.hir_body(closure.body);
    let [param] = body.params else { return None };
    let item = binding(&param)?;
    let E::Call(fun, [view, fields @ ..]) = body.value.kind else {
        return None;
    };
    let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let args = tcx.instantiate_bound_regions_with_erased(args);
    let instance = ty::Instance::try_resolve(tcx, env, id, args).ok()??;
    let source = match origin {
        Origin::Parameter(local) if loan_path_local(check, view) == Some(local) => local,
        Origin::Field(owner, read) if view.hir_id == read => owner,
        _ => return None,
    };
    if capture.get_root_variable() != source
        || !matches!(
            capture.info.capture_kind,
            ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
        )
        || !matches!(fun.kind, E::Path(_))
        || !matches!(instance.def,ty::InstanceKind::Item(target) if target==id)
        || !id.is_local()
        || track_caller(tcx, id)
        || tcx.trait_of_assoc(id).is_some()
        || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
        || args.iter().any(|arg| arg.as_region().is_none())
        || !builtin_reborrow(check.expr_adjustments(view))
        || !check.expr_adjustments(body.value).is_empty()
        || tcx.erase_and_anonymize_regions(check.expr_ty(body.value))
            != tcx.erase_and_anonymize_regions(payload)
    {
        return None;
    }
    for arg in fields {
        let E::MethodCall(_, recv, [], _) = arg.kind else {
            return None;
        };
        if loan_path_local(check, recv) != Some(item)
            || !builtin_reborrow(check.expr_adjustments(recv))
            || !check.expr_adjustments(arg).is_empty()
            || !check.expr_ty(arg).is_usize()
            || check.type_dependent_def_id(arg.hir_id)?.is_local()
        {
            return None;
        }
    }
    let constructor = tcx.hir_maybe_body_owned_by(id.expect_local())?;
    let init = direct_tail(constructor.value)?;
    let E::Struct(_, members, hir::StructTailExpr::None) = init.kind else {
        return None;
    };
    let ctor_check = tcx.typeck_body(constructor.id());
    if members.len() != fields.len() + 1
        || members.len() != constructor.params.len()
        || !ctor_check.expr_adjustments(init).is_empty()
    {
        return None;
    }
    let mut names = Vec::new();
    for (member, param) in members.iter().zip(constructor.params) {
        if loan_path_local(ctor_check, member.expr) != Some(binding(param)?)
            || !builtin_reborrow(ctor_check.expr_adjustments(member.expr))
        {
            return None;
        }
        names.push(ident(member.ident.name));
    }
    Some(Record {
        site: body.value.hir_id,
        names,
    })
}

// Local shared getter delegated to one concrete field. Resolve the
// wrapper as well as its one external operation before substituting it.
fn forwarded_getter<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    root: hir::HirId,
    field: &'tcx Expr<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<DefId> {
    let tcx = types.tcx;
    let E::MethodCall(_, recv, [], _) = expr.kind else {
        return None;
    };
    let id = check.type_dependent_def_id(expr.hir_id)?;
    let site = check.node_args(expr.hir_id);
    let instance = ty::Instance::try_resolve(tcx, env, id, site).ok()??;
    let sig = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(id).instantiate(tcx, site))
            .ok()?,
    );
    if !id.is_local()
        || tcx.trait_of_assoc(id).is_some()
        || !matches!(instance.def, ty::InstanceKind::Item(target) if target == id)
        || track_caller(tcx, id)
        || sig.safety().is_unsafe()
        || sig.inputs() != [tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(recv))]
        || sig.output() != tcx.erase_and_anonymize_regions(check.expr_ty(expr))
        || !site.is_empty()
        || loan_path_local(check, recv) != Some(root)
        || !builtin_reborrow(check.expr_adjustments(recv))
        || !matches!(
            check.expr_ty_adjusted(recv).kind(),
            ty::Ref(_, _, hir::Mutability::Not)
        )
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.expect_local())?;
    let [param] = body.params else { return None };
    let inner = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    let (target, method) =
        retained::getter(types, inner, ty::TypingEnv::post_analysis(tcx, id), tail)?;
    let E::Field(base, _) = target.kind else {
        return None;
    };
    if loan_path_local(inner, base) != Some(binding(param)?)
        || !builtin_reborrow(inner.expr_adjustments(base))
        || !inner.expr_adjustments(tail).is_empty()
        || inner.expr_ty(tail) != check.expr_ty(expr)
        || inner.expr_ty(base) != check.expr_ty(recv)
        || inner.field_index(target.hir_id) != check.field_index(field.hir_id)
        || inner.expr_ty(target) != check.expr_ty(field)
    {
        return None;
    }
    Some(method)
}

// A newly allocated output is returned only in the successful branch.
// The predicate reads the same object as the mutable loan, and the
// metadata getter is evaluated only after that test succeeds.
fn retained_buffer<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    shape: retained::Shape<'tcx>,
    root: hir::HirId,
    source: hir::HirId,
    block: &'tcx hir::Block<'tcx>,
    tail: &'tcx Expr<'tcx>,
) -> Option<(Buffer<'tcx>, retained::Metadata)> {
    let [input, output, write] = block.stmts else {
        return None;
    };
    let hir::StmtKind::Let(input) = input.kind else {
        return None;
    };
    let hir::StmtKind::Let(output) = output.kind else {
        return None;
    };
    let hir::StmtKind::Semi(call) = write.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, request, _, None) = input.pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, storage, _, None) = output.pat.kind else {
        return None;
    };
    let init = output.init?;
    let (field, allocate) = retained::getter(types, check, env, init)?;
    let E::Field(owner, _) = field.kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [argument, loan], _) = call.kind else {
        return None;
    };
    let E::Field(_, _) = receiver.kind else {
        return None;
    };
    // A producer can pass the complete request by value or borrow that
    // local directly. The selected method signature is checked below.
    let request_value = match argument.kind {
        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner)
            if builtin_reborrow(check.expr_adjustments(argument)) => inner,
        _ => argument,
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, destination) = loan.kind else {
        return None;
    };
    let E::If(condition, yes, Some(no)) = tail.kind else {
        return None;
    };
    let test = match condition.kind {
        E::DropTemps(test) => test,
        _ => condition,
    };
    let (observed, predicate) = retained::getter(types, check, env, test)?;
    if !types.tcx.is_mir_available(predicate) || !check.expr_adjustments(test).is_empty() {
        return None;
    }
    let E::Block(success, None) = yes.kind else {
        return None;
    };
    let [stmt] = success.stmts else { return None };
    let hir::StmtKind::Let(local) = stmt.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
        return None;
    };
    let read = local.init?;
    let getter = forwarded_getter(types, check, env, root, field, read)?;
    let E::Call(ctor, [literal]) = success.expr?.kind else {
        return None;
    };
    let E::Path(ref some) = ctor.kind else {
        return None;
    };
    let none = direct_tail(no)?;
    let E::Path(ref absent) = none.kind else {
        return None;
    };
    let E::Struct(_, [view, ..], _) = literal.kind else {
        return None;
    };
    let tcx = types.tcx;
    if input.els.is_some()
        || output.els.is_some()
        || local.els.is_some()
        || loan_path_local(check, owner) != Some(root)
        || !builtin_reborrow(check.expr_adjustments(owner))
        || check.field_index(field.hir_id) != check.field_index(receiver.hir_id)
        || check.expr_ty(receiver) != check.expr_ty(field)
        || check.expr_ty(init) != shape.item
        || check.expr_ty(destination) != shape.item
        || !check.expr_adjustments(init).is_empty()
        || !check.expr_adjustments(input.init?).is_empty()
        || check.expr_ty(request_value) != check.expr_ty(input.init?)
        || !check.expr_adjustments(request_value).is_empty()
        || check.expr_ty_adjusted(argument) != check.expr_ty(argument)
        || !builtin_reborrow(check.expr_adjustments(loan))
        || check.expr_ty_adjusted(loan) != check.expr_ty(loan)
        || !check.expr_ty(call).is_unit()
        || !check.expr_ty(test).is_bool()
        || loan_path_local(check, request_value) != Some(request)
        || loan_path_local(check, destination) != Some(storage)
        || loan_path_local(check, observed) != Some(storage)
        || loan_path_local(check, view.expr) != Some(source)
        || !matches!(check.qpath_res(some,ctor.hir_id),Res::Def(DefKind::Ctor(..),id) if tcx.is_lang_item(tcx.parent(id),crate::LangItem::OptionSome))
        || !matches!(check.qpath_res(absent,none.hir_id),Res::Def(DefKind::Ctor(..),id) if tcx.is_lang_item(tcx.parent(id),crate::LangItem::OptionNone))
    {
        return None;
    }
    let metadata = shape.literal(
        types,
        check,
        literal,
        storage,
        (key, read),
        [allocate, getter],
    )?;
    Some((
        Buffer {
            call,
            request: input.init?,
            setup: init.hir_id,
            getter: allocate,
            output: storage,
            ty: shape.item,
        },
        metadata,
    ))
}

// A caller-supplied output field is lent directly to the dependency.
// Its getter is still evaluated by ordinary lowering after the call.
// The only borrow retained in the mapped result comes from the source.
struct InPlace<'tcx> {
    call: &'tcx Expr<'tcx>,
    request: &'tcx Expr<'tcx>,
    output: Ty<'tcx>,
    record: Record,
}

fn in_place<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    destination: hir::HirId,
    source: hir::HirId,
) -> Option<InPlace<'tcx>> {
    let [request, write] = block.stmts else { return None };
    let hir::StmtKind::Let(local) = request.kind else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, input, _, None) = local.pat.kind else {
        return None;
    };
    let hir::StmtKind::Semi(call) = write.kind else { return None };
    let E::MethodCall(_, _, [argument, loan], _) = call.kind else { return None };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, path) = argument.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = loan.kind else {
        return None;
    };
    let E::Field(owner, _) = place.kind else { return None };
    let tail = block.expr?;
    let E::MethodCall(_, get, [callback], _) = tail.kind else { return None };
    let (read, getter) = retained::getter(types, check, env, get)?;
    let E::Field(base, _) = read.kind else { return None };
    let output = check.expr_ty(place);
    if local.els.is_some()
        || !check.expr_ty(call).is_unit()
        || loan_path_local(check, path) != Some(input)
        || check.expr_ty(path) != check.expr_ty(local.init?)
        || !check.expr_adjustments(local.init?).is_empty()
        || loan_path_local(check, owner) != Some(destination)
        || loan_path_local(check, base) != Some(destination)
        || !builtin_reborrow(check.expr_adjustments(owner))
        || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(loan))
        || check.expr_ty_adjusted(loan) != check.expr_ty(loan)
        || check.field_index(place.hir_id) != check.field_index(read.hir_id)
        || check.expr_ty(read) != output
        || types.is_partial_view(check.expr_ty(owner).peel_refs())
        || types.is_partial_view(output)
        || types.borrowed(output)
        || !types.tcx.is_mir_available(getter)
        || !types.is_option_method(check.type_dependent_def_id(tail.hir_id)?)
    {
        return None;
    }
    let record = record(types, check, env, Origin::Parameter(source),
                        types.option_payload(check.expr_ty(tail))?, callback)?;
    Some(InPlace { call, request: local.init?, output, record })
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    allow_forward: bool,
) -> Option<Query> {
    let tcx = types.tcx;
    let env = ty::TypingEnv::post_analysis(tcx, id);
    let (owner, data, extra, destination) = match sig.inputs() {
        [owner, flags, data, start]
            if crate::types::mutable_slice(*flags)
                && matches!(flags.peel_refs().kind(),ty::Slice(t) if t.is_bool())
                && sig.output().is_bool() =>
        {
            (
                owner,
                data,
                std::slice::from_ref(start),
                Some(binding(&body.params[1])?),
            )
        }
        [owner, dest, data, extra @ ..]
            if matches!(*dest.kind(), ty::Ref(_, ty, hir::Mutability::Mut)
                if ty.ty_adt_def().is_some_and(|d| d.did().is_local() && d.is_struct() && !d.repr().packed()))
                && slice_record(types, *data, sig.output()) =>
        {
            (owner, data, extra, Some(binding(&body.params[1])?))
        }
        [owner, data, extra @ ..] => (owner, data, extra, None),
        _ => return None,
    };
    let ty::Ref(_, local, hir::Mutability::Not) = *owner.kind() else {
        return None;
    };
    let ty::Adt(def, owner_args) = *local.kind() else {
        return None;
    };
    let slice_result = slice_record(types, *data, sig.output());
    let shape = retained::Shape::prove(types, env, *data, sig.output());
    if !def.is_struct()
        || !def.did().is_local()
        || def.repr().packed()
        || def.has_dtor(tcx)
        || !shared_bytes(*data)
        || !types.is_partial_view(local)
        || track_caller(tcx, id)
        || sig.safety().is_unsafe()
        || tcx.trait_of_assoc(id).is_some()
        || ty::GenericArgs::identity_for_item(tcx, id)
            .iter()
            .any(|arg| arg.as_region().is_none())
        || (shape.is_none()
            && (types.has_observable_drop(sig.output(), env)
                || types.borrowed(sig.output())
                || (!slice_result && !types.owned_snapshot_data(sig.output()))))
    {
        return None;
    }
    let root = binding(&body.params[0])?;
    let source = binding(&body.params[1 + usize::from(destination.is_some())])?;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    if !check.expr_adjustments(tail).is_empty() || check.expr_ty(tail) != sig.output() {
        return None;
    }
    let scalar = binding(body.params.last()?)?;
    let (fill, retained) = if let Some(shape) = shape {
        if destination.is_some() {
            return None;
        }
        if block.stmts.is_empty() && allow_forward && extra.is_empty() {
            (None, None)
        } else {
            let (fill, metadata) =
                retained_buffer(types, check, env, shape, root, source, block, tail)?;
            (Some(fill), Some(metadata))
        }
    } else {
        (
            buffer(types, check, env, root, block, tail, destination, scalar),
            None,
        )
    };
    let mut projection = None;
    let mut supplied = None;
    let call = if let Some(dest) = destination && slice_result && !block.stmts.is_empty() {
        let output = in_place(types, check, env, block, dest, source)?;
        projection = Some(output.record);
        supplied = Some((output.request, output.output));
        output.call
    } else if let Some(buffer) = &fill {
        if slice_result {
            return None;
        }
        buffer.call
    } else {
        let E::MethodCall(_, recv, args, _) = tail.kind else {
            return None;
        };
        let outer = check.type_dependent_def_id(tail.hir_id)?;
        if allow_forward
            && outer.is_local()
            && block.stmts.is_empty()
            && (extra.is_empty() || destination.is_some())
        {
            let arg = match (destination, args) {
                (Some(dest), [first, arg, offset])
                    if loan_path_local(check, first) == Some(dest)
                        && builtin_reborrow(check.expr_adjustments(first))
                        && (loan_path_local(check, offset) == Some(scalar)
                            || (extra.is_empty() && matches!(offset.kind, E::Lit(_))))
                        && check.expr_adjustments(offset).is_empty() =>
                {
                    arg
                }
                (None, [arg, offset]) if matches!(offset.kind, E::Lit(_)) => arg,
                _ => return None,
            };
            if loan_path_local(check, recv) != Some(root)
                || loan_path_local(check, arg) != Some(source)
                || !builtin_reborrow(check.expr_adjustments(recv))
                || !builtin_reborrow(check.expr_adjustments(arg))
            {
                return None;
            }
            let target = normalized_signature(tcx, Key::original(outer)).ok()?;
            if target.inputs().len() != args.len() + 1
                || target.inputs()[0].peel_refs() != local
                || !target.inputs()[1..].iter().zip(args).all(|(ty, arg)| {
                    tcx.erase_and_anonymize_regions(*ty)
                        == tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg))
                })
                || sig.output() != target.output()
            {
                return None;
            }
            let mut query = prove(
                types,
                outer,
                tcx.hir_maybe_body_owned_by(outer.expect_local())?,
                target,
                false,
            )?;
            query.call = tail.hir_id;
            query.forward = Some(outer);
            query.fill = None;
            return Some(query);
        }
        if destination.is_some() || !types.is_copy(sig.output()) {
            return None;
        }
        if types.is_option_method(outer) {
            match args {
                [] if !slice_result => (),
                [callback] if slice_result => {
                    projection = Some(record(
                        types,
                        check,
                        env,
                        Origin::Parameter(source),
                        types.option_payload(sig.output())?,
                        callback,
                    )?);
                }
                [callback]
                    if let E::Closure(c) = callback.kind
                        && let ty::Closure(_, args) = check.expr_ty(callback).kind()
                        && args.as_closure().upvar_tys().is_empty()
                        && tcx.hir_body(c.body).params.len() == 1 =>
                {
                    ()
                }
                _ => return None,
            }
            recv
        } else if !slice_result {
            tail
        } else {
            return None;
        }
    };
    if extra != [tcx.types.usize] {
        return None;
    }
    let E::MethodCall(_, field, [arg, rest @ ..], _) = call.kind else {
        return None;
    };
    let E::Field(base, _) = field.kind else {
        return None;
    };
    let ty::Adt(external, params) = *check.expr_ty(field).kind() else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let site = check.node_args(call.hir_id);
    let arg_ty = check.expr_ty(arg);
    let request = arg_ty.peel_refs();
    let ty::Adt(input, params_input) = *request.kind() else {
        return None;
    };
    let result = check.expr_ty(call);
    if external.did().is_local()
        || input.did().is_local()
        || method.is_local()
        || !params.is_empty()
        || !types.is_partial_view(check.expr_ty(field))
        || !tcx.is_mir_available(method)
        // The provider must unambiguously identify the receiver subobject.
        || def.all_fields()
            .filter(|f| f.ty(tcx, owner_args).skip_normalization() == check.expr_ty(field))
            .count() != 1
        || !input.is_struct()
        || input.repr().packed()
        || input.has_dtor(tcx)
        || params_input.iter().any(|t| t.as_region().is_none())
        || request.needs_drop(tcx, env)
        || !check.expr_ty(field).needs_drop(tcx, env)
        || !input
            .all_fields()
            .any(|f| crate::types::shared_slice(f.ty(tcx, params_input).skip_normalization()))
        || !input.all_fields().all(|f| {
            let t = f.ty(tcx, params_input).skip_normalization();
            (shared_bytes(t) && crate::types::shared_slice(t))
                || (types.is_copy(t) && types.owned_snapshot_data(t))
        })
        || loan_path_local(check, base) != Some(root)
        || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(field))
        || !matches!(*check.expr_ty_adjusted(field).kind(), ty::Ref(_,t,hir::Mutability::Not) if t==check.expr_ty(field))
        || !builtin_reborrow(check.expr_adjustments(call))
        || !builtin_reborrow(check.expr_adjustments(arg))
        || check.expr_ty_adjusted(arg) != arg_ty
        || !types.is_copy(result)
        || types.borrowed(result)
        || !types.owned_snapshot_data(result)
        || tcx.trait_of_assoc(method).is_some()
        || track_caller(tcx, method)
        || site.consts().next().is_some()
        || site.types().any(|ty| ty != request)
    {
        return None;
    }
    // A request may be passed by value or borrowed directly from a single
    // initialized local. Reject replacement, aliasing and extra statements.
    let value = if let Some((request, _)) = supplied {
        request
    } else if let Some(buffer) = &fill {
        buffer.request
    } else {
        match (block.stmts, arg.kind) {
            ([], _) if request == arg_ty => arg,
            ([stmt], E::Path(_))
                if request == arg_ty
                    && let hir::StmtKind::Let(local) = stmt.kind
                    && local.els.is_none()
                    && let PatKind::Binding(hir::BindingMode::NONE, b, _, None) =
                        local.pat.kind
                    && loan_path_local(check, arg) == Some(b) =>
            {
                local.init?
            }
            ([stmt], E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, path))
                if let hir::StmtKind::Let(local) = stmt.kind
                    && local.els.is_none()
                    && let PatKind::Binding(hir::BindingMode::NONE, b, _, None) =
                        local.pat.kind
                    && loan_path_local(check, path) == Some(b)
                    && check.expr_ty(path) == request =>
            {
                local.init?
            }
            _ => return None,
        }
    };
    if check.expr_ty(value) != request || !producer(types, check, value, source, scalar, request) {
        return None;
    }
    let mut expected = vec![
        tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(field)),
        tcx.erase_and_anonymize_regions(arg_ty),
    ];
    let (fill, extra, metadata, suffix) = match (&fill, rest) {
        (Some(buffer), [out]) => {
            expected.push(tcx.erase_and_anonymize_regions(check.expr_ty(out)));
            let extra = format!(", mut output: {}", types.blood(buffer.ty).ok()?);
            let (metadata, suffix) = match &retained {
                Some(meta) => (
                    format!(
                        "    fn allocate(this: Self) -> {} from {{}}\n    fn metadata(this: Self) -> Option<u64> from {{}}\n",
                        types.blood(buffer.ty).ok()?
                    ),
                    format!(
                        "_{}_{}",
                        types.external_name(buffer.getter),
                        types.external_name(meta.accessors[1])
                    ),
                ),
                None => (
                    "    fn capacity(this: Self) -> u64 from {}\n".to_owned(),
                    format!("_{}", types.external_name(buffer.getter)),
                ),
            };
            let fill = Fill { setup: buffer.setup, output: buffer.output };
            (Some(fill), extra, metadata, suffix)
        }
        (None, [out]) if let Some((_, storage)) = supplied => {
            expected.push(tcx.erase_and_anonymize_regions(check.expr_ty(out)));
            let extra = format!(", mut output: {}", types.blood(storage).ok()?);
            (None, extra, String::new(), String::new())
        }
        (None, []) => (None, String::new(), String::new(), String::new()),
        _ => return None,
    };
    let instance = ty::Instance::try_resolve(tcx, env, method, site).ok()??;
    let ty::InstanceKind::Item(target) = instance.def else {
        return None;
    };
    let resolved = tcx.instantiate_bound_regions_with_erased(
        tcx.try_normalize_erasing_regions(env, tcx.fn_sig(target).instantiate(tcx, instance.args))
            .ok()?,
    );
    if target != method
        || resolved.safety().is_unsafe()
        || resolved.inputs() != expected.as_slice()
        || resolved.output() != tcx.erase_and_anonymize_regions(result)
    {
        return None;
    }
    // Use the full type for the local request, leaving exported partial
    // views (including nested representations) untouched.
    let name = types.external_type(input.did()).ok()?;
    let output = types.blood(result).ok()?;
    let witness = bounded_name(format!(
        "BaQuery_{}_{}{suffix}",
        types.external_name(target),
        name
    ));
    // Neither the scalar result nor the owned output can retain the request.
    let decl = format!(
        "pub trait {witness} {{\n{metadata}    fn invoke(this: Self, input: {name}{extra}) -> {output} from {{}}\n}}"
    );
    let mut decls = types.witness_declarations.borrow_mut();
    if decls.get(&witness).is_some_and(|other| other != &decl) {
        return None;
    }
    decls.insert(witness.clone(), decl);
    Some(Query {
        call: call.hir_id,
        input: input.did(),
        witness,
        forward: None,
        retained,
        record: projection,
        in_place: supplied.is_some(),
        fill,
    })
}
