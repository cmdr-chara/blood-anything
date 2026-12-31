// A type can carry two conversion bounds while forwarding only one to
// helpers. Keep the unique transmitted row. A conversion in the body or
// two different destinations still require distinct Blood witnesses.
use super::*;
use hir::intravisit::{self, Visitor};

struct Uses<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    owner: DefId,
    index: u32,
    selected: Option<ty::TraitRef<'tcx>>,
    invalid: bool,
}

impl<'tcx> Uses<'tcx> {
    fn record(&mut self, callee: DefId, site: ty::GenericArgsRef<'tcx>) {
        if self.tcx.trait_of_assoc(callee) == Some(self.owner) {
            self.invalid = true;
            return;
        }
        if !site.types().any(|arg| arg.is_param(self.index))
            || self.tcx.generics_of(callee).count() != site.len()
        {
            return;
        }
        for clause in self.tcx.param_env(callee).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            if bound.skip_binder().def_id() != self.owner {
                continue;
            }
            let Some(bound) = bound.no_bound_vars() else {
                self.invalid = true;
                return;
            };
            let tr = ty::EarlyBinder::bind(self.tcx, bound.trait_ref)
                .instantiate(self.tcx, site)
                .skip_normalization();
            if !tr.self_ty().is_param(self.index) {
                continue;
            }
            if self.selected.is_some_and(|earlier| earlier != tr) {
                self.invalid = true;
            }
            self.selected = Some(tr);
        }
    }
}

impl<'tcx> Visitor<'tcx> for Uses<'tcx> {
    fn visit_expr(&mut self, e: &'tcx hir::Expr<'tcx>) {
        if let ty::FnDef(callee, args) = *self.check.expr_ty(e).kind() {
            self.record(callee, args.skip_binder());
        }
        if let ExprKind::MethodCall(..) = e.kind
            && let Some(callee) = self.check.type_dependent_def_id(e.hir_id)
        {
            self.record(callee, self.check.node_args(e.hir_id));
        }
        if let ExprKind::Closure(closure) = e.kind {
            self.visit_expr(self.tcx.hir_body(closure.body).value);
        } else {
            intravisit::walk_expr(self, e);
        }
    }
}

pub(super) fn select<'tcx>(types: &Types<'tcx>, id: DefId) -> Option<ty::TraitRef<'tcx>> {
    let tcx = types.tcx;
    if tcx.def_kind(id) != DefKind::Fn || tcx.generics_of(id).parent_count != 0 {
        return None;
    }
    let mut groups = HashMap::<_, HashSet<_>>::new();
    for (clause, _) in tcx.explicit_clauses_of(id).clauses {
        let Some(bound) = clause.as_trait_clause() else {
            continue;
        };
        let bound = bound.no_bound_vars()?;
        let ty::Param(param) = bound.self_ty().kind() else {
            continue;
        };
        if types.encodes_trait_type_parameters(bound.def_id()) {
            groups
                .entry((bound.def_id(), param.index))
                .or_default()
                .insert(bound.trait_ref);
        }
    }
    let mut candidates = groups.into_iter().filter(|(_, group)| group.len() > 1);
    let ((owner, index), group) = candidates.next()?;
    if candidates.next().is_some()
        || tcx.generics_of(owner).count() != 2
        || !group.iter().all(|tr| {
            tr.args[1]
                .as_type()
                .is_some_and(|t| matches!(t.kind(), ty::Param(_)))
        })
    {
        return None;
    }
    let mut methods = tcx.associated_items(owner).in_definition_order();
    let method = methods.next()?;
    if methods.next().is_some() || !method.is_fn() || tcx.generics_of(method.def_id).count() != 2 {
        return None;
    }
    let sig = tcx
        .fn_sig(method.def_id)
        .instantiate_identity()
        .skip_binder();
    if sig.inputs() != [tcx.types.self_param] || !sig.output().is_param(1) {
        return None;
    }
    let local = id.as_local()?;
    let mut uses = Uses {
        tcx,
        check: tcx.typeck(local),
        owner,
        index,
        selected: None,
        invalid: false,
    };
    uses.visit_expr(tcx.hir_body_owned_by(local).value);
    uses.selected
        .filter(|tr| !uses.invalid && group.contains(tr))
}
