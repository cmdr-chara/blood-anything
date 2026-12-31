//! Lazy writers own either a source or a live dependency encoder. Keep the
//! choice, installation and the visible state in Blood. A failed configuration
//! drops the new encoder. A failed write leaves the installed encoder live.
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::Types;
mod frame;
mod install;

type Id = hir::HirId;

#[derive(Default)]
pub(crate) struct StagedWriter {
    pub(crate) input: String,
    pub(crate) source: String,
    pub(crate) bound: String,
    pub(super) owned: Option<(String, String)>,
    whole: HashSet<Id>,
    uses: HashSet<Id>,
    ignored: HashSet<Id>,
    cached: Option<(Id, Id)>,
    install: Option<install::Install>,
    calls: HashMap<Id, String>,
}

fn parent(tcx: TyCtxt<'_>, id: Id) -> Option<&Expr<'_>> {
    let hir::Node::Expr(expr) = tcx.parent_hir_node(id) else {
        return None;
    };
    Some(expr)
}

fn register(types: &Types<'_>, name: &str, declaration: String) -> Option<()> {
    (types
        .witness_declarations
        .borrow_mut()
        .entry(name.into())
        .or_insert_with(|| declaration.clone())
        == &declaration)
        .then_some(())
}

fn primitive<'tcx>(
    tcx: TyCtxt<'tcx>,
    site: Id,
    owner: Ty<'tcx>,
    method: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<()> {
    let env = ty::TypingEnv::post_analysis(tcx, site.owner.def_id);
    let dep = owner.ty_adt_def()?.did();
    if dep.is_local()
        || method.krate != dep.krate
        || tcx.def_kind(method) != DefKind::AssocFn
        || !tcx.visibility(method).is_public()
        || tcx.trait_of_assoc(method).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .instantiate_identity()
            .skip_normalization()
            .ty_adt_def()?
            .did()
            != dep
        || tcx.fn_sig(method).skip_binder().safety().is_unsafe()
    {
        return None;
    }
    let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
    matches!(instance.def, ty::InstanceKind::Item(found) if found == method).then_some(())
}

fn encoding_error<'tcx>(types: &Types<'tcx>, result: Ty<'tcx>, item: Ty<'tcx>) -> Option<String> {
    let (ok, err) = result_parts(types.tcx, result)?;
    if ok != item || types.tcx.def_path_str(err.ty_adt_def()?.did()) != "gif::EncodingError" {
        return None;
    }
    types.blood(err).ok()
}

