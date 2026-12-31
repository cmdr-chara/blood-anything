//! Only a direct call inside a synchronous Rayon map can reify a nested
//! function item here. Stored callbacks still need their concrete Rust type.
use super::*;
use hir::ExprKind as E;

pub(super) fn mapped<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    closure: &Expr<'tcx>,
) -> bool {
    let rayon = |call: &Expr<'_>, name: &str| {
        check.type_dependent_def_id(call.hir_id).is_some_and(|id| {
            tcx.item_name(id).as_str() == name
                && tcx.trait_of_assoc(id).is_some_and(|owner| {
                    !owner.is_local() && tcx.def_path_str(owner) == "rayon::iter::ParallelIterator"
                })
        })
    };
    matches!(tcx.parent_hir_node(closure.hir_id), hir::Node::Expr(map)
        if matches!(map.kind, E::MethodCall(_, _, [arg], _) if arg.hir_id == closure.hir_id)
        && rayon(map, "map")
        && matches!(tcx.parent_hir_node(map.hir_id), hir::Node::Expr(collect)
            if matches!(collect.kind, E::MethodCall(_, recv, [], _) if recv.hir_id == map.hir_id)
            && rayon(collect, "collect")))
}

// Fn + Sync permits interior mutability. Require the selected implementation
// to be a total scalar expression, with no calls, stores, indexing or static
// reads. In particular a trait declaration alone does not establish purity.
pub(super) fn pure<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> bool {
    let Ok(Some(instance)) =
        ty::Instance::try_resolve(tcx, ty::TypingEnv::fully_monomorphized(), id, args)
    else {
        return false;
    };
    let ty::InstanceKind::Item(method) = instance.def else { return false };
    if !method.is_local() || !instance.args.is_empty() || track_caller(tcx, method) {
        return false;
    }
    let Some(body) = tcx.hir_maybe_body_owned_by(method.expect_local()) else { return false };
    let [param] = body.params else { return false };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
        return false;
    };
    scalar(tcx.typeck_body(body.id()), key, body.value, 0)
}

fn scalar<'tcx>(
    check: &TypeckResults<'tcx>,
    key: hir::HirId,
    expr: &Expr<'tcx>,
    depth: usize,
) -> bool {
    let ty = check.expr_ty(expr);
    if depth > 32 || !(ty.is_numeric() || ty.is_bool()) || !check.expr_adjustments(expr).is_empty() {
        return false;
    }
    let valid = |inner| scalar(check, key, inner, depth + 1);
    match expr.kind {
        E::Path(ref path) => match check.qpath_res(path, expr.hir_id) {
            Res::Local(id) => id == key,
            Res::Def(DefKind::Const | DefKind::AssocConst, _) => true,
            _ => false,
        },
        E::Lit(_) => true,
        E::Cast(inner, _) | E::DropTemps(inner) | E::Use(inner, _) => valid(inner),
        E::Binary(op, lhs, rhs) => {
            use hir::BinOpKind::*;
            matches!(op.node, Eq | Ne | Lt | Le | Gt | Ge | And | Or)
                && !check.is_method_call(expr)
                && valid(lhs)
                && valid(rhs)
        }
        E::Block(block, _) => block.stmts.is_empty() && block.expr.is_some_and(valid),
        E::If(cond, yes, Some(no)) => valid(cond) && valid(yes) && valid(no),
        _ => false,
    }
}
