//! An adapter can take an opaque source from one Option and install an
//! opaque reader in another. Keep both tags and the visible state in Blood.
//! Only the dependency operations use tokens. Check all uses of each token,
//! including captures, before erasing the returned exclusive loan.
mod configured;
mod factory;
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::Types;

mod forward;
mod selection;
mod sequence;

type Id = hir::HirId;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Receiver {
    Borrow,
    Consume,
    Snapshot,
    CopyBytes,
}

#[derive(Clone, Copy)]
pub(super) enum Step {
    Cached,
    Create(Id, Id),
    Take(Id, Id),
    Consume(Id, Id),
    Borrow(Id, Id),
    Optional(Id, Id),
    Inspect(Id, Id, Id, Id),
}

#[derive(Default)]
pub(crate) struct StagedReader {
    initialization: Option<configured::Initialization>,
    factory: Option<factory::Factory>,
    wrap: Option<sequence::Wrap>,
    source_field: Option<rustc_span::Symbol>,
    transfer: Option<configured::Transfer>,
    pub(super) projection: Option<DefId>,
    projections: HashMap<Id, DefId>,
    snapshots: HashMap<Id, Id>,
    pub(crate) input: String,
    steps: HashMap<Id, Step>,
    // The local function that produces the loan has two possible success
    // sites. Each hands out the same token that is in the reader slot.
    install: Option<(Id, Id)>,
    inspect_source: Option<(Id, Id)>,
    calls: HashMap<Id, (String, Receiver)>,
    whole: HashSet<Id>,
    loans: HashSet<Id>,
}

fn question<'tcx>(expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let E::Match(head, _, MatchSource::TryDesugar(_)) = expr.kind else {
        return None;
    };
    let E::Call(_, [value]) = head.kind else {
        return None;
    };
    Some(value)
}

