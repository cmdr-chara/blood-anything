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

// A holder can dispatch a mutating operation through a stored &mut T.
// Arbitrary DerefMut implementations have observable effects and cannot
// use the one-element representation, even when their Target is the same.
pub struct Write {
    pub site: hir::HirId,
    pub field: String,
    pub target: String,
    pub owner: DefId,
}

struct Writer {
    site: hir::HirId,
    holder: DefId,
    field: String,
    owner: DefId,
    parameter: ty::ParamTy,
    projection: DefId,
}

fn writer<'tcx>(tcx: TyCtxt<'tcx>, id: DefId) -> Option<Writer> {
    if !id.is_local() || tcx.generics_of(id).count() != 1 {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let call = match (block.stmts, block.expr) {
        ([], Some(call)) => call,
        ([statement], None) if let hir::StmtKind::Semi(call) = statement.kind => call,
        _ => return None,
    };
    let E::MethodCall(_, receiver, args, _) = call.kind else {
        return None;
    };
    let E::Field(base, field) = receiver.kind else {
        return None;
    };
    let first = body.params.first()?;
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = first.pat.kind else {
        return None;
    };
    let ty::Ref(_, holder, hir::Mutability::Mut) = *check.node_type(first.pat.hir_id).kind() else {
        return None;
    };
    let ty::Adt(def, params) = *holder.kind() else {
        return None;
    };
    if !field_slice::field_of(check, receiver, root)
        || loan_path_local(check, base)? != root
        || params.len() != 1
        || !params[0].as_type()?.is_param(0)
        || !check.expr_ty(receiver).is_param(0)
        || def.has_dtor(tcx)
        || def.all_fields().any(|f| {
            let ty = f.ty(tcx, params).skip_normalization();
            f.name != field.name && !ty.is_primitive()
        })
    {
        return None;
    }
    let [deref, borrow] = check.expr_adjustments(receiver) else {
        return None;
    };
    let ty::Ref(_, target, hir::Mutability::Mut) = *borrow.target.kind() else {
        return None;
    };
    let ty::Alias(_, alias) = target.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let owner = tcx.trait_of_assoc(method)?;
    // Replacing the holder parameter by its referent is only sound when
    // all other inputs are scalars or the target's associated payload.
    let items = associated_types(tcx, owner);
    let [payload] = items.as_slice() else {
        return None;
    };
    for param in &body.params[1..] {
        let ty = check.node_type(param.pat.hir_id);
        if !ty.is_primitive()
            && !matches!(ty.kind(), ty::Alias(_, nested)
            if matches!(nested.kind, ty::AliasTyKind::Projection { def_id } if def_id == *payload)
            && nested.args.len() == 1 && nested.args.type_at(0) == target)
        {
            return None;
        }
    }
    if tcx.lang_items().deref_trait() != Some(tcx.parent(def_id))
        || alias.args.type_at(0) != check.expr_ty(receiver)
        || !matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op)) if op.mutbl == hir::Mutability::Mut)
        || !matches!(borrow.kind, Adjust::Borrow(_))
        || deref.target != target
        || check.node_args(call.hir_id).type_at(0) != target
        || !owner.is_local()
        || tcx.generics_of(method).count() != 1
        || !check.expr_ty(call).is_unit()
        || args
            .iter()
            .any(|arg| !plain_argument(check, arg, root, field.name))
    {
        return None;
    }
    let ty::Param(parameter) = *check.expr_ty(receiver).kind() else {
        return None;
    };
    Some(Writer {
        site: call.hir_id,
        holder: def.did(),
        field: ident(field),
        owner,
        parameter,
        projection: def_id,
    })
}

pub(super) fn write<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    function: &mut Function<'tcx>,
) -> Option<(String, Write)> {
    let tcx = types.tcx;
    let Writer {
        site,
        holder,
        field,
        owner,
        parameter: p,
        projection: def_id,
    } = writer(tcx, key.id)?;
    let holder_name = types.name(holder).ok()?;
    let target_name = if let Some(args) = key.args {
        let ty::Ref(_, inner, hir::Mutability::Mut) = *args.type_at(0).kind() else {
            return None;
        };
        types.blood(inner).ok()?
    } else {
        let name = projection_name(tcx, projection_owner_name(p.name, p.index), def_id);
        let item = projection_name(tcx, &name, associated_types(tcx, owner)[0]);
        if !function.projections.contains(&name)
            || !function
                .nested_projections
                .values()
                .any(|(_, n)| *n == item)
        {
            return None;
        }
        let container = type_param_name(p.name, p.index);
        function
            .generics
            .retain(|g| g.split(':').next() != Some(container.as_str()));
        ensure_generic_bound(
            &mut function.generics,
            &name,
            &format!("{}<{item}>", trait_name(tcx, owner)),
        );
        function.nested_traits.insert(owner);
        name
    };
    Some((
        format!("{holder_name}<[{target_name}]>"),
        Write {
            site,
            field,
            target: target_name,
            owner,
        },
    ))
}

