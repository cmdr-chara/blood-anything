//! Bridge a concrete state machine to a higher-ranked trait over borrowed
//! iterator items. The selected Rust impl takes A by value, but here A is
//! always a shared reference. Reuse its translated read entry point only
//! when neither the value nor the type of A can affect the method body.
use super::*;
use hir::{ExprKind as E, intravisit::Visitor};

struct Independent<'tcx> {
    check: &'tcx TypeckResults<'tcx>,
    receiver: hir::HirId,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for Independent<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        self.invalid |= self.check.expr_ty(e).has_non_region_param()
            || self.check.type_dependent_def_id(e.hir_id).is_some();
        match e.kind {
            E::Block(_, None)
            | E::If(..)
            | E::DropTemps(_)
            | E::Lit(_)
            | E::Binary(..)
            | E::Assign(..)
            | E::AssignOp(..)
            | E::Field(..)
            | E::Unary(..) => (),
            E::Path(ref path)
                if self.check.qpath_res(path, e.hir_id) == Res::Local(self.receiver) =>
            {
                ()
            }
            _ => self.invalid = true,
        }
        hir::intravisit::walk_expr(self, e);
    }
}

fn witness<'tcx>(
    program: &Program<'tcx>,
    caller: Key<'tcx>,
    callee: Key<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
    owner: DefId,
    actual: Ty<'tcx>,
) -> Option<(Key<'tcx>, String)> {
    let tcx = program.types.tcx;
    if !owner.is_local()
        || !callee.is_original()
        || !caller.is_original()
        || !program.types.encodes_trait_type_parameters(owner)
        || !matches!(actual.kind(), ty::Adt(d, a) if d.is_struct() && d.did().is_local() && a.is_empty())
        || program.concrete_local_witness(owner, actual).is_some()
    {
        return None;
    }
    let [assoc] = associated_types(tcx, owner)[..] else {
        return None;
    };
    let mut clauses = tcx
        .param_env(callee.id)
        .caller_bounds()
        .filter_map(|c| c.as_projection_clause())
        .filter(|c| c.skip_binder().def_id() == assoc);
    let clause = clauses.next()?;
    let projection = clause.skip_binder();
    let receiver = projection.projection_term.self_ty();
    let ty::Param(param) = receiver.kind() else {
        return None;
    };
    let input = projection.projection_term.args.get(1)?.as_type()?;
    let ty::Ref(_, item, hir::Mutability::Not) = *input.kind() else {
        return None;
    };
    if clauses.next().is_some()
        || shared_item_argument(tcx, callee.id, owner, receiver, item)? != assoc
        || args.get(param.index as usize)?.as_type()? != actual
    {
        return None;
    }

    // Erase the late-bound region only after proving the for<'a> input and
    // fixed associated output. Resolve both with the actual call arguments.
    let env = ty::TypingEnv::post_analysis(tcx, caller.id);
    let erased = tcx.instantiate_bound_regions_with_erased(clause);
    let site = tcx
        .try_normalize_erasing_regions(
            env,
            ty::EarlyBinder::bind(tcx, erased.projection_term.args).instantiate(tcx, args),
        )
        .ok()?;
    let result = tcx
        .try_normalize_erasing_regions(
            env,
            ty::EarlyBinder::bind(tcx, erased.term.as_type()?).instantiate(tcx, args),
        )
        .ok()?;
    let projected = Ty::new_projection_from_args(tcx, ty::IsRigid::No, assoc, site);
    if !result.is_integral()
        || wide_int(result)
        || tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(projected))
            .ok()?
            != result
    {
        return None;
    }
    let mut rows = program
        .functions
        .values()
        .filter(|f| f.todo.is_none())
        .flat_map(|f| &f.operations)
        .filter(|op| op.owner == owner);
    let op = rows.next()?;
    if rows.any(|other| other.method != op.method || other.declaration != op.declaration)
        || tcx.trait_of_assoc(op.method) != Some(owner)
        || tcx.generics_of(op.method).count() != 2
        || op.projection.is_some()
        || op.witness.is_some()
        || !matches!(operation_input_parts(&op.declaration)?.as_slice(),
            [("mut ", this), ("", _)] if this == "Self")
    {
        return None;
    }
    let selected = ty::Instance::try_resolve(tcx, env, op.method, site).ok()??;
    let target = Key::original(selected.def_id());
    let imp = tcx.impl_of_assoc(target.id)?;
    let template = tcx
        .impl_trait_ref(imp)
        .instantiate_identity()
        .skip_normalization();
    if !imp.is_local()
        || template.self_ty() != actual
        || !template.args.type_at(1).is_param(0)
        || selected.args.len() != 1
        || selected.args[0].as_type()? != site.type_at(1)
        || tcx.param_env(imp).caller_bounds().any(|c| {
            !c.as_trait_clause()
                .is_some_and(|b| tcx.is_lang_item(b.skip_binder().def_id(), crate::LangItem::Sized))
        })
    {
        return None;
    }
    let f = program.functions.get(&target)?;
    let [generic] = f.generics.as_slice() else {
        return None;
    };
    let implementor = program.types.blood(actual).ok()?;
    let out = program.types.blood(result).ok()?;
    let read = format!("baRead_{}", f.name);
    if !f.supports_operation(op)
        || !f.calls.is_empty()
        || !f.operations.is_empty()
        || !matches!(f.params.as_slice(), [(_, t), (_, a)] if t == &implementor && a == generic)
        || !f.effects.mutable.contains(&0)
        || !f.owned.contains(&1)
        || f.output != out
        || program.global_names.contains(&read)
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(target.id.as_local()?);
    let mut proof = Independent {
        check: tcx.typeck_body(body.id()),
        receiver: binding_of_pattern(body.params.first()?.pat)?,
        invalid: false,
    };
    proof.visit_expr(body.value);
    if proof.invalid {
        return None;
    }
    let name = trait_name(tcx, owner);
    let method = &op.name;
    Some((
        target,
        format!(
            "impl<{generic}> {name}<{generic}, {out}> for {implementor} {{\n    fn {method}(mut arg0: Self, arg1: {generic}) -> {out} {{ {read}<{generic}>(mut arg0, arg1) }}\n}}"
        ),
    ))
}