fn parent(tcx: TyCtxt<'_>, id: Id) -> Option<&Expr<'_>> {
    let hir::Node::Expr(expr) = tcx.parent_hir_node(id) else {
        return None;
    };
    Some(expr)
}

impl StagedReader {
    pub(crate) fn factory_output(&self) -> Option<&str> {
        self.factory.as_ref().map(|plan| plan.output.as_str())
            .or_else(|| self.wrap.as_ref().map(|plan| plan.output.as_str()))
    }

    pub(super) fn wraps(&self) -> bool {
        self.wrap.is_some()
    }

    pub(super) fn initializes(&self) -> bool {
        self.initialization.is_some()
    }

    pub(crate) fn lends(&self) -> bool {
        self.install.is_some()
    }

    pub(super) fn step(&self, id: Id) -> Option<Step> {
        self.steps.get(&id).copied()
    }

    pub(super) fn forwards(&self, target: &Self, args: &[&Expr<'_>]) -> bool {
        if let Some(method) = target.projection {
            return matches!(args, [arg] if self.projections.get(&arg.hir_id) == Some(&method));
        }
        args.first().is_some_and(|arg| {
            (self.factory_output() == target.factory_output()
                || self.wrap.is_some() && target.lends())
                && self.input == target.input
                && self.whole.contains(&arg.hir_id)
                && self.loans.contains(&arg.hir_id) == target.lends()
        })
    }

    fn new(input: String) -> Self {
        Self { input, ..Self::default() }
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        Self::direct(types, body, sig).or_else(|| forward::prove(types, body, sig))
            .or_else(|| sequence::prove(types, body, sig))
    }

    fn direct<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
            return configured::projection(types, body, sig)
                .or_else(|| configured::initialization(types, body, sig))
                .or_else(|| factory::prove(types, body, sig));
        };
        let ty::Adt(record, params) = *owner.kind() else {
            return None;
        };
        if !record.did().is_local()
            || !record.is_struct()
            || !types.is_partial_view(owner)
            || params.len() != 1
            || !params.types().next()?.is_param(0)
            || record.has_dtor(tcx)
            || record.repr().packed()
        {
            return None;
        }
        let view = types.views.get(&record.did())?;
        let mut hidden = Vec::new();
        let mut source_field = None;
        for field in record.all_fields() {
            let t = field.ty(tcx, params).skip_normalization();
            if view.fields.contains_key(&field.name) {
                if types.option_payload(t) == Some(params.type_at(0)) && source_field.is_none() {
                    source_field = Some(field.name);
                    continue;
                }
                if t.has_non_region_param()
                    || types.borrowed(t)
                    || types.is_partial_view(t)
                    || types.blood(t).is_err()
                {
                    return None;
                }
                continue;
            }
            let payload = types.option_payload(t)?;
            let ty::Adt(dep, args) = *payload.kind() else {
                return None;
            };
            if dep.did().is_local() || args != params || !dep.is_struct() {
                return None;
            }
            hidden.push(payload);
        }
        let (source, reader) = match (source_field, hidden.as_slice()) {
            (Some(_), [reader]) => (params.type_at(0), *reader),
            (None, [source, reader])
                if source != reader
                    && source.ty_adt_def()?.did().krate == reader.ty_adt_def()?.did().krate =>
            {
                (*source, *reader)
            }
            _ => return None,
        };
        let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind
        else {
            return None;
        };
        let output = if let Some((output, error)) = result_parts(tcx, sig.output()) {
            if types.error_needs_value(error) {
                return None;
            }
            output
        } else {
            source_field?;
            types.option_payload(sig.output())?
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let input = format!("BaStaged_{}", types.external_name(record.did()));
        let mut plan = StagedReader {
            input: input.clone(),
            source_field,
            ..Default::default()
        };
        let mut declarations = Vec::new();
        let mut hidden_uses = HashSet::new();
        let mut handles = Vec::new();
        let mut consume = None;
        if matches!(output.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == reader) {
            if sig.inputs().len() != 1 {
                return None;
            }
            // The guard must borrow the exact field checked for presence.
            // Its unreachable fallback may not consume a captured value.
            let [guard, take, rest @ ..] = block.stmts else {
                return None;
            };
            let StmtKind::Expr(test) = guard.kind else {
                return None;
            };
            let E::If(cond, yes, None) = test.kind else {
                return None;
            };
            let cond = if let E::DropTemps(e) = cond.kind {
                e
            } else {
                cond
            };
            let option = |call: &'tcx Expr<'tcx>, name: &str| {
                let E::MethodCall(_, receiver, _, _) = call.kind else {
                    return None;
                };
                let method = check.type_dependent_def_id(call.hir_id)?;
                (types.is_option_method(method)
                    && tcx.item_name(method).as_str() == name
                    && builtin_reborrow(check.expr_adjustments(receiver)))
                .then_some(receiver)
            };
            let mut field = |call, name, payload| {
                let slot = option(call, name)?;
                let E::Field(base, _) = slot.kind else {
                    return None;
                };
                if loan_path_local(check, base) != Some(root)
                    || types.option_payload(check.expr_ty(slot)) != Some(payload)
                {
                    return None;
                }
                hidden_uses.insert(base.hir_id);
                Some(())
            };
            field(cond, "is_some", reader)?;
            let E::Block(yes, None) = yes.kind else {
                return None;
            };
            let ret = match (yes.stmts, yes.expr) {
                ([stmt], None) if let StmtKind::Semi(ret) = stmt.kind => ret,
                ([], Some(ret)) => ret,
                _ => return None,
            };
            let E::Ret(Some(cached)) = ret.kind else {
                return None;
            };
            let ctor = |expr: &Expr<'tcx>, lang| {
                matches!(expr.kind, E::Call(fun, [_])
                    if matches!(fun.kind, E::Path(ref path)
                        if matches!(check.qpath_res(path, fun.hir_id), Res::Def(DefKind::Ctor(..), id)
                            if tcx.is_lang_item(tcx.parent(id), lang))))
            };
            if let E::Call(_, [unwrap]) = cached.kind
                && ctor(cached, crate::LangItem::ResultOk)
            {
                field(option(unwrap, "unwrap")?, "as_mut", reader)?;
            } else {
                let E::MethodCall(_, _, [fallback], _) = cached.kind else {
                    return None;
                };
                let E::Closure(closure) = fallback.kind else {
                    return None;
                };
                if !tcx.closure_captures(closure.def_id).is_empty() {
                    return None;
                }
                field(option(cached, "ok_or_else")?, "as_mut", reader)?;
            }
            let StmtKind::Let(local) = take.kind else {
                return None;
            };
            let PatKind::TupleStruct(ref path, [binding], _) = local.pat.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(path, local.pat.hir_id) else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome) {
                return None;
            }
            let PatKind::Binding(hir::BindingMode::MUT | hir::BindingMode::NONE, original, _, None) =
                binding.kind
            else {
                return None;
            };
            field(local.init?, "take", source)?;
            plan.steps.insert(guard.hir_id, Step::Cached);
            plan.steps
                .insert(take.hir_id, Step::Take(original, local.els?.hir_id));

            let tail = block.expr?;
            let E::Call(_, [insert]) = tail.kind else {
                return None;
            };
            let E::MethodCall(_, _, [value], _) = insert.kind else {
                return None;
            };
            field(insert, "insert", reader)?;
            if !ctor(tail, crate::LangItem::ResultOk)
                || result_exits(body.value).into_iter().any(|id| {
                    id != body.value.hir_id
                        && id != tail.hir_id
                        && id != cached.hir_id
                        && !ctor(tcx.hir_expect_expr(id), crate::LangItem::ResultErr)
                        && !matches!(tcx.hir_expect_expr(id).kind, E::Call(fun, [_])
                            if matches!(*check.expr_ty(fun).kind(), ty::FnDef(id, _)
                                if tcx.is_lang_item(id, crate::LangItem::TryTraitFromResidual)))
                })
            {
                return None;
            }
            // The transfer always consumes the source, even on failure.
            // The original map_err and all checks around it still run.
            let installed = loan_path_local(check, value)?;
            let statement = rest
                .iter()
                .find(|stmt| matches!(stmt.kind, StmtKind::Let(l) if l.pat.hir_id == installed))?;
            let StmtKind::Let(local) = statement.kind else {
                return None;
            };
            let PatKind::Binding(hir::BindingMode::NONE, _, _, None) = local.pat.kind else {
                return None;
            };
            let init = local.init?;
            let mapped = question(init)?;
            let E::MethodCall(_, call, [_], _) = mapped.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(mapped.hir_id)?;
            if tcx.item_name(method).as_str() != "map_err"
                || tcx.trait_of_assoc(method).is_some()
                || result_parts(tcx, check.expr_ty(call))?.0 != reader
            {
                return None;
            }
            if source_field.is_some() {
                let (transfer, declaration) =
                    configured::transfer(types, body, call, root, original, reader)?;
                if ceded::sites(tcx, body, original).len() != 1 {
                    return None;
                }
                declarations.push((transfer.service.clone(), declaration));
                plan.transfer = Some(transfer);
            } else {
                let E::MethodCall(_, base, [], _) = call.kind else {
                    return None;
                };
                if loan_path_local(check, base) != Some(original)
                    || check.expr_ty_adjusted(base) != source
                {
                    return None;
                }
                handles.push(original);
                consume = Some(call.hir_id);
            }
            plan.install = Some((tail.hir_id, installed));
            plan.steps
                .insert(statement.hir_id, Step::Consume(installed, init.hir_id));
            handles.push(installed);
        } else {
            if types.borrowed(output) || output.has_non_region_param() {
                return None;
            }
            // A consumer names the exclusive loan exactly once, with no
            // possibility of rebinding it to a different owner.
            for stmt in block.stmts {
                if let StmtKind::Let(local) = stmt.kind
                    && let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) =
                        local.pat.kind
                    && local.els.is_none()
                    && let Some(init) = local.init
                    && matches!(check.expr_ty(init).kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == reader)
                    && let Some(operand) = question(init)
                {
                    let optional = types.option_payload(check.expr_ty(operand)).is_some();
                    let call = if optional {
                        let E::MethodCall(_, call, [], _) = operand.kind else {
                            return None;
                        };
                        let id = check.type_dependent_def_id(operand.hir_id)?;
                        if types.option_payload(sig.output()).is_none()
                            || tcx.trait_of_assoc(id).is_some()
                            || tcx.item_name(id).as_str() != "ok"
                            || tcx.crate_name(id.krate).as_str() != "core"
                        {
                            return None;
                        }
                        call
                    } else {
                        operand
                    };
                    if let E::MethodCall(_, base, [], _) = call.kind
                        && loan_path_local(check, base) == Some(root)
                        && check.type_dependent_def_id(call.hir_id)?.is_local()
                        && matches!(result_parts(tcx, check.expr_ty(call))?.0.kind(),
                        ty::Ref(_, t, hir::Mutability::Mut) if *t == reader)
                    {
                        plan.steps.insert(
                            stmt.hir_id,
                            if optional {
                                Step::Optional(binding, call.hir_id)
                            } else {
                                Step::Borrow(binding, init.hir_id)
                            },
                        );
                        plan.loans.insert(base.hir_id);
                        handles.push(binding);
                    }
                }
            }
            // Before opening the reader an adapter may adjust the source in
            // place. Match the actual Option tag without taking its token.
            // Every use of the temporary must be a borrowed dependency call.
            if handles.is_empty() && source_field.is_none()
                && let Some(tail) = block.expr
                && let E::If(cond, _, Some(_)) = tail.kind
                && let E::Let(local) = cond.kind
                && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, slot) = local.init.kind
                && let E::Field(base, _) = slot.kind
                && loan_path_local(check, base) == Some(root)
                && types.option_payload(check.expr_ty(slot)) == Some(source)
                && let PatKind::TupleStruct(ref ctor, [binding], _) = local.pat.kind
                && let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(ctor, local.pat.hir_id)
                && tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome)
                && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = binding.kind
                && check.pat_binding_modes().get(key) == Some(&hir::BindingMode::REF_MUT)
            {
                hidden_uses.insert(base.hir_id);
                handles.push(key);
                plan.inspect_source = Some((tail.hir_id, key));
            }
            if handles.len() > 1 || handles.is_empty() && source_field.is_none() {
                return None;
            }
        }
        for site in ceded::sites(tcx, body, root) {
            if ceded::captured(tcx, site.hir_id, root)
                || site.hir_id.owner != body.value.hir_id.owner
                || !builtin_reborrow(check.expr_adjustments(site))
            {
                return None;
            }
            if hidden_uses.contains(&site.hir_id) {
                continue;
            }
            let p = parent(tcx, site.hir_id)?;
            match p.kind {
                E::Field(_, name)
                    if view.fields.contains_key(&name.name) && Some(name.name) != source_field =>
                {
                    ()
                }
                E::MethodCall(_, recv, [], _)
                    if recv.hir_id == site.hir_id
                        && !plan.lends()
                        && check.type_dependent_def_id(p.hir_id)?.is_local() =>
                {
                    plan.whole.insert(site.hir_id);
                }
                _ => return None,
            }
        }
        if handles.is_empty() && plan.whole.is_empty() {
            return None;
        }
        let (state, source) = if source_field.is_some() {
            let replaced = Ty::new_adt(tcx, record, tcx.mk_args(&[tcx.types.u64.into()]));
            (types.partial_view_type(replaced).ok()?, "")
        } else {
            (
                types.partial_view_type(owner).ok()?,
                "source: Option<u64>, ",
            )
        };
        declarations.push((
            input.clone(),
            format!("pub struct {input} {{ state: {state}, {source}reader: Option<u64> }}"),
        ));
        if plan.lends() {
            let release = format!("{input}Release");
            let decl = format!(
                "pub service {release} {{
    fn source(token: u64) -> ();
    fn reader(token: u64) -> ();
}}"
            );
            declarations.push((release, decl));
        }
        for binding in handles {
            for site in ceded::sites(tcx, body, binding) {
                if ceded::captured(tcx, site.hir_id, binding)
                    || site.hir_id.owner != body.value.hir_id.owner
                    || !builtin_reborrow(check.expr_adjustments(site))
                {
                    return None;
                }
                let call = parent(tcx, site.hir_id)?;
                if plan.install.is_some_and(|(tail, _)| {
                    parent(tcx, call.hir_id).is_some_and(|v| v.hir_id == tail)
                }) {
                    continue;
                }
                if source_field.is_some() && !plan.lends() {
                    if let E::Call(fun, [arg]) = call.kind
                        && arg.hir_id == site.hir_id
                        && let ty::FnDef(id, _) = *check.expr_ty(fun).kind()
                        && id.is_local()
                        && tcx.def_kind(id) == DefKind::AssocFn
                        && matches!(check.expr_ty_adjusted(site).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == reader)
                    {
                        plan.projections.insert(site.hir_id, id);
                        continue;
                    }
                    if let Some((map, name, decl)) = configured::snapshot(types, body, site, call) {
                        declarations.push((name.clone(), decl));
                        plan.calls.insert(call.hir_id, (name, Receiver::CopyBytes));
                        plan.snapshots.insert(map, call.hir_id);
                        continue;
                    }
                    if types.borrowed(check.expr_ty(call)) || !types.is_copy(check.expr_ty(call)) {
                        return None;
                    }
                }
                let mode = if Some(call.hir_id) == consume {
                    Receiver::Consume
                } else {
                    Receiver::Borrow
                };
                let (name, decl) = dependency_call(types, body, site, call, mode)?;
                declarations.push((name.clone(), decl));
                plan.calls.insert(call.hir_id, (name, mode));
            }
        }
        for stmt in block.stmts {
            let Some(binding) = selection::selected(types, body, &plan, stmt) else {
                continue;
            };
            for site in ceded::sites(tcx, body, binding) {
                if ceded::captured(tcx, site.hir_id, binding)
                    || site.hir_id.owner != body.value.hir_id.owner
                    || !builtin_reborrow(check.expr_adjustments(site))
                {
                    return None;
                }
                let call = parent(tcx, site.hir_id)?;
                if matches!(call.kind, E::Field(..)) {
                    continue;
                }
                let (name, decl) = dependency_call(types, body, site, call, Receiver::Snapshot)?;
                declarations.push((name.clone(), decl));
                plan.calls.insert(call.hir_id, (name, Receiver::Snapshot));
            }
        }
        let mut existing = types.witness_declarations.borrow_mut();
        for (name, decl) in declarations {
            if existing.entry(name).or_insert_with(|| decl.clone()) != &decl {
                return None;
            }
        }
        Some(plan)
    }
}