fn plain_argument<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    root: hir::HirId,
    field: rustc_span::Symbol,
) -> bool {
    if !check.expr_adjustments(expr).is_empty() {
        return false;
    }
    match expr.kind {
        E::Path(_) => loan_path_local(check, expr).is_some_and(|id| id != root),
        E::Lit(_) => true,
        E::Field(base, name) => {
            name.name != field
                && loan_path_local(check, base) == Some(root)
                && builtin_reborrow(check.expr_adjustments(base))
                && check.expr_ty(expr).is_primitive()
        }
        E::Binary(_, left, right) => {
            check.type_dependent_def_id(expr.hir_id).is_none()
                && plain_argument(check, left, root, field)
                && plain_argument(check, right, root, field)
        }
        _ => false,
    }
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
        types: &'a Types<'tcx>,
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        root: hir::HirId,
        owner: DefId,
        sites: HashSet<hir::HirId>,
        other: bool,
    }
    impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            // A discarded nested view can still perform bounds checks and
            // writes. Other consumers need a separate proof of the lifetime.
            if let E::MethodCall(_, base, args, _) = expr.kind
                && loan_path_local(self.check, base) == Some(self.root)
                && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                && (writer(self.tcx, method).is_some_and(|write| write.holder == self.owner)
                    || (matches!(self.tcx.parent_hir_node(expr.hir_id), hir::Node::Stmt(stmt)
                        if matches!(stmt.kind, hir::StmtKind::Semi(_)))
                        && record_loan::nested(self.types, Key::original(method)).is_some()))
                && builtin_reborrow(self.check.expr_adjustments(base))
            {
                self.sites.insert(base.hir_id);
                for arg in args {
                    self.visit_expr(arg);
                }
                return;
            }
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
        types,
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

// Some holders also keep a borrowed trait object, so their full layout is
// unavailable. A pure shared getter needs only a view of its selected field.
pub(super) fn shared_record<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
) -> Option<(String, String, String)> {
    let tcx = types.tcx;
    if !key.is_original() || tcx.trait_of_assoc(key.id).is_some() {
        return None;
    }
    let sig = tcx.fn_sig(key.id).instantiate_identity().skip_normalization().skip_binder();
    let [input] = sig.inputs() else { return None };
    let ty::Ref(region, owner, hir::Mutability::Not) = *input.kind() else { return None };
    let ty::Ref(returned, target, hir::Mutability::Not) = *sig.output().kind() else { return None };
    let ty::Adt(def, args) = *owner.kind() else { return None };
    if sig.safety().is_unsafe()
        || region != returned
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || def.repr().packed()
        || !args.iter().all(|arg| arg.as_region().is_some())
        || !def.non_enum_variant().fields.iter().any(|field| {
            let ty = field.ty(tcx, args).skip_normalization();
            ty.is_ref() && crate::types::dynamic(ty).is_some()
        })
        || !target.ty_adt_def().is_some_and(|adt| adt.is_struct() && adt.did().is_local())
        || types.is_partial_view(target)
        || types.borrowed(target)
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let tail = direct_tail(body.value)?;
    let E::Field(base, field) = tail.kind else { return None };
    let check = tcx.typeck_body(body.id());
    if loan_path_local(check, base) != Some(root)
        || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(tail))
        || !matches!(check.expr_ty(tail).kind(), ty::Ref(_, inner, _) if *inner == target)
    {
        return None;
    }
    let field = ident(field);
    let slice = format!("[{}]", types.blood(target).ok()?);
    let name = format!("BaReborrow_{}_{}", types.external_name(def.did()), field);
    let declaration = format!("pub struct {name} {{ {field}: {slice} }}");
    if *types.witness_declarations.borrow_mut().entry(name.clone()).or_insert_with(|| declaration.clone()) != declaration {
        return None;
    }
    Some((name, field, slice))
}

// A direct &mut holder.field can preserve the original field as a unit
// slice. Only change the representation of the selected type parameter,
// and only when it occurs in this one field.
pub(super) fn mutable_parameter<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
) -> Option<(String, String, String)> {
    let tcx = types.tcx;
    if !key.is_original() || tcx.generics_of(key.id).count() != 1
        || tcx.trait_of_assoc(key.id).is_some() || track_caller(tcx, key.id)
    {
        return None;
    }
    let sig = tcx.fn_sig(key.id).instantiate_identity().skip_normalization().skip_binder();
    let [input] = sig.inputs() else { return None };
    let ty::Ref(region, owner, hir::Mutability::Mut) = *input.kind() else { return None };
    let ty::Ref(returned, target, hir::Mutability::Mut) = *sig.output().kind() else { return None };
    let ty::Adt(def, args) = *owner.kind() else { return None };
    let ty::Param(p) = *target.kind() else { return None };
    if sig.safety().is_unsafe()
        || region != returned
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || def.repr().packed()
        || args.len() != 1
        || args[0].as_type()? != target
        || !target.is_sized(tcx, ty::TypingEnv::post_analysis(tcx, key.id))
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let tail = direct_tail(body.value)?;
    let check = tcx.typeck_body(body.id());
    let (field, ty) = borrowed_field(tcx, key.id, hir::Mutability::Mut)?;
    if ty != target || !builtin_reborrow(check.expr_adjustments(tail))
        || def.all_fields().any(|f| ident(f.name) != field
            && f.ty(tcx, args).skip_normalization().has_non_region_param())
    {
        return None;
    }
    Some((types.name(def.did()).ok()?, field, type_param_name(p.name, p.index)))
}
