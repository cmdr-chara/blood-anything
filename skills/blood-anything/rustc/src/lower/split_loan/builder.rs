//! Construct the same split record that later lends the external field.
//! The caller supplies its carrier in the source state. The factory consumes
//! it once and returns the carrier in the initialized state. No Rust value
//! can observe the intermediate representation.
use super::*;

pub(super) struct Builder {
    forward: Option<HirId>,
    literal: HirId,
    decoder: HirId,
    options: HirId,
    steps: Vec<(HirId, String)>,
    config: String,
    service: String,
    create: String,
    pub bound: String,
}

fn binding<'tcx>(stmt: &'tcx hir::Stmt<'tcx>) -> Option<(HirId, &'tcx Expr<'tcx>)> {
    let StmtKind::Let(local_stmt) = stmt.kind else {
        return None;
    };
    if local_stmt.els.is_some() {
        return None;
    }
    Some((local(local_stmt.pat)?, local_stmt.init?))
}

fn safe(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.def_kind(id) == DefKind::AssocFn
        && !track_caller(tcx, id)
        && !tcx
            .fn_sig(id)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder()
            .safety()
            .is_unsafe()
}

// A local initializer runs after ownership has passed to the carrier.
// Admit only a bare record of literals or unit constructors. In particular,
// a panic here would need a way to dispose of the initialized dependency.
fn inert_record(tcx: TyCtxt<'_>, id: DefId) -> Option<()> {
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let E::Struct(_, fields, hir::StructTailExpr::None) = block.expr?.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    (body.params.is_empty()
        && block.stmts.is_empty()
        && fields.iter().all(|field| {
            let value = field.expr;
            check.expr_adjustments(value).is_empty()
                && match value.kind {
                    E::Lit(_) => true,
                    E::Path(ref path) => matches!(
                        check.qpath_res(path, value.hir_id),
                        Res::Def(DefKind::Ctor(..), _)
                    ),
                    _ => false,
                }
        }))
    .then_some(())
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

impl Builder {
    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: Ty<'tcx>,
        target: Ty<'tcx>,
        place: &str,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let id = body.id().hir_id.owner.def_id.to_def_id();
        if tcx.def_kind(id) != DefKind::AssocFn
            || tcx.trait_of_assoc(id).is_some()
            || tcx
                .type_of(tcx.impl_of_assoc(id)?)
                .instantiate_identity()
                .skip_normalization()
                != owner
            || tcx.generics_of(id).count() != 1
        {
            return None;
        }
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let tail = block.expr?;
        if result_exits(body.value)
            .into_iter()
            .any(|exit| exit != body.value.hir_id && exit != tail.hir_id)
            || body.params.iter().skip(1).any(|p| {
                let t = tcx.typeck_body(body.id()).pat_ty(p.pat);
                types.borrowed(t) || !types.is_copy(t)
            })
        {
            return None;
        }
        if !block.stmts.is_empty() {
            return Self::direct(types, body, owner, target, place);
        }
        // An ordinary delegating constructor still invokes its exact local
        // callee. Prove the latter builds the same record before forwarding.
        let check = tcx.typeck_body(body.id());
        let E::Call(fun, [arg, ..]) = block.expr?.kind else {
            return None;
        };
        let ty::FnDef(callee, _) = *check.expr_ty(fun).kind() else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || !callee.is_local()
            || callee == id
            || tcx.def_kind(callee) != DefKind::AssocFn
            || tcx.impl_of_assoc(callee) != tcx.impl_of_assoc(id)
            || tcx.generics_of(callee).count() != 1
            || !check.expr_adjustments(arg).is_empty()
            || loan_path_local(check, arg)? != local(body.params.first()?.pat)?
            || check.expr_ty(block.expr?) != owner
        {
            return None;
        }
        let other = tcx.hir_maybe_body_owned_by(callee.as_local()?)?;
        let mut plan = Self::direct(types, other, owner, target, place)?;
        plan.forward = Some(arg.hir_id);
        Some(plan)
    }

    fn direct<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: Ty<'tcx>,
        target: Ty<'tcx>,
        place: &str,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
        let check = tcx.typeck_body(body.id());
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [first, second, rest @ ..] = block.stmts else {
            return None;
        };
        let (options, mut chain) = binding(first)?;
        let (decoder, make) = binding(second)?;
        let root = local(body.params.first()?.pat)?;
        let E::Call(fun, [source, config_arg]) = make.kind else {
            return None;
        };
        let ty::FnDef(factory, args) = *check.expr_ty(fun).kind() else {
            return None;
        };
        let ty::Adt(dep, params) = *target.kind() else {
            return None;
        };
        let config_ty = check.expr_ty(chain);
        let ty::Adt(config, config_params) = *config_ty.kind() else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || !dep.is_struct()
            || dep.has_dtor(tcx)
            || dep.repr().packed()
            || !safe(tcx, factory)
            || factory.krate != dep.did().krate
            || tcx.trait_of_assoc(factory).is_some()
            || !tcx.visibility(factory).is_public()
            || tcx.generics_of(factory).count() != 1
            || args.skip_binder() != params
            || tcx
                .type_of(tcx.impl_of_assoc(factory)?)
                .instantiate(tcx, args.skip_binder())
                .skip_normalization()
                != target
            || !matches!(ty::Instance::try_resolve(tcx,env,factory,args.skip_binder()).ok()??.def,
                ty::InstanceKind::Item(found) if found == factory)
            || check.expr_ty(make) != target
            || check.expr_ty(config_arg) != config_ty
            || check.expr_ty(source) != params.type_at(0)
            || loan_path_local(check, source)? != root
            || loan_path_local(check, config_arg)? != options
            || ![make, source, config_arg]
                .iter()
                .all(|e| check.expr_adjustments(e).is_empty())
            || config.did().is_local()
            || !config.is_struct()
            || !config_params.is_empty()
            || !types.is_copy(config_ty)
            || types.borrowed(config_ty)
            || !config_ty.is_freeze(tcx, env)
            || config_ty.needs_drop(tcx, env)
        {
            return None;
        }
        // No aliases, captured values or subsequent calls can use the
        // source, options or initialized decoder again.
        if [root, options, decoder]
            .into_iter()
            .any(|id| ceded::sites(tcx, body, id).len() != 1)
        {
            return None;
        }
        let literal = block.expr?;
        let E::Struct(_, fields, hir::StructTailExpr::None) = literal.kind else {
            return None;
        };
        if check.expr_ty(literal) != owner
            || !check.expr_adjustments(literal).is_empty()
            || !fields.iter().any(|field| {
                ident(field.ident) == place && loan_path_local(check, field.expr) == Some(decoder)
            })
        {
            return None;
        }
        for statement in rest {
            let (_, init) = binding(statement)?;
            let E::Call(f, []) = init.kind else {
                return None;
            };
            let ty::FnDef(id, _) = *check.expr_ty(f).kind() else {
                return None;
            };
            inert_record(tcx, id)?;
            if !matches!(f.kind, E::Path(_))
                || check.expr_ty(init).has_non_region_param()
                || check.expr_ty(init).needs_drop(tcx, env)
            {
                return None;
            }
        }
        if fields.iter().any(|field| {
            !matches!(field.expr.kind, E::Path(_)) || !check.expr_adjustments(field.expr).is_empty()
        }) {
            return None;
        }
        let config_id = config.did();
        let config = types.blood(config_ty).ok()?;
        let service = format!("BaOptions_{}", types.external_name(config_id));
        let mut declarations = std::collections::BTreeMap::new();
        let mut steps = Vec::new();
        // Keep the whole sequence and each scalar expression in Blood.
        // Each by-value option update has a separately resolved contract.
        while let E::MethodCall(_, receiver, [arg], _) = chain.kind {
            let method = check.type_dependent_def_id(chain.hir_id)?;
            let scalar = check.expr_ty(arg);
            if !safe(tcx, method)
                || !tcx.visibility(method).is_public()
                || method.krate != config_id.krate
                || tcx.trait_of_assoc(method).is_some()
                || tcx.generics_of(method).count() != 0
                || tcx
                    .type_of(tcx.impl_of_assoc(method)?)
                    .instantiate_identity()
                    .skip_normalization()
                    != config_ty
                || !matches!(ty::Instance::try_resolve(tcx,env,method,check.node_args(chain.hir_id)).ok()??.def,
                    ty::InstanceKind::Item(found) if found == method)
                || ![chain, receiver, arg]
                    .iter()
                    .all(|e| check.expr_adjustments(e).is_empty())
                || check.expr_ty(receiver) != config_ty
                || !(scalar.is_bool() || scalar == tcx.types.usize)
            {
                return None;
            }
            let name = ident(tcx.item_name(method));
            let decl = format!(
                "    fn {name}(move options: {config}, value: {}) -> {config} from {{}};",
                types.blood(scalar).ok()?
            );
            if name == "initial" || declarations.insert(name.clone(), decl).is_some() {
                return None;
            }
            steps.push((arg.hir_id, name));
            chain = receiver;
        }
        let E::Call(default, []) = chain.kind else {
            return None;
        };
        let ty::FnDef(method, params) = *check.expr_ty(default).kind() else {
            return None;
        };
        let resolved = ty::Instance::try_resolve(tcx, env, method, params.skip_binder()).ok()??;
        let ty::InstanceKind::Item(implementation) = resolved.def else {
            return None;
        };
        if steps.is_empty()
            || !matches!(default.kind, E::Path(_))
            || !tcx.is_diagnostic_item(sym::Default, tcx.trait_of_assoc(method)?)
            || params.skip_binder().types().next()? != config_ty
            || !safe(tcx, implementation)
            || implementation.krate != config_id.krate
        {
            return None;
        }
        steps.reverse();
        let create = ident(tcx.item_name(factory));
        let bound = format!("BaBuild_{}", types.external_name(factory));
        let methods = declarations.into_values().collect::<Vec<_>>().join("\n");
        register(
            types,
            &service,
            format!(
                "pub service {service} {{\n    fn initial() -> {config} from {{}};\n{methods}\n}}"
            ),
        )?;
        register(
            types,
            &bound,
            format!(
                "pub trait {bound} {{\n    fn {create}(move source: Self, move options: {config}) -> Self\n}}"
            ),
        )?;
        Some(Self {
            forward: None,
            literal: literal.hir_id,
            decoder,
            options,
            steps,
            config,
            service,
            create,
            bound,
        })
    }

    pub(super) fn forwards(&self, callee: &Self, args: &[&Expr<'_>]) -> bool {
        callee.forward.is_none()
            && self.bound == callee.bound
            && self.forward.is_some()
            && self.forward == args.first().map(|arg| arg.hir_id)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn split_initialization(
        &mut self,
        local_stmt: &'tcx hir::LetStmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let function = &self.program.functions[&self.key];
        let Some(builder) = function
            .split_loan
            .as_ref()
            .and_then(|plan| plan.builder.as_ref())
            .filter(|b| b.forward.is_none())
        else {
            return Ok(false);
        };
        let Some(key) = local(local_stmt.pat) else {
            return Ok(false);
        };
        if builder.options == key {
            let config = &builder.config;
            let name = self.local_name(key);
            let service = &builder.service;
            self.effects.needs.insert(service.clone());
            lines.push(format!("let {name}: {config} = {service}.initial()"));
            for &(arg, ref method) in &builder.steps {
                let value = self.expr(self.tcx.hir_expect_expr(arg))?;
                lines.push(format!("{name} = {service}.{method}(move {name}, {value})"));
            }
            return Ok(true);
        }
        if builder.decoder == key {
            let name = self.local_name(key);
            let (source, ty) = &function.params[0];
            let options = self.local_name(builder.options);
            lines.push(format!(
                "let {name}: {ty} = {}.{}(move {source}, move {options})",
                builder.bound, builder.create
            ));
            return Ok(true);
        }
        Ok(false)
    }

    pub(in crate::lower) fn split_literal(&mut self, expr: &'tcx Expr<'tcx>) -> Option<Code> {
        let function = &self.program.functions[&self.key];
        let builder = function.split_loan.as_ref()?.builder.as_ref()?;
        if builder.forward.is_some() || builder.literal != expr.hir_id {
            return None;
        }
        let E::Struct(_, fields, _) = expr.kind else {
            return None;
        };
        Some((|| {
            let mut values = Vec::new();
            for field in fields {
                let value = if self.expr_local(field.expr) == Some(builder.decoder) {
                    self.local_name(builder.decoder)
                } else {
                    self.value(field.expr)?
                };
                values.push(format!("{}: {value}", ident(field.ident)));
            }
            Ok(format!("{} {{ {} }}", function.output, values.join(", ")))
        })())
    }
}