// A provider owns a live external object for each token. Borrowed outputs
// cross the boundary only as immutable snapshots. A consuming call retires
// the source token, including on failure, and returns a fresh reader token.
fn dependency_call<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    site: &'tcx Expr<'tcx>,
    call: &'tcx Expr<'tcx>,
    mode: Receiver,
) -> Option<(String, String)> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
    let E::MethodCall(_, receiver, args, _) = call.kind else {
        return None;
    };
    let target = check.expr_ty(site).peel_refs();
    let method = check.type_dependent_def_id(call.hir_id)?;
    let resolved =
        ty::Instance::try_resolve(tcx, env, method, check.node_args(call.hir_id)).ok()??;
    if receiver.hir_id != site.hir_id
        || !matches!(check.expr_ty_adjusted(site).kind(), ty::Ref(_, inner, _) if *inner == target)
            && mode != Receiver::Consume
        || method.krate != target.ty_adt_def()?.did().krate
        || !builtin_reborrow(check.expr_adjustments(call))
        || !tcx.visibility(method).is_public()
        || tcx.trait_of_assoc(method).is_some()
        || track_caller(tcx, method)
        || tcx.fn_sig(method).skip_binder().safety().is_unsafe()
        || !tcx.generics_of(method).own_params.is_empty()
        || !matches!(resolved.def, ty::InstanceKind::Item(id) if id == method)
    {
        return None;
    }
    if tcx
        .fn_sig(method)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder()
        .safety()
        .is_unsafe()
    {
        return None;
    }
    let mut name = format!("BaReader_{}", types.external_name(method));
    let first = if mode == Receiver::Snapshot {
        let mutable = if check.expr_ty_adjusted(site).is_mutable_ptr() {
            "mut "
        } else {
            ""
        };
        format!("{mutable}item: {}", types.blood(target).ok()?)
    } else {
        "token: u64".into()
    };
    let config;
    let params = match args {
        [arg]
            if mode == Receiver::Snapshot
                && check.expr_ty(arg) == tcx.types.usize
                && loan_path_local(check, arg).is_some()
                && check.expr_adjustments(arg).is_empty() =>
        {
            ", limit: u64"
        }
        [_, ..] if mode == Receiver::Snapshot => return None,
        [] => "",
        [arg] if matches!(arg.kind, E::Lit(_)) && check.expr_ty(arg).is_bool()
            && check.expr_adjustments(arg).is_empty() => ", value: bool",
        [arg]
            if check.expr_ty_adjusted(arg) == check.expr_ty(arg)
                && matches!(check.expr_ty(arg).kind(),ty::Ref(_,s,hir::Mutability::Mut)
                            if matches!(s.kind(),ty::Slice(u) if *u == tcx.types.u8))
                && builtin_reborrow(check.expr_adjustments(arg))
                && body
                    .params
                    .iter()
                    .skip(1)
                    .any(|p| Some(p.pat.hir_id) == loan_path_local(check, arg)) =>
        {
            ", mut buffer: [u8]"
        }
        [arg]
            if let E::Path(ref path) = arg.kind
                && let Res::Def(DefKind::AssocConst, id) = check.qpath_res(path, arg.hir_id)
                && id.krate == method.krate
                && tcx.trait_of_assoc(id).is_none()
                && tcx.generics_of(id).count() == 0
                && !check.expr_ty(arg).has_non_region_param()
                && check.expr_adjustments(arg).is_empty()
                && types.is_copy(check.expr_ty(arg)) =>
        {
            name.push_str(&format!("_{}", types.external_name(id)));
            ""
        }
        [arg]
            if matches!(arg.kind, E::Struct(..))
                && let ty::Adt(def, fields) = *check.expr_ty(arg).kind()
                && def.did().krate == method.krate
                && def.is_struct()
                && fields.is_empty()
                && def
                    .all_fields()
                    .all(|f| f.ty(tcx, fields).skip_normalization().is_integral())
                && types.is_copy(check.expr_ty(arg))
                && check.expr_adjustments(arg).is_empty() =>
        {
            config = format!(", config: {}", types.blood(check.expr_ty(arg)).ok()?);
            &config
        }
        _ => return None,
    };
    let result = check.expr_ty(call);
    let (payload, error) = result_parts(tcx, result).map_or((result, None), |(t, e)| (t, Some(e)));
    if mode == Receiver::Snapshot
        && (error.is_none()
            || !(payload.is_unit()
                || payload
                    .ty_adt_def()
                    .is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::String))))
    {
        return None;
    }
    let mut ret = if mode == Receiver::Consume {
        "u64".into()
    } else {
        if payload.has_non_region_param()
            || types.is_partial_view(payload.peel_refs())
            || payload.is_mutable_ptr()
            || !payload.peel_refs().is_freeze(tcx, env)
        {
            return None;
        }
        if mode == Receiver::CopyBytes {
            "Option<Vec<u8>>".into()
        } else {
            types.blood(payload.peel_refs()).ok()?
        }
    };
    if let Some(err) = error {
        if err.has_non_region_param() || types.borrowed(err) {
            return None;
        }
        ret = format!("std.Result<{ret}, {}>", types.blood(err).ok()?);
    }
    let decl =
        format!("pub service {name} {{\n    fn invoke({first}{params}) -> {ret} from {{}};\n}}");
    Some((name, decl))
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn reader_step(
        &mut self,
        step: Step,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let f = &self.program.functions[&self.key];
        let owner = &f.params[0].0;
        let service = format!("{}Release", f.params[0].1);
        match step {
            Step::Cached => {
                for name in ["baSourceLive", "baReaderLive"] {
                    if self.program.global_names.contains(name)
                        || !self.local_names.borrow_mut().used.insert(name.to_owned())
                    {
                        return Err("reader guard name collision".into());
                    }
                }
                let token = self.unique_local("baCached".into());
                lines.push(format!(
                    "match {owner}.reader {{ .Some({token}) => return {token}, .None => () }}"
                ));
            }
            Step::Take(key, exit) => {
                let hir::Node::Block(otherwise) = self.tcx.hir_node(exit) else {
                    return Err("reader source".into());
                };
                let name = self.local_name(key);
                let token = self.unique_local("baSource".into());
                let missing = self.statements(otherwise)?;
                let slot = f
                    .staged_reader
                    .as_ref()
                    .and_then(|p| p.source_field)
                    .map_or_else(|| "source".to_string(), |s| format!("state.{}", ident(s)));
                lines.push(format!("let {name}: u64 = match std.mem.replace(mut {owner}.{slot}, .None) {{ .Some({token}) => {token}, .None => {missing} }}"));
                self.effects.needs.insert(service.clone());
                lines.push(format!("let baSourceLive = true\ndefer {{ if baSourceLive {{ {service}.source({name}) }} }}"));
            }
            Step::Consume(key, init) => {
                if f.staged_reader
                    .as_ref()
                    .is_some_and(|p| p.transfer.is_none())
                {
                    lines.push("baSourceLive = false".into());
                }
                let name = self.local_name(key);
                let value = self.expr(self.tcx.hir_expect_expr(init))?;
                lines.push(format!("let {name}: u64 = {value}"));
                lines.push(format!("let baReaderLive = true\ndefer {{ if baReaderLive {{ {service}.reader({name}) }} }}"));
            }
            Step::Inspect(key, call, count, getter) => {
                let call = self.tcx.hir_expect_expr(call);
                let E::MethodCall(_, field, [], _) = call.kind else {
                    return Err("missing reader receiver".into());
                };
                let method = self.check.type_dependent_def_id(call.hir_id).ok_or("reader method")?;
                let start = self.calls.len();
                let invocation = self.invoke_instantiated(
                    Key::original(method), &[field], None, Some(self.check.node_args(call.hir_id)),
                    None, Some((call.hir_id, call.span)),
                ).map_err(|error| format!("reader invocation: {error}"))?;
                let captured = self.capture_invocation(start, invocation)?;
                let name = self.local_name(key);
                let token = self.unique_local("baReaderToken".into());
                lines.push(format!("let {name}: u64 = match {captured} {{ .Ok({token}) => {token}, .Err(_) => return .None }}"));
                let name = self.local_name(count);
                let value = self.expr(self.tcx.hir_expect_expr(getter))
                    .map_err(|error| format!("reader observation: {error}"))?;
                lines.push(format!("let {name} = {value}"));
            }
            Step::Optional(key, call) => {
                let name = self.local_name(key);
                let start = self.calls.len();
                let invocation = self.expr(self.tcx.hir_expect_expr(call))?;
                let captured = self.capture_invocation(start, invocation)?;
                let token = self.unique_local("baReaderToken".into());
                lines.push(format!("let {name}: u64 = match {captured} {{ .Ok({token}) => {token}, .Err(_) => return .None }}"));
            }
            Step::Create(key, init) | Step::Borrow(key, init) => {
                let name = self.local_name(key);
                let value = self.expr(self.tcx.hir_expect_expr(init))?;
                lines.push(format!("let {name}: u64 = {value}"));
            }
        }
        Ok(())
    }

    pub(super) fn reader_expr(&mut self, plan: &StagedReader, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let f = &self.program.functions[&self.key];
        let owner = &f.params[0].0;
        if let Some((tail, key)) = plan.inspect_source
            && tail == e.hir_id
            && let E::If(_, yes, Some(no)) = e.kind
        {
            let name = self.local_name(key);
            return Some((|| {
                let yes = self.expr(yes)?;
                let no = self.expr(no)?;
                Ok(format!(
                    "match {owner}.source {{ .Some({name}) => {yes}, .None => {no} }}"
                ))
            })());
        }
        if let Some(wrapper) = &plan.wrap && let Some(code) = wrapper.expr(self, e) {
            return Some(code);
        }
        if let Some(factory) = &plan.factory && let Some(code) = factory.expr(self, e) {
            return Some(code);
        }
        if let Some(init) = &plan.initialization {
            return init.expr(self, e);
        }
        if let Some(&call) = plan.snapshots.get(&e.hir_id) {
            return Some(self.expr(self.tcx.hir_expect_expr(call)));
        }
        if let Some(t) = &plan.transfer
            && e.hir_id == t.call
        {
            let options = self.unique_local("baOptions".into());
            let token = self.local_name(t.token);
            let service = &t.service;
            self.effects.needs.insert(service.clone());
            self.std_results.insert(e.hir_id);
            return Some(Ok(block(&[
                format!(
                    "let {options} = {service}.duplicate({owner}.state.{})",
                    t.options
                ),
                "baSourceLive = false".into(),
                format!("{service}.invoke(move {options}, {token})"),
            ])));
        }
        if let Some((tail, key)) = plan.install
            && e.hir_id == tail
        {
            let name = self.local_name(key);
            return Some(Ok(block(&[
                format!("{owner}.reader = .Some({name})"),
                "baReaderLive = false".into(),
                name,
            ])));
        }
        if let E::Path(_) = e.kind
            && self.parameter_index(e) == Some(0)
        {
            // The call lowering handles forwarding to another proven
            // adapter. All ordinary field accesses stay on the state view.
            if plan.loans.contains(&e.hir_id)
                || plan.source_field.is_some() && plan.whole.contains(&e.hir_id)
            {
                return Some(Err("unproved reader producer".into()));
            }
            return Some(Ok(format!("{owner}.state")));
        }
        let (service, mode) = plan.calls.get(&e.hir_id)?;
        let E::MethodCall(_, receiver, args, _) = e.kind else {
            return None;
        };
        let name = if plan.projection.is_some() {
            owner.clone()
        } else {
            self.local_name(self.expr_local(receiver)?)
        };
        let mode = *mode;
        let name = if mode == Receiver::Snapshot
            && self.check.expr_ty_adjusted(receiver).is_mutable_ptr()
        {
            format!("mut {name}")
        } else {
            name
        };
        let mut extra = String::new();
        if let [arg] = args
            && self.check.expr_ty(arg).is_ref()
        {
            extra = format!(
                ", mut {}",
                self.program.functions[&self.key].params[self.parameter_index(arg)?].0
            );
        }
        if let [arg] = args
            && (matches!(arg.kind, E::Struct(..) | E::Lit(_)) || mode == Receiver::Snapshot)
        {
            match self.expr(arg) {
                Ok(value) => extra = format!(", {value}"),
                Err(error) => return Some(Err(error)),
            }
        }
        self.effects.needs.insert(service.clone());
        if result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
            self.std_results.insert(e.hir_id);
        }
        Some(Ok(format!("{service}.invoke({name}{extra})")))
    }
}
