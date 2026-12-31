//! An optional dependency reader with a live identity. Only its token is
//! opaque. The adapter owns the tag, state changes and error control flow.
//! Every loan ends here or is reborrowed by a proved local helper.
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::Types;
use hir::{BindingMode, HirId as Id, Mutability};

mod buffer;
mod factory;
mod samples;

#[derive(Default)]
pub(crate) struct OptionalReader {
    pub(crate) input: String,
    helper: bool,
    factory: Option<factory::Factory>,
    whole: HashSet<Id>,
    forwarded: HashSet<Id>,
    slots: HashSet<Id>,
    methods: HashSet<Id>,
    borrowed_map: HashSet<Id>,
    updates: HashSet<Id>,
    pub(super) steps: HashMap<Id, Id>,
    conditional: HashMap<Id, Id>,
}

fn parent(tcx: TyCtxt<'_>, id: Id) -> Option<&Expr<'_>> {
    let hir::Node::Expr(expr) = tcx.parent_hir_node(id) else {
        return None;
    };
    Some(expr)
}

fn dependency(tcx: TyCtxt<'_>, id: DefId, path: &str) -> bool {
    !id.is_local() && tcx.crate_name(id.krate).as_str() == "tiff" && tcx.def_path_str(id) == path
}

pub(super) fn diagnostic(tcx: TyCtxt<'_>, id: DefId) -> bool {
    dependency(tcx, id, "tiff::ColorType") || dependency(tcx, id, "tiff::tags::SampleFormat")
}

fn reader(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    matches!(*ty.kind(), ty::Adt(def, args)
        if args.len() == 1 && args.types().next().is_some_and(|p| p.is_param(0))
            && dependency(tcx, def.did(), "tiff::decoder::Decoder"))
}

impl OptionalReader {
    pub(crate) fn factory_output(&self) -> Option<&str> {
        self.factory.as_ref().map(|plan| plan.output.as_str())
    }

    pub(super) fn forwards(&self, target: &Self, args: &[&Expr<'_>]) -> bool {
        target.factory.is_none()
            && matches!(args, [arg] if if target.helper {
                self.forwarded.contains(&arg.hir_id)
            } else {
                self.input == target.input && self.whole.contains(&arg.hir_id)
            })
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, mode) = *sig.inputs().first()?.kind() else {
            return factory::prove(types, body, sig);
        };
        let ty::Adt(record, params) = *owner.kind() else {
            return None;
        };
        if params.len() != 1
            || !params.types().next()?.is_param(0)
            || types.borrowed(sig.output())
            || sig.output().has_non_region_param()
        {
            return None;
        }
        let PatKind::Binding(BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
            return None;
        };
        let mut plan = Self::default();
        let check = tcx.typeck_body(body.id());
        let mut loans = Vec::new();
        if reader(tcx, owner) {
            if mode != Mutability::Mut || sig.inputs().len() != 1 {
                return None;
            }
            plan.input = "u64".into();
            plan.helper = true;
            loans.push(root);
        } else {
            if !record.did().is_local()
                || !record.is_struct()
                || !types.is_partial_view(owner)
                || record.has_dtor(tcx)
                || record.repr().packed()
            {
                return None;
            }
            let view = types.views.get(&record.did())?;
            let mut hidden = None;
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
                } else if hidden.replace(field.name).is_some()
                    || !reader(tcx, types.option_payload(t)?)
                {
                    return None;
                }
            }
            let hidden = hidden?;
            let some = |pat: &Pat<'tcx>| {
                let PatKind::TupleStruct(ref ctor, [binding], _) = pat.kind else {
                    return None;
                };
                let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(ctor, pat.hir_id) else {
                    return None;
                };
                let PatKind::Binding(BindingMode::NONE, key, _, None) = binding.kind else {
                    return None;
                };
                (tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionSome)
                    && reader(tcx, check.node_type(key).peel_refs()))
                .then_some(key)
            };
            for site in ceded::sites(tcx, body, root) {
                if ceded::captured(tcx, site.hir_id, root)
                    || site.hir_id.owner != body.value.hir_id.owner
                    || !builtin_reborrow(check.expr_adjustments(site))
                {
                    return None;
                }
                let field = parent(tcx, site.hir_id)?;
                match field.kind {
                    E::MethodCall(_, base, [], _)
                        if base.hir_id == site.hir_id
                            && check.type_dependent_def_id(field.hir_id)?.is_local() =>
                    {
                        plan.whole.insert(site.hir_id);
                        continue;
                    }
                    // A regular local method receives the visible view. The
                    // call verifier still requires a proof to reborrow a token.
                    E::MethodCall(_, base, _, _)
                        if base.hir_id == site.hir_id
                            && check.type_dependent_def_id(field.hir_id)?.is_local() =>
                    {
                        continue;
                    }
                    E::Field(_, name) if name.name == hidden => (),
                    E::Field(_, name) if view.fields.contains_key(&name.name) => continue,
                    _ => return None,
                }
                plan.slots.insert(field.hir_id);
                if !builtin_reborrow(check.expr_adjustments(field)) {
                    return None;
                }
                let op = parent(tcx, field.hir_id)?;
                match op.kind {
                    E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, _) => {
                        match tcx.parent_hir_node(op.hir_id) {
                            hir::Node::LetStmt(local)
                                if local.els.is_some() && local.init?.hir_id == op.hir_id =>
                            {
                                let key = some(local.pat)?;
                                plan.steps.insert(local.hir_id, key);
                                loans.push(key);
                            }
                            hir::Node::Expr(cond) if let E::Let(local) = cond.kind => {
                                let key = some(local.pat)?;
                                let branch = parent(tcx, cond.hir_id)?;
                                if !matches!(branch.kind, E::If(c, _, _) if c.hir_id == cond.hir_id)
                                {
                                    return None;
                                }
                                plan.conditional.insert(branch.hir_id, key);
                                loans.push(key);
                            }
                            _ => return None,
                        }
                    }
                    E::MethodCall(_, _, [], _)
                        if types.is_option_method(check.type_dependent_def_id(op.hir_id)?) =>
                    {
                        match tcx
                            .item_name(check.type_dependent_def_id(op.hir_id)?)
                            .as_str()
                        {
                            "is_none" | "is_some" => (),
                            "take" => {
                                let unwrap = parent(tcx, op.hir_id)?;
                                let id = check.type_dependent_def_id(unwrap.hir_id)?;
                                if !types.is_option_method(id)
                                    || tcx.item_name(id).as_str() != "unwrap"
                                {
                                    return None;
                                }
                                let replace = parent(tcx, unwrap.hir_id)?;
                                let E::MethodCall(_, base, [arg], _) = replace.kind else {
                                    return None;
                                };
                                if base.hir_id != unwrap.hir_id
                                    || !matches!(arg.kind, E::Path(_))
                                    || check.expr_ty(unwrap) != check.expr_ty(replace)
                                    || !check.expr_adjustments(unwrap).is_empty()
                                {
                                    return None;
                                }
                                let insert = parent(tcx, replace.hir_id)?;
                                let E::Call(fun, [_]) = insert.kind else {
                                    return None;
                                };
                                let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else {
                                    return None;
                                };
                                let E::Assign(dest, _, _) = parent(tcx, insert.hir_id)?.kind else {
                                    return None;
                                };
                                let E::Field(b, n) = dest.kind else {
                                    return None;
                                };
                                if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
                                    || n.name != hidden
                                    || loan_path_local(check, b)? != root
                                {
                                    return None;
                                }
                                plan.updates.insert(replace.hir_id);
                            }
                            "as_ref" => {
                                let map = parent(tcx, op.hir_id)?;
                                let E::MethodCall(_, base, [arg], _) = map.kind else {
                                    return None;
                                };
                                let id = check.type_dependent_def_id(map.hir_id)?;
                                let E::Closure(closure) = arg.kind else {
                                    return None;
                                };
                                if base.hir_id != op.hir_id
                                    || !types.is_option_method(id)
                                    || tcx.item_name(id).as_str() != "and_then"
                                    || !tcx.closure_captures(closure.def_id).is_empty()
                                {
                                    return None;
                                }
                                let sub = tcx.hir_body(closure.body);
                                let [param] = sub.params else { return None };
                                let PatKind::Binding(BindingMode::NONE, key, _, None) =
                                    param.pat.kind
                                else {
                                    return None;
                                };
                                plan.borrowed_map.insert(map.hir_id);
                                loans.push(key);
                            }
                            _ => return None,
                        }
                    }
                    E::Assign(dest, src, _)
                        if dest.hir_id == field.hir_id
                            && matches!(src.kind, E::Call(_, [arg]) if matches!(arg.kind, E::MethodCall(..))) =>
                    {
                        ()
                    }
                    _ => return None,
                }
            }
            for slot in &plan.slots {
                if let E::Assign(_, src, _) = parent(tcx, *slot)?.kind
                    && !matches!(src.kind, E::Call(_, [arg]) if plan.updates.contains(&arg.hir_id))
                {
                    return None;
                }
            }
            if plan.slots.is_empty() && plan.whole.is_empty() {
                return None;
            }
            let state = types.partial_view_type(owner).ok()?;
            plan.input = format!("BaOptional_{}", types.external_name(record.did()));
            let decl = format!(
                "pub struct {} {{ state: {state}, reader: Option<u64> }}",
                plan.input
            );
            if *types
                .witness_declarations
                .borrow_mut()
                .entry(plan.input.clone())
                .or_insert_with(|| decl.clone())
                != decl
            {
                return None;
            }
        }
        for loan in loans {
            for site in ceded::sites(tcx, body, loan) {
                if ceded::captured(tcx, site.hir_id, loan)
                    || site.hir_id.owner != body.value.hir_id.owner
                    || !builtin_reborrow(check.expr_adjustments(site))
                    || !matches!(*check.expr_ty_adjusted(site).kind(), ty::Ref(_, t, _) if reader(tcx, t))
                {
                    return None;
                }
                let op = parent(tcx, site.hir_id)?;
                match op.kind {
                    E::MethodCall(_, base, _, _) if base.hir_id == site.hir_id => {
                        plan.methods.insert(op.hir_id);
                    }
                    E::Call(fun, [_])
                        if matches!(*check.expr_ty(fun).kind(), ty::FnDef(id, _) if id.is_local())
                            && matches!(
                                *check.expr_ty_adjusted(site).kind(),
                                ty::Ref(_, _, Mutability::Mut)
                            ) =>
                    {
                        plan.forwarded.insert(site.hir_id);
                    }
                    _ => return None,
                }
            }
        }
        Some(plan)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // In a nested error match Blood treats the successful binding as
    // borrowed. Detach the tag data only for an immediate value conversion,
    // where no caller can observe its storage identity or allocation.
    pub(super) fn snapshot_reader_tag(&self, head: &Expr<'tcx>, arm: &hir::Arm<'tcx>) -> bool {
        if !self.program.functions[&self.key]
            .optional_reader
            .as_ref()
            .is_some_and(|plan| plan.methods.contains(&head.hir_id))
        {
            return false;
        }
        let PatKind::TupleStruct(ref path, [item], _) = arm.pat.kind else {
            return false;
        };
        let PatKind::Binding(BindingMode::NONE, key, _, None) = item.kind else {
            return false;
        };
        let Some(matched) = parent(self.tcx, head.hir_id) else {
            return false;
        };
        let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(matched.hir_id) else {
            return false;
        };
        let PatKind::Binding(BindingMode::NONE, result, _, None) = local.pat.kind else {
            return false;
        };
        let function = self.tcx.hir_body_owned_by(self.id.expect_local());
        let uses = ceded::sites(self.tcx, function, result);
        let [tag] = uses.as_slice() else {
            return false;
        };
        let Some(call) = parent(self.tcx, tag.hir_id) else {
            return false;
        };
        if ceded::captured(self.tcx, tag.hir_id, result) {
            return false;
        }
        let ty = self.check.expr_ty(tag);
        arm.guard.is_none()
            && local.els.is_none()
            && self.expr_local(arm.body) == Some(key)
            && ty
                .ty_adt_def()
                .is_some_and(|def| dependency(self.tcx, def.did(), "tiff::decoder::ifd::Value"))
            && matches!(call.kind,E::MethodCall(_,recv,[],_) if recv.hir_id==tag.hir_id)
            && self
                .check
                .type_dependent_def_id(call.hir_id)
                .is_some_and(|id| {
                    !id.is_local() && self.tcx.item_name(id).as_str() == "into_u8_vec"
                })
            && matches!(self.check.qpath_res(path,arm.pat.hir_id),Res::Def(DefKind::Ctor(..),id)
                if self.tcx.is_lang_item(self.tcx.parent(id),crate::LangItem::ResultOk))
            && self.check.expr_adjustments(arm.body).is_empty()
            && self.pattern_moves_value(item)
    }

    // Constructor-only paths ending in a wildcard test discriminants without
    // extracting, cloning or borrowing any field of the dependency error.
    pub(super) fn reader_error_pattern(&self, head: &Expr<'tcx>, p: &Pat<'tcx>) -> bool {
        if !self.program.functions[&self.key]
            .optional_reader
            .as_ref()
            .is_some_and(|plan| plan.methods.contains(&head.hir_id))
            || !self.program.types.io_error_enum(self.check.pat_ty(p))
        {
            return false;
        }
        let mut current = p;
        while let PatKind::TupleStruct(ref path, [next], rest) = current.kind {
            let Some(def) = self.check.pat_ty(current).ty_adt_def() else {
                return false;
            };
            if rest.as_opt_usize().is_some()
                || !def.is_enum()
                || def.has_dtor(self.tcx)
                || !matches!(self.check.qpath_res(path,current.hir_id),Res::Def(DefKind::Ctor(..),id)
                  if self.tcx.parent(self.tcx.parent(id)) == def.did())
            {
                return false;
            }
            current = next;
        }
        matches!(current.kind, PatKind::Wild)
    }

    pub(super) fn optional_reader_expr(
        &mut self,
        plan: &OptionalReader,
        e: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let f = &self.program.functions[&self.key];
        let owner = &f.params[0].0;
        if let Some(factory) = &plan.factory
            && let Some(code) = factory.expr(self, e)
        {
            return Some(code);
        }
        if !plan.helper
            && plan.factory.is_none()
            && matches!(e.kind, E::Path(_))
            && self.parameter_index(e) == Some(0)
        {
            return Some(Ok(format!("{owner}.state")));
        }
        if let Some(code) = self.reader_sample_bytes(e) {
            return Some(code);
        }
        if plan.slots.contains(&e.hir_id) {
            return Some(Ok(format!("{owner}.reader")));
        }
        if let E::Assign(dest, src, _) = e.kind
            && plan.slots.contains(&dest.hir_id)
            && let E::Call(_, [value]) = src.kind
            && plan.updates.contains(&value.hir_id)
        {
            let new = self.unique_local("baUpdatedReader".into());
            return Some(self.expr(value).map(|call| {
                block(&[
                    format!("let {new} = {call}"),
                    format!("{owner}.reader = .Some({new})"),
                ])
            }));
        }
        if let Some(&key) = plan.conditional.get(&e.hir_id)
            && let E::If(_, yes, no) = e.kind
        {
            return Some((|| {
                let name = self.local_name(key);
                let yes = self.expr(yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {owner}.reader {{ .Some({name}) => {yes}, .None => {no} }}"
                ))
            })());
        }
        if plan.forwarded.contains(&e.hir_id) {
            return Some(Err("reader requires a proved helper".into()));
        }
        if let E::Call(fun, []) = e.kind
            && let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_diagnostic_item(sym::default_fn, id)
            && let Some(def) = self.check.expr_ty(e).ty_adt_def()
            && dependency(self.tcx, def.did(), "tiff::decoder::Limits")
        {
            let target = ty::Instance::try_resolve(
                self.tcx,
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                id,
                args.skip_binder(),
            )
            .ok()??;
            if !matches!(target.def, ty::InstanceKind::Item(imp) if imp.krate == def.did().krate
                && !track_caller(self.tcx, imp))
            {
                return None;
            }
            let name = self.program.types.external_name(def.did());
            let service = format!("BaReader_{name}_default");
            let decl =
                format!("pub service {service} {{\n    fn invoke() -> {name} from {{}};\n}}");
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert(service.clone(), decl);
            self.effects.needs.insert(service.clone());
            return Some(Ok(format!("{service}.invoke()")));
        }
        if let E::MethodCall(_, receiver, args, _) = e.kind {
            if args.is_empty()
                && matches!(receiver.kind, E::MethodCall(..))
                && let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                && self.inherent_slice_method(id, &["len"])
                && let E::MethodCall(_, loan, [], _) = receiver.kind
                && let Some(bytes) = self.tiff_snapshot(loan, receiver)
            {
                return Some(bytes.map(|data| format!("{data}.len()")));
            }
            if plan.borrowed_map.contains(&e.hir_id) {
                return Some((|| {
                    let token = self.unique_local("baReaderToken".into());
                    let mut setup = vec![];
                    let body = self.closure(&args[0], &[&token], &mut setup)?;
                    let ty = self.ty(self.check.expr_ty(e))?;
                    setup.push(format!(
                        "match {owner}.reader {{ .Some({token}) => {body}, .None => {ty}.None }}"
                    ));
                    Ok(block(&setup))
                })());
            }
            if args.is_empty()
                && let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                && self.program.types.is_option_method(id)
                && self.tcx.item_name(id).as_str() == "transpose"
            {
                return Some(self.transpose_owned_result(e, receiver));
            }
            let consuming = plan.updates.contains(&e.hir_id);
            let value = self.check.expr_ty(receiver);
            if !plan.methods.contains(&e.hir_id)
                && !consuming
                && !value
                    .ty_adt_def()
                    .is_some_and(|def| dependency(self.tcx, def.did(), "tiff::decoder::ifd::Value"))
            {
                return None;
            }
            return Some(self.optional_dependency(e, receiver, args, consuming));
        }
        None
    }

    // Preserve None, move a success into Some, and propagate the original
    // error once. All three are values until the outer map_err runs.
    fn transpose_owned_result(&mut self, e: &'tcx Expr<'tcx>, source: &'tcx Expr<'tcx>) -> Code {
        let input = self.check.expr_ty(source);
        let output = self.check.expr_ty(e);
        if self.program.types.borrowed(input)
            || !self.check.expr_adjustments(source).is_empty()
            || !matches!(source.kind, E::MethodCall(..))
            || self
                .program
                .types
                .option_payload(input)
                .and_then(|r| result_parts(self.tcx, r))
                .is_none()
        {
            return Err("unproved transpose".into());
        }
        let E::MethodCall(_, original, [arg], _) = source.kind else {
            return Err("unproved transpose input".into());
        };
        let Some(method) = self.check.type_dependent_def_id(source.hir_id) else {
            return Err("transpose method".into());
        };
        let E::Closure(closure) = arg.kind else {
            return Err("transpose closure".into());
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return Err("transpose parameter".into());
        };
        let E::MethodCall(_, value, [], _) = body.value.kind else {
            return Err("transpose conversion".into());
        };
        if !self.program.types.is_option_method(method)
            || self.tcx.item_name(method).as_str() != "map"
            || !self.tcx.closure_captures(closure.def_id).is_empty()
            || !matches!(param.pat.kind, PatKind::Binding(BindingMode::NONE, key, _, None) if self.expr_local(value) == Some(key))
            || !self
                .check
                .expr_ty(value)
                .ty_adt_def()
                .is_some_and(|d| dependency(self.tcx, d.did(), "tiff::decoder::ifd::Value"))
            || !self.check.expr_adjustments(original).is_empty()
        {
            return Err("unproved transpose conversion".into());
        }
        let base = self.expr(original)?;
        let item = self.local_name(param.pat.hir_id);
        let converted = self.expr(body.value)?;
        let ty = self.ty(output)?;
        let v = self.unique_local("baTransposed".into());
        let ok = self.unique_local("baTransposedValue".into());
        let err = self.unique_local("baTransposedError".into());
        self.std_results.insert(e.hir_id);
        Ok(block(&[
            format!("let {v} = {base}"),
            format!(
                "match move {v} {{ .None => {ty}.Ok(.None), .Some({item}) => match {converted} {{ .Ok({ok}) => {ty}.Ok(.Some(move {ok})), .Err({err}) => {ty}.Err(move {err}) }} }}"
            ),
        ]))
    }

    // Only public inherent primitives on the dependency object can be
    // provided. In particular a trait extension or a local method is never
    // a substitute. The provider consumes a token only for a replacement.
    fn optional_dependency(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        consuming: bool,
    ) -> Code {
        let tcx = self.tcx;
        let method = self
            .check
            .type_dependent_def_id(e.hir_id)
            .ok_or("reader method")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let target = self.check.expr_ty(receiver).peel_refs();
        let def = target.ty_adt_def().ok_or("reader type")?;
        let implementation = tcx.impl_of_assoc(method).ok_or("reader implementation")?;
        let resolved = ty::Instance::try_resolve(tcx, env, method, self.check.node_args(e.hir_id))
            .ok()
            .flatten();
        if method.krate != def.did().krate
            || tcx.trait_of_assoc(method).is_some()
            || !tcx.visibility(method).is_public()
            || track_caller(tcx, method)
            || !tcx.generics_of(method).own_params.is_empty()
            || !matches!(resolved.map(|i| i.def), Some(ty::InstanceKind::Item(id)) if id == method)
            || tcx
                .type_of(implementation)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                != Some(def)
            || !builtin_reborrow(self.check.expr_adjustments(receiver))
            || !builtin_reborrow(self.check.expr_adjustments(e))
            || tcx
                .fn_sig(method)
                .skip_binder()
                .skip_binder()
                .safety()
                .is_unsafe()
        {
            return Err("unproved reader primitive".into());
        }
        let permitted = match tcx.item_name(method).as_str() {
            "with_limits" => consuming && args.len() == 1,
            "dimensions" | "colortype" | "image_buffer_layout" | "next_image" | "more_images" => {
                !consuming && args.is_empty() && reader(tcx, target)
            }
            "read_image_to_buffer" | "get_tag" | "get_tag_u8_vec" | "find_tag" => {
                !consuming && args.len() == 1 && reader(tcx, target)
            }
            "into_u16" | "into_u16_vec" | "into_u8_vec" => {
                !consuming
                    && args.is_empty()
                    && dependency(tcx, def.did(), "tiff::decoder::ifd::Value")
            }
            _ => false,
        };
        if !permitted {
            return Err("unsupported reader operation".into());
        }
        let service = format!("BaReader_{}", self.program.types.external_name(method));
        let mut params = vec![];
        let mut inputs = vec![];
        if reader(tcx, target) {
            params.push("token: u64".to_string());
            if consuming {
                let owner = &self.program.functions[&self.key].params[0].0;
                let token = self.unique_local("baTakenReader".into());
                inputs.push(format!("match std.mem.replace(mut {owner}.reader, .None) {{ .Some({token}) => {token}, .None => {{ assert false }} }}"));
            } else {
                inputs.push(self.expr(receiver)?);
            }
        } else {
            if !self.check.expr_adjustments(receiver).is_empty() || !args.is_empty() {
                return Err("unproved dependency value".into());
            }
            params.push(format!("move value: {}", self.ty(target)?));
            inputs.push(format!("move {}", self.expr(receiver)?));
        }
        for (i, arg) in args.iter().enumerate() {
            let t = self.check.expr_ty(arg);
            if tcx.item_name(method).as_str() == "read_image_to_buffer" {
                // The live read writes the visible buffer even on failure.
                // This disjoint field must be passed as a place, never copied.
                let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, field) = arg.kind else {
                    return Err("buffer requires an exclusive field".into());
                };
                let buffer = self.check.expr_ty(field);
                if !matches!(field.kind,E::Field(base,_) if self.parameter_index(base)==Some(0)
                    && builtin_reborrow(self.check.expr_adjustments(base)))
                    || !matches!(t.kind(),ty::Ref(_,inner,Mutability::Mut) if *inner == buffer)
                    || !buffer.ty_adt_def().is_some_and(|d| {
                        d.did().krate == def.did().krate
                            && dependency(tcx, d.did(), "tiff::decoder::DecodingResult")
                    })
                    || self.program.types.is_partial_view(buffer)
                    || !self.check.expr_adjustments(field).is_empty()
                    || !builtin_reborrow(self.check.expr_adjustments(arg))
                {
                    return Err("unproved reader buffer".into());
                }
                params.push(format!("mut arg{i}: {}", self.ty(buffer)?));
                inputs.push(format!("mut {}", self.expr(field)?));
                continue;
            }
            if t.has_non_region_param()
                || self.program.types.borrowed(t)
                || !self.check.expr_adjustments(arg).is_empty()
                || !t
                    .ty_adt_def()
                    .is_some_and(|a| a.did().krate == def.did().krate)
                || self.program.types.is_partial_view(t)
            {
                return Err("unproved reader argument".into());
            }
            let mode = if self.program.types.is_copy(t) {
                ""
            } else {
                "move "
            };
            params.push(format!("{mode}arg{i}: {}", self.ty(t)?));
            inputs.push(format!("{mode}{}", self.expr(arg)?));
        }
        let output = self.check.expr_ty(e);
        let ret = if consuming {
            "u64".to_owned()
        } else {
            if output.has_non_region_param()
                || self.program.types.borrowed(output)
                || self.program.types.is_partial_view(output)
                || !output.is_freeze(tcx, env)
            {
                return Err("borrowed reader output".into());
            }
            self.ty(output)?
        };
        let decl = format!(
            "pub service {service} {{\n    fn invoke({}) -> {ret} from {{}};\n}}",
            params.join(", ")
        );
        if *self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != decl
        {
            return Err("reader service collision".into());
        }
        self.effects.needs.insert(service.clone());
        if result_parts(tcx, output).is_some() {
            self.std_results.insert(e.hir_id);
        }
        Ok(format!("{service}.invoke({})", inputs.join(", ")))
    }
}
