//! Preserve an exclusive dependency field across a fallible call that also
//! lends a shared record. The exclusive loan stays in the receiver. Only
//! the scalar fields of the shared record can be observed by a consumer.
mod builder;
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::Types;
use hir::intravisit::Visitor;
use hir::{BindingMode, HirId, Mutability};

pub(crate) struct SplitLoan {
    builder: Option<builder::Builder>,
    pub input: String,
    pub bound: String,
    pub output: Option<String>,
    target: DefId,
    place: String,
    root: HirId,
    returned: Option<HirId>,
    producers: HashSet<DefId>,
    exclusive: HashSet<HirId>,
    sites: HashSet<HirId>,
    unpacked: HashSet<HirId>,
}

fn local(pat: &Pat<'_>) -> Option<HirId> {
    match pat.kind {
        PatKind::Binding(BindingMode::NONE, id, _, None) => Some(id),
        _ => None,
    }
}

// Prove the only successful return to be Ok((&mut self.field, shared)).
// A local alias, user-defined deref or conditional return would need a
// separate proof of where to apply the next mutation.
fn producer<'tcx>(types: &Types<'tcx>, id: DefId, target: Ty<'tcx>) -> Option<(HirId, String)> {
    let tcx = types.tcx;
    if tcx.def_kind(id) != DefKind::AssocFn || tcx.generics_of(id).count() != 1 {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let [param] = body.params else { return None };
    let root = local(param.pat)?;
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let E::Call(ok, [pair]) = block.expr?.kind else {
        return None;
    };
    let ty::FnDef(ctor, _) = *check.expr_ty(ok).kind() else {
        return None;
    };
    let E::Tup([first, shared]) = pair.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, place) = first.kind else {
        return None;
    };
    let E::Field(base, _) = place.kind else {
        return None;
    };
    let ty::Ref(_, payload, Mutability::Not) = *check.expr_ty(shared).kind() else {
        return None;
    };
    let StmtKind::Let(last) = block.stmts.last()?.kind else {
        return None;
    };
    let record = payload.ty_adt_def()?;
    if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::ResultOk)
        || loan_path_local(check, base)? != root
        || !builtin_reborrow(check.expr_adjustments(base))
        || check.expr_ty(place) != target
        || loan_path_local(check, shared)? != local(last.pat)?
        || !record.did().is_local()
        || !record.is_struct()
        || record.has_dtor(tcx)
        || types.is_partial_view(payload)
        || types.borrowed(payload)
        || !types.cloneable_data(payload)
        || !payload.is_freeze(tcx, ty::TypingEnv::post_analysis(tcx, id))
        || ![place, pair, first, shared]
            .iter()
            .all(|expr| builtin_reborrow(check.expr_adjustments(expr)))
    {
        return None;
    }
    Some((pair.hir_id, types.blood(payload).ok()?))
}

struct Uses<'a, 'tcx> {
    plan: &'a mut SplitLoan,
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    shared: HashSet<HirId>,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let E::Match(head, _, MatchSource::TryDesugar(_)) = expr.kind
            && let E::Call(_, [operand]) = head.kind
        {
            self.visit_expr(operand);
            return;
        }
        if let Some(id) = loan_path_local(self.check, expr)
            && (self.plan.root == id
                || self.plan.exclusive.contains(&id)
                || self.shared.contains(&id))
        {
            let hir::Node::Expr(parent) = self.tcx.parent_hir_node(expr.hir_id) else {
                self.invalid = true;
                return;
            };
            let valid = match parent.kind {
                E::Field(..) if id == self.plan.root => true,
                E::Field(..) if self.shared.contains(&id) => {
                    let ty = self.check.expr_ty(parent);
                    self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, expr.hir_id.owner.def_id),
                        ty,
                    ) && !ty.is_ref()
                }
                E::MethodCall(_, receiver, [], _)
                    if id == self.plan.root && receiver.hir_id == expr.hir_id =>
                {
                    self.plan.sites.insert(expr.hir_id);
                    true
                }
                E::MethodCall(_, receiver, _, _) if self.plan.exclusive.contains(&id) => {
                    receiver.hir_id == expr.hir_id
                }
                _ => false,
            };
            self.invalid |= !valid || !builtin_reborrow(self.check.expr_adjustments(expr));
        }
        if let E::Closure(closure) = expr.kind {
            self.invalid |= !self.tcx.closure_captures(closure.def_id).is_empty();
        }
        self.invalid |= matches!(expr.kind, E::Ret(_)) && self.plan.output.is_some();
        intravisit::walk_expr(self, expr);
    }
}