impl StagedWriter {
    pub(super) fn forwards(&self, target: &Self, args: &[&Expr<'_>]) -> bool {
        target.owned.is_none()
            && self.input == target.input
            && args.first().is_some_and(|x| self.whole.contains(&x.hir_id))
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let (owner, owned) = match *sig.inputs().first()?.kind() {
            ty::Ref(_, owner, hir::Mutability::Mut) => (owner, false),
            ty::Adt(..) => (sig.inputs()[0], true),
            _ => return None,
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
        let mut hidden = None;
        let mut source = None;
        for field in record.all_fields() {
            let t = field.ty(tcx, params).skip_normalization();
            if view.fields.contains_key(&field.name) {
                if types.option_payload(t) == Some(params.type_at(0)) && source.is_none() {
                    source = Some(field.name);
                } else if t.has_non_region_param() || types.borrowed(t) || !types.is_copy(t) {
                    return None;
                }
                continue;
            }
            let payload = types.option_payload(t)?;
            let ty::Adt(dep, args) = *payload.kind() else {
                return None;
            };
            if hidden.is_some()
                || dep.did().is_local()
                || args != params
                || !dep.is_struct()
                || tcx.def_path_str(dep.did()) != "gif::Encoder"
            {
                return None;
            }
            hidden = Some(payload);
        }
        let target = hidden?;
        let source = source?;
        let (output, error) = result_parts(tcx, sig.output())?;
        if types.error_needs_value(error) || output.has_non_region_param() || output.is_ref() {
            return None;
        }
        let PatKind::Binding(mode, root, _, None) = body.params[0].pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        if owned {
            // Only a single direct delegation can consume the wrapper.
            let E::MethodCall(_, recv, args, _) = block.expr?.kind else {
                return None;
            };
            let check = tcx.typeck_body(body.id());
            if !block.stmts.is_empty()
                || mode != hir::BindingMode::MUT
                || loan_path_local(check, recv) != Some(root)
                || !args.iter().all(|arg| {
                    loan_path_local(check, arg).is_some()
                        && builtin_reborrow(check.expr_adjustments(arg))
                })
                || !output.is_unit()
            {
                return None;
            }
        } else if mode != hir::BindingMode::NONE {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let name = format!("BaWriter_{}", types.external_name(record.did()));
        let mut plan = StagedWriter {
            source: types.blood(params.type_at(0)).ok()?,
            bound: format!("{name}Source"),
            ..Default::default()
        };
        plan.input = format!("{name}<{}>", plan.source);
        let mut handles = vec![];
        for (index, stmt) in block.stmts.iter().enumerate() {
            let StmtKind::Expr(test) = stmt.kind else {
                continue;
            };
            let E::If(cond, yes, no) = test.kind else {
                continue;
            };
            let E::Let(local) = cond.kind else { continue };
            let E::Field(base, _) = local.init.kind else {
                continue;
            };
            if loan_path_local(check, base) != Some(root)
                || types.option_payload(check.expr_ty(local.init)) != Some(target)
            {
                continue;
            }
            let PatKind::TupleStruct(ref ctor, [binding], _) = local.pat.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), some) = check.qpath_res(ctor, local.pat.hir_id) else {
                return None;
            };
            let PatKind::Binding(hir::BindingMode::REF_MUT, key, _, None) = binding.kind else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(some), crate::LangItem::OptionSome)
                || !check.expr_adjustments(local.init).is_empty()
                || plan.cached.is_some()
                || plan.install.is_some()
            {
                return None;
            }
            plan.uses.insert(base.hir_id);
            handles.push(key);
            if let Some(no) = no {
                if index != 1 {
                    return None;
                }
                let install = plan.install(
                    types,
                    body,
                    root,
                    source,
                    target,
                    key,
                    &block.stmts[0],
                    stmt,
                    yes,
                    no,
                )?;
                handles.extend([install.fresh, install.loan]);
                plan.install = Some(install);
            } else {
                plan.cached = Some((test.hir_id, key));
            }
        }
        for site in ceded::sites(tcx, body, root) {
            if site.hir_id.owner != body.value.hir_id.owner
                || ceded::captured(tcx, site.hir_id, root)
                || !builtin_reborrow(check.expr_adjustments(site))
            {
                return None;
            }
            if plan.uses.contains(&site.hir_id) {
                continue;
            }
            let call = parent(tcx, site.hir_id)?;
            match call.kind {
                E::Field(_, field)
                    if field.name != source && view.fields.contains_key(&field.name) => {}
                E::MethodCall(_, recv, _, _)
                    if plan.install.is_none()
                        && recv.hir_id == site.hir_id
                        && check.type_dependent_def_id(call.hir_id)?.is_local()
                        && matches!(check.expr_ty_adjusted(site).kind(),ty::Ref(_,ty,_) if *ty==owner) =>
                {
                    if matches!(
                        check.expr_ty_adjusted(site).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    ) {
                        plan.whole.insert(site.hir_id);
                    }
                }
                _ => return None,
            }
        }
        if handles.is_empty()
            && plan.whole.is_empty()
            && !output
                .ty_adt_def()
                .is_some_and(|d| tcx.def_path_str(d.did()) == "gif::Frame")
        {
            return None;
        }
        for binding in handles {
            for site in ceded::sites(tcx, body, binding) {
                if site.hir_id.owner != body.value.hir_id.owner
                    || ceded::captured(tcx, site.hir_id, binding)
                    || !builtin_reborrow(check.expr_adjustments(site))
                {
                    return None;
                }
                if plan.ignored.contains(&site.hir_id) {
                    continue;
                }
                let call = parent(tcx, site.hir_id)?;
                let E::MethodCall(_, recv, [arg], _) = call.kind else {
                    return None;
                };
                let id = check.type_dependent_def_id(call.hir_id)?;
                primitive(tcx, call.hir_id, target, id, check.node_args(call.hir_id))?;
                if recv.hir_id != site.hir_id
                    || track_caller(tcx, id)
                    || !matches!(check.expr_ty_adjusted(site).kind(),ty::Ref(_,ty,hir::Mutability::Mut) if *ty==target)
                    || !builtin_reborrow(check.expr_adjustments(arg))
                    || tcx.erase_and_anonymize_regions(check.expr_ty(arg))
                        != tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg))
                    || !check.expr_adjustments(call).is_empty()
                {
                    return None;
                }
                let arg_ty = check.expr_ty(arg);
                let payload = arg_ty.peel_refs();
                let dep = payload.ty_adt_def()?.did();
                if dep.krate != id.krate {
                    return None;
                }
                match tcx.item_name(id).as_str() {
                    "set_repeat" if !arg_ty.is_ref() && tcx.def_path_str(dep) == "gif::Repeat" => {}
                    "write_frame"
                        if matches!(arg_ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                            && tcx.def_path_str(dep) == "gif::Frame"
                            && matches!(arg.kind,E::AddrOf(hir::BorrowKind::Ref,hir::Mutability::Not,v) if loan_path_local(check,v).is_some()) =>
                        {}
                    _ => return None,
                }
                let err = encoding_error(types, check.expr_ty(call), tcx.types.unit)?;
                let service = format!("BaWriter_{}", types.external_name(id));
                let arg = types.blood(payload).ok()?;
                register(
                    types,
                    &service,
                    format!(
                        "pub service {service} {{\n    fn invoke(token: u64, value: {arg}) -> std.Result<(), {err}> from {{}};\n}}"
                    ),
                )?;
                plan.calls.insert(call.hir_id, service);
            }
        }
        if owned {
            let release = format!("{name}Release");
            register(
                types,
                &release,
                format!(
                    "pub service {release} {{\n    fn source(token: u64) -> ();\n    fn writer(token: u64) -> ();\n}}"
                ),
            )?;
            plan.owned = Some((ident(source), release));
        }
        let state = types.partial_view_type(owner).ok()?;
        register(
            types,
            &name,
            format!(
                "pub struct {} {{ state: {state}, writer: Option<u64> }}",
                plan.input
            ),
        )?;
        let bound = &plan.bound;
        register(
            types,
            bound,
            format!("pub trait {bound} {{\n    fn transfer(move source: Self) -> u64\n}}"),
        )?;
        Some(plan)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn drop_writer(
        &mut self,
        plan: &StagedWriter,
        local: &str,
        lines: &mut Vec<String>,
    ) {
        let Some((field, release)) = &plan.owned else {
            return;
        };
        let token = self.unique_local("baWriterEnd".into());
        let source = self.unique_local("baSourceEnd".into());
        let bound = &plan.bound;
        self.effects.needs.insert(release.clone());
        lines.push(format!("defer {{\n    match std.mem.replace(mut {local}.state.{field}, .None) {{ .Some({source}) => {release}.source({bound}.transfer(move {source})), .None => () }}\n    match {local}.writer {{ .Some({token}) => {release}.writer({token}), .None => () }}\n}}"));
    }