pub(super) fn supply<'tcx>(
    program: &Program<'tcx>,
    edges: &[(Key<'tcx>, Key<'tcx>, ty::GenericArgsRef<'tcx>)],
    supplied: &mut HashSet<(Key<'tcx>, DefId, Ty<'tcx>)>,
    calls: &mut Vec<(Key<'tcx>, Call<'tcx>)>,
    definitions: &mut Vec<String>,
) {
    let mut rows = BTreeSet::new();
    for &(caller, callee, args) in edges {
        let f = &program.functions[&caller];
        let direct = matches!(f.calls.as_slice(), [c] if c.target == callee)
            && f.rc_loan
                .as_ref()
                .is_some_and(|loan| loan.forwarded_guard.is_some());
        let buffered = matches!((&f.buffered,f.calls.as_slice()),
            (Some(buffered::Plan::Parent { key: None, destructor, .. }), [c,d])
                if c.target == callee && d.target == Key::original(*destructor));
        if f.todo.is_some() || !(direct || buffered) {
            continue;
        }
        let [(owner, actual)] = f.concrete_witnesses.as_slice() else {
            continue;
        };
        if let Some((target, row)) = witness(program, caller, callee, args, *owner, *actual)
            && supplied.insert((caller, *owner, *actual))
        {
            program.functions[&target].read_dispatch.set(true);
            calls.push((
                caller,
                Call {
                    target,
                    handles_error: false,
                    origins: vec![None; 2],
                },
            ));
            rows.insert(row);
        }
    }
    definitions.extend(rows);
}