impl SplitLoan {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        id: DefId,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let (owner, result, building) = match *sig.inputs().first()?.kind() {
            ty::Ref(_, owner, Mutability::Mut) => {
                (owner, result_parts(tcx, sig.output())?.0, false)
            }
            ty::Param(p) if p.index == 0 => (sig.output(), sig.output(), true),
            _ => return None,
        };
        let ty::Adt(record, params) = *owner.kind() else {
            return None;
        };
        let view = types.views.get(&record.did())?;
        let root = local(body.params.first()?.pat)?;
        if !record.is_struct()
            || !record.did().is_local()
            || record.has_dtor(tcx)
            || record.repr().packed()
            || !types.is_partial_view(owner)
            || params.len() != 1
            || !params[0].as_type()?.is_param(0)
            || sig
                .inputs()
                .iter()
                .skip(1)
                .any(|ty| ty.has_non_region_param())
        {
            return None;
        }
        let mut target = None;
        let mut fields = Vec::new();
        for field in &record.non_enum_variant().fields {
            let ty = field.ty(tcx, params).skip_normalization();
            let name = ident(field.name);
            if let ty::Adt(def, args) = *ty.kind()
                && !def.did().is_local()
                && args == params
                && !view.fields.contains_key(&field.name)
                && target.is_none()
            {
                target = Some((ty, def.did(), name.clone()));
                fields.push(format!("{name}: T"));
            } else if !ty.has_non_region_param()
                && !types.borrowed(ty)
                && !types.is_partial_view(ty)
            {
                fields.push(format!("{name}: {}", types.blood(ty).ok()?));
            } else {
                return None;
            }
        }
        let (target_ty, target, place) = target?;
        let producers: HashMap<_, _> = tcx
            .inherent_impls(record.did())
            .iter()
            .flat_map(|&imp| tcx.associated_items(imp).in_definition_order())
            .filter_map(|item| Some((item.def_id, producer(types, item.def_id, target_ty)?)))
            .collect();
        if producers.is_empty() {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let mut shared = HashSet::new();
        let mut exclusive = HashSet::new();
        let mut unpacked = HashSet::new();
        for stmt in block.stmts {
            if let StmtKind::Let(local_stmt) = stmt.kind
                && let PatKind::Tuple([left, right], dots) = local_stmt.pat.kind
                && dots.as_opt_usize().is_none()
                && local_stmt.els.is_none()
                && let Some(init) = local_stmt.init
                && let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind
                && let E::Call(_, [operand]) = head.kind
                && let E::MethodCall(_, receiver, [], _) = operand.kind
                && loan_path_local(check, receiver) == Some(root)
                && producers.contains_key(&check.type_dependent_def_id(operand.hir_id)?)
            {
                unpacked.insert(receiver.hir_id);
                if !matches!(left.kind, PatKind::Wild) {
                    exclusive.insert(local(left)?);
                }
                if !matches!(right.kind, PatKind::Wild) {
                    shared.insert(local(right)?);
                }
            }
        }
        let owner_name = format!("BaSplit_{}", types.external_name(record.did()));
        let bound = format!("BaField_{}", types.external_name(target));
        let mut plan = Self {
            builder: None,
            input: format!("{owner_name}<{}>", types.blood(params.type_at(0)).ok()?),
            bound,
            target,
            place,
            root,
            exclusive,
            unpacked,
            output: producers.get(&id).map(|p| p.1.clone()),
            returned: producers.get(&id).map(|p| p.0),
            producers: producers.into_keys().collect(),
            sites: HashSet::new(),
        };
        if building {
            let builder = builder::Builder::prove(types, body, owner, target_ty, &plan.place)?;
            plan.output = Some(plan.input.clone());
            plan.input = types.blood(params.type_at(0)).ok()?;
            plan.bound = builder.bound.clone();
            plan.builder = Some(builder);
        } else {
            if plan.output.is_none() && (types.borrowed(result) || result.has_non_region_param()) {
                return None;
            }
            let mut uses = Uses {
                plan: &mut plan,
                tcx,
                check,
                shared,
                invalid: false,
            };
            uses.visit_expr(body.value);
            if uses.invalid || (plan.sites.is_empty() && plan.output.is_none()) {
                return None;
            }
        }
        let decl = format!("pub struct {owner_name}<T> {{ {} }}", fields.join(", "));
        let mut declarations = types.witness_declarations.borrow_mut();
        if declarations
            .entry(owner_name)
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return None;
        }
        declarations
            .entry(plan.bound.clone())
            .or_insert_with(|| format!("pub trait {} {{\n}}", plan.bound));
        Some(plan)
    }

    pub(crate) fn builds(&self) -> bool {
        self.builder.is_some()
    }

    pub(super) fn forwards(&self, callee: &Self, args: &[&Expr<'_>]) -> bool {
        if let Some(target) = &callee.builder {
            return self.output == callee.output
                && self
                    .builder
                    .as_ref()
                    .is_some_and(|b| b.forwards(target, args));
        }
        self.input == callee.input
            && args.len() == 1
            && self.sites.contains(&args[0].hir_id)
            && (callee.output.is_none() || self.unpacked.contains(&args[0].hir_id))
    }

    pub(super) fn returned(&self, id: HirId) -> bool {
        self.returned == Some(id)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn split_binding(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(plan) = &self.program.functions[&self.key].split_loan else {
            return Ok(false);
        };
        let PatKind::Tuple([left, right], dots) = pat.kind else {
            return Ok(false);
        };
        let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind else {
            return Ok(false);
        };
        let E::Call(_, [call]) = head.kind else {
            return Ok(false);
        };
        let Some(method) = self.check.type_dependent_def_id(call.hir_id) else {
            return Ok(false);
        };
        if !plan.producers.contains(&method) || dots.as_opt_usize().is_some() {
            return Ok(false);
        }
        let Some(loan) = self
            .program
            .functions
            .get(&Key::original(method))
            .and_then(|f| f.split_loan.as_ref())
        else {
            return Err("unavailable split lender".into());
        };
        if !matches!(left.kind, PatKind::Wild)
            && !local(left).is_some_and(|id| plan.exclusive.contains(&id))
        {
            return Err("indirect split binding".into());
        }
        let prefix = match right.kind {
            PatKind::Wild => String::new(),
            PatKind::Binding(BindingMode::NONE, id, _, None) => format!(
                "let {}: {} = ",
                self.local_name(id),
                loan.output.as_ref().ok_or("split payload")?
            ),
            _ => return Err("split payload binding".into()),
        };
        lines.push(format!("{prefix}{}", self.expr(init)?));
        Ok(true)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn on_split_field(&self, plan: &SplitLoan, receiver: &Expr<'tcx>) -> bool {
        match receiver.kind {
            E::Field(base, field) => {
                ident(field) == plan.place
                    && self.expr_local(base) == Some(plan.root)
                    && builtin_reborrow(self.check.expr_adjustments(base))
            }
            E::Path(_) => self
                .expr_local(receiver)
                .is_some_and(|id| plan.exclusive.contains(&id)),
            _ => false,
        }
    }

    fn split_method(&self, call: &Expr<'tcx>, owner: DefId) -> Option<String> {
        let id = self.check.type_dependent_def_id(call.hir_id)?;
        let tcx = self.tcx;
        let imp = tcx.impl_of_assoc(id)?;
        let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
        (!id.is_local()
            && tcx.visibility(id).is_public()
            && id.krate == owner.krate
            && tcx.trait_of_assoc(id).is_none()
            && ty.ty_adt_def()?.did() == owner
            && !track_caller(tcx, id)
            && tcx.generics_of(id).own_params.is_empty()
            && !tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_normalization()
                .skip_binder()
                .safety()
                .is_unsafe())
        .then(|| ident(tcx.item_name(id)))
    }

    pub(super) fn split_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let f = &self.program.functions[&self.key];
        let Some(plan) = &f.split_loan else {
            return Ok(None);
        };
        let types = &self.program.types;
        let mut call = e;
        let mut base = receiver;
        let output = self.check.expr_ty(e);
        let mut cloned = false;
        if args.is_empty()
            && let E::MethodCall(_, inner, [], _) = receiver.kind
            && self.on_split_field(plan, inner)
            && let Some(id) = self.check.type_dependent_def_id(e.hir_id)
            && types.is_option_method(id)
            && self.tcx.item_name(id).as_str() == "cloned"
            && let Some(vec) = types.option_payload(output)
            && types.vec_element(vec) == Some(self.tcx.types.u8)
            && matches!(types.option_payload(self.check.expr_ty(receiver)).map(|t| t.kind()),
                Some(ty::Ref(_, t, Mutability::Not)) if *t == vec)
        {
            call = receiver;
            base = inner;
            cloned = true;
        }
        if !self.on_split_field(plan, base) {
            return Ok(None);
        }
        let mut name = self
            .split_method(call, plan.target)
            .ok_or("unproven split field operation")?;
        let ty::Ref(_, target, mode) = *self.check.expr_ty_adjusted(base).kind() else {
            return Err("consumed split field".into());
        };
        if !builtin_reborrow(self.check.expr_adjustments(base))
            || !target
                .ty_adt_def()
                .is_some_and(|def| def.did() == plan.target)
        {
            return Err("adjusted split field".into());
        }
        let mut prefix = Vec::new();
        let mut param = String::new();
        let mut arg = String::new();
        match args {
            [] => (),
            [buf]
                if let ty::Ref(_, slice, Mutability::Mut) = *self.check.expr_ty(buf).kind()
                    && matches!(slice.kind(), ty::Slice(item) if *item == self.tcx.types.u8)
                    && builtin_reborrow(self.check.expr_adjustments(buf))
                    && self.expr_local(buf).is_some() =>
            {
                param = ", mut data: [u8]".into();
                arg = format!(", mut {}", self.expr(buf)?);
            }
            // target.set({ <local code>; target.get().with(value) }).
            // Preserve all local statements and the value. Only the three
            // consecutive foreign operations belong to the implementation.
            [block]
                if let E::Block(b, None) = block.kind
                    && let Some(set) = b.expr
                    && let E::MethodCall(_, get, [value], _) = set.kind
                    && let E::MethodCall(_, second, [], _) = get.kind
                    && self.on_split_field(plan, second)
                    && builtin_reborrow(self.check.expr_adjustments(second))
                    && builtin_reborrow(self.check.expr_adjustments(get))
                    && self.check.expr_ty(get).peel_refs() == self.check.expr_ty(block)
                    && self.check.expr_ty(set) == self.check.expr_ty(block)
                    && self.check.expr_adjustments(value).is_empty()
                    && self.expr_local(value).is_some()
                    && types.is_copy(self.check.expr_ty(value))
                    && !types.borrowed(self.check.expr_ty(value))
                    && let Some(options) = self.check.expr_ty(block).ty_adt_def()
                    && let Some(read) = self.split_method(get, plan.target)
                    && let Some(update) = self.split_method(set, options.did()) =>
            {
                name = format!("{name}_via_{read}_{update}");
                prefix = self.statement_lines(b)?;
                param = format!(", value: {}", self.ty(self.check.expr_ty(value))?);
                arg = format!(", {}", self.expr(value)?);
            }
            _ => return Err("unsupported split field arguments".into()),
        }
        if output.has_non_region_param()
            || types.is_partial_view(output)
            || types.borrowed(output)
                && !result_parts(self.tcx, output)
                    .is_some_and(|(v, err)| v.is_unit() && types.io_error_enum(err))
        {
            return Err("unsupported split field result".into());
        }
        let access = if mode.is_mut() { "mut " } else { "" };
        let bound = &plan.bound;
        let declaration = format!(
            "    fn {name}({access}source: Self{param}) -> {}",
            self.ty(output)?
        );
        let mut declarations = types.witness_declarations.borrow_mut();
        let methods = declarations.get_mut(bound).ok_or("split field trait")?;
        if !methods.lines().any(|line| line == declaration) {
            if methods
                .lines()
                .any(|line| line.starts_with(&format!("    fn {name}(")))
            {
                return Err("conflicting split operation".into());
            }
            methods.insert_str(methods.len() - 1, &format!("{declaration}\n"));
        }
        drop(declarations);
        if result_parts(self.tcx, output).is_some() {
            self.std_results.insert(e.hir_id);
        }
        let expr = format!(
            "{bound}.{name}({access}{}.{places}{arg})",
            f.params[0].0,
            places = plan.place
        );
        Ok(Some(with_setup(
            prefix,
            if cloned {
                format!("({expr}).clone()")
            } else {
                expr
            },
        )))
    }
}