    pub(super) fn writer_expr(&mut self, plan: &StagedWriter, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let owner = &self.program.functions[&self.key].params[0].0;
        if let Some((id, key)) = plan.cached
            && id == e.hir_id
            && let E::If(_, yes, None) = e.kind
        {
            let name = self.local_name(key);
            return Some(self.expr(yes).map(|body| {
                format!("match {owner}.writer {{ .Some({name}) => {body}, .None => () }}")
            }));
        }
        if let E::Path(_) = e.kind
            && self.parameter_index(e) == Some(0)
        {
            if plan.whole.contains(&e.hir_id) || plan.uses.contains(&e.hir_id) {
                return Some(Err("unproved writer projection".into()));
            }
            return Some(Ok(format!("{owner}.state")));
        }
        if let Some(service) = plan.calls.get(&e.hir_id)
            && let E::MethodCall(_, recv, [arg], _) = e.kind
        {
            let name = self.local_name(self.expr_local(recv)?);
            self.effects.needs.insert(service.clone());
            self.std_results.insert(e.hir_id);
            return Some(
                self.expr(arg)
                    .map(|value| format!("{service}.invoke({name}, {value})")),
            );
        }
        if let Some(p) = &plan.install
            && e.hir_id == p.call
        {
            return Some(self.open_writer(plan, p, e));
        }
        self.gif_frame(e).or_else(|| self.repeated_bytes(e))
    }
}
