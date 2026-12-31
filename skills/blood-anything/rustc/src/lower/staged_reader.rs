//! An adapter can take an opaque source from one Option and install an
//! opaque reader in another. Keep both tags and the visible state in Blood.
//! Only the dependency operations use tokens. Check all uses of each token,
//! including captures, before erasing the returned exclusive loan.
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::Types;

type Id = hir::HirId;

#[derive(Clone, Copy)]
pub(super) enum Step {
    Cached,
    Take(Id, Id),
    Consume(Id, Id),
    Borrow(Id, Id),
}

pub(crate) struct StagedReader {
    pub(crate) input: String,
    steps: HashMap<Id, Step>,
    // The local function that produces the loan has two possible success
    // sites. Each hands out the same token that is in the reader slot.
    install: Option<(Id, Id)>,
    calls: HashMap<Id, String>,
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
    pub(crate) fn lends(&self) -> bool {
        self.install.is_some()
    }

    pub(super) fn step(&self, id: Id) -> Option<Step> {
        self.steps.get(&id).copied()
    }

    pub(super) fn forwards(&self, target: &Self, args: &[&Expr<'_>]) -> bool {
        args.first().is_some_and(|arg| {
            self.input == target.input
                && self.whole.contains(&arg.hir_id)
                && self.loans.contains(&arg.hir_id) == target.lends()
        })
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
            return None;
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
        for field in record.all_fields() {
            let t = field.ty(tcx, params).skip_normalization();
            if view.fields.contains_key(&field.name) {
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
        let [source, reader] = *hidden.as_slice() else {
            return None;
        };
        if source == reader || source.ty_adt_def()?.did().krate != reader.ty_adt_def()?.did().krate
        {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind
        else {
            return None;
        };
        let (output, error) = result_parts(tcx, sig.output())?;
        if types.error_needs_value(error) {
            return None;
        }
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let input = format!("BaStaged_{}", types.external_name(record.did()));
        let mut plan = StagedReader {
            input: input.clone(),
            steps: HashMap::new(),
            install: None,
            calls: HashMap::new(),
            whole: HashSet::new(),
            loans: HashSet::new(),
        };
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

            let StmtKind::Let(local) = take.kind else {
                return None;
            };
            let PatKind::TupleStruct(ref ctor, [binding], _) = local.pat.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(ctor, local.pat.hir_id) else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome) {
                return None;
            }
            let PatKind::Binding(hir::BindingMode::MUT, original, _, None) = binding.kind else {
                return None;
            };
            field(local.init?, "take", source)?;
            plan.steps.insert(guard.hir_id, Step::Cached);
            plan.steps
                .insert(take.hir_id, Step::Take(original, local.els?.hir_id));
            handles.push(original);
            let tail = block.expr?;
            let ctor = |expr: &Expr<'tcx>, lang| {
                matches!(expr.kind, E::Call(fun, [_])
                    if matches!(fun.kind, E::Path(ref path)
                        if matches!(check.qpath_res(path, fun.hir_id), Res::Def(DefKind::Ctor(..), id)
                            if tcx.is_lang_item(tcx.parent(id), lang))))
            };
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
            let E::MethodCall(_, base, [], _) = call.kind else {
                return None;
            };
            if tcx.item_name(method).as_str() != "map_err"
                || tcx.trait_of_assoc(method).is_some()
                || result_parts(tcx, check.expr_ty(call))?.0 != reader
                || loan_path_local(check, base) != Some(original)
                || check.expr_ty_adjusted(base) != source
            {
                return None;
            }
            consume = Some(call.hir_id);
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
                    && let Some(call) = question(init)
                    && let E::MethodCall(_, base, [], _) = call.kind
                    && loan_path_local(check, base) == Some(root)
                    && check.type_dependent_def_id(call.hir_id)?.is_local()
                    && matches!(result_parts(tcx, check.expr_ty(call))?.0.kind(),
                        ty::Ref(_, t, hir::Mutability::Mut) if *t == reader)
                {
                    plan.steps
                        .insert(stmt.hir_id, Step::Borrow(binding, init.hir_id));
                    plan.loans.insert(base.hir_id);
                    handles.push(binding);
                }
            }
            if handles.len() != 1 {
                return None;
            }
        }
        for site in ceded::sites(tcx, body, root) {
            if site.hir_id.owner != body.value.hir_id.owner
                || !builtin_reborrow(check.expr_adjustments(site))
            {
                return None;
            }
            if hidden_uses.contains(&site.hir_id) {
                continue;
            }
            let p = parent(tcx, site.hir_id)?;
            match p.kind {
                E::Field(_, name) if view.fields.contains_key(&name.name) => (),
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
        let mut declarations = Vec::new();
        let state = types.partial_view_type(owner).ok()?;
        declarations.push((
            input.clone(),
            format!(
                "pub struct {input} {{ state: {state}, source: Option<u64>, reader: Option<u64> }}"
            ),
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
                if site.hir_id.owner != body.value.hir_id.owner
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
                let (name, decl) =
                    dependency_call(types, body, site, call, Some(call.hir_id) == consume)?;
                declarations.push((name.clone(), decl));
                plan.calls.insert(call.hir_id, name);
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
    consuming: bool,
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
            && !consuming
        || method.krate != target.ty_adt_def()?.did().krate
        || !builtin_reborrow(check.expr_adjustments(call))
        || !tcx.visibility(method).is_public()
        || tcx.trait_of_assoc(method).is_some()
        || track_caller(tcx, method)
        || !tcx.generics_of(method).own_params.is_empty()
        || !matches!(resolved.def, ty::InstanceKind::Item(id) if id == method)
    {
        return None;
    }
    let mut name = format!("BaReader_{}", types.external_name(method));
    let params = match args {
        [] => "",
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
        _ => return None,
    };
    let result = check.expr_ty(call);
    let (payload, error) = result_parts(tcx, result).map_or((result, None), |(t, e)| (t, Some(e)));
    let mut ret = if consuming {
        "u64".into()
    } else {
        if payload.has_non_region_param()
            || types.is_partial_view(payload.peel_refs())
            || payload.is_mutable_ptr()
            || !payload.peel_refs().is_freeze(tcx, env)
        {
            return None;
        }
        types.blood(payload.peel_refs()).ok()?
    };
    if let Some(err) = error {
        if err.has_non_region_param() || types.borrowed(err) {
            return None;
        }
        ret = format!("std.Result<{ret}, {}>", types.blood(err).ok()?);
    }
    let decl =
        format!("pub service {name} {{\n    fn invoke(token: u64{params}) -> {ret} from {{}};\n}}");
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
                lines.push(format!("let {name}: u64 = match std.mem.replace(mut {owner}.source, .None) {{ .Some({token}) => {token}, .None => {missing} }}"));
                self.effects.needs.insert(service.clone());
                lines.push(format!("let baSourceLive = true\ndefer {{ if baSourceLive {{ {service}.source({name}) }} }}"));
            }
            Step::Consume(key, init) => {
                lines.push("baSourceLive = false".into());
                let name = self.local_name(key);
                let value = self.expr(self.tcx.hir_expect_expr(init))?;
                lines.push(format!("let {name}: u64 = {value}"));
                lines.push(format!("let baReaderLive = true\ndefer {{ if baReaderLive {{ {service}.reader({name}) }} }}"));
            }
            Step::Borrow(key, init) => {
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
            if plan.loans.contains(&e.hir_id) {
                return Some(Err("unproved reader producer".into()));
            }
            return Some(Ok(format!("{owner}.state")));
        }
        let service = plan.calls.get(&e.hir_id)?;
        let E::MethodCall(_, receiver, args, _) = e.kind else {
            return None;
        };
        let name = self.local_name(self.expr_local(receiver)?);
        let mut extra = String::new();
        if let [arg] = args
            && self.check.expr_ty(arg).is_ref()
        {
            extra = format!(
                ", mut {}",
                self.program.functions[&self.key].params[self.parameter_index(arg)?].0
            );
        }
        self.effects.needs.insert(service.clone());
        if result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
            self.std_results.insert(e.hir_id);
        }
        Some(Ok(format!("{service}.invoke({name}{extra})")))
    }
}
