// A generic Deref can choose unrelated storage or have side effects.
// Restrict these projections to Rust's standard references to sized T.
// A reference stored in the holder is a one-element Blood slice, so
// reborrowing through the holder never copies T or creates a new owner.
use super::*;
use hir::{ExprKind as E, intravisit::Visitor};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};

pub(super) struct Projection {
    pub owner: DefId,
    pub path: String,
    pub mutable: bool,
}

pub(super) fn prove(tcx: TyCtxt<'_>, id: DefId) -> Option<Projection> {
    if !id.is_local() || tcx.generics_of(id).count() != 1 || tcx.trait_of_assoc(id).is_some() {
        return None;
    }
    if !matches!(
        tcx.def_kind(tcx.impl_of_assoc(id)?),
        DefKind::Impl { of_trait: false }
    ) {
        return None;
    }
    let sig = tcx
        .fn_sig(id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let [input] = sig.inputs() else { return None };
    let ty::Ref(region, owner, mode) = *input.kind() else {
        return None;
    };
    let ty::Ref(output_region, target, output_mode) = *sig.output().kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    let ty::Alias(_, alias) = *target.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return None;
    };
    if sig.safety().is_unsafe()
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || region != output_region
        || mode != output_mode
        || tcx.lang_items().deref_trait() != Some(tcx.parent(def_id))
        || args != alias.args
        || args.len() != 1
        || !args[0].as_type()?.is_param(0)
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let tail = direct_tail(body.value)?;
    let E::AddrOf(hir::BorrowKind::Ref, borrow, place) = tail.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let [first, deref, reborrow] = check.expr_adjustments(tail) else {
        return None;
    };
    if mode != borrow
        || check.expr_ty(place) != args.type_at(0)
        || !check.expr_adjustments(place).is_empty()
        || !field_slice::field_of(check, place, root)
        || !matches!(first.kind, Adjust::Deref(DerefAdjustKind::Builtin))
        || !matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
        || !matches!(deref.target.kind(), ty::Alias(_, projected) if *projected == alias)
        || !matches!(reborrow.kind, Adjust::Borrow(_))
    {
        return None;
    }
    let path = loan_field_path(check, place, root)?.join(".");
    if path.is_empty() {
        return None;
    }
    Some(Projection {
        owner: def.did(),
        path,
        mutable: mode == hir::Mutability::Mut,
    })
}

// Only introduce the slice representation for a borrowed holder parameter
// whose uses are all direct calls to proven projections. An arbitrary use
// could replace the stored reference, copy it or pass it to an incompatible ABI.
pub(super) fn input<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    parameter: &hir::Param<'tcx>,
    ty: Ty<'tcx>,
) -> Option<(String, HashSet<hir::HirId>)> {
    let ty::Ref(_, owner, _) = *ty.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    if args.len() != 1 || !def.did().is_local() {
        return None;
    }
    let ty::Ref(_, referent, _) = *args[0].as_type()?.kind() else {
        return None;
    };
    if referent.has_non_region_param()
        || referent.has_aliases()
        || !types.snapshot_cloneable_data(referent)
        || !referent.is_sized(types.tcx, ty::TypingEnv::fully_monomorphized())
        || referent
            .walk()
            .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = parameter.pat.kind else {
        return None;
    };
    struct Uses<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        root: hir::HirId,
        owner: DefId,
        sites: HashSet<hir::HirId>,
        other: bool,
    }
    impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            if let E::MethodCall(_, base, [], _) = expr.kind
                && loan_path_local(self.check, base) == Some(self.root)
                && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                && let Some(field) = prove(self.tcx, method)
                && field.owner == self.owner
                && let hir::Node::Expr(parent) = self.tcx.parent_hir_node(expr.hir_id)
                && matches!(parent.kind, E::Field(value, _) | E::MethodCall(_, value, _, _) if value.hir_id == expr.hir_id)
                && self.check.expr_adjustments(base).iter().all(|adj| {
                    matches!(
                        adj.kind,
                        Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                    )
                })
            {
                self.sites.insert(base.hir_id);
                return;
            }
            if loan_path_local(self.check, expr) == Some(self.root)
                || matches!(expr.kind, E::Closure(_))
            {
                self.other = true;
            }
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let mut uses = Uses {
        tcx: types.tcx,
        check: types.tcx.typeck_body(body.id()),
        root,
        owner: def.did(),
        sites: HashSet::new(),
        other: false,
    };
    uses.visit_expr(body.value);
    if uses.other || uses.sites.is_empty() {
        return None;
    }
    let name = types.name(def.did()).ok()?;
    Some((
        format!("{name}<[{}]>", types.blood(referent).ok()?),
        uses.sites,
    ))
}
