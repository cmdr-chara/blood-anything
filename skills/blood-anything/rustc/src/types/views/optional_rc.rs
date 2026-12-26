//! Store just the scalar selected by a projection from Option<&Rc<T>>.
//! The host retains the handle, identity and all other fields, including cells.
use super::*;

pub(crate) struct Read<'tcx> {
    pub base: &'tcx hir::Expr<'tcx>,
    pub name: Symbol,
    pub predicate: bool,
    field: DefId,
    owner: DefId,
    scalar: Ty<'tcx>,
}

struct Collect<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'a ty::TypeckResults<'tcx>,
    slots: &'a mut HashMap<DefId, BTreeMap<String, String>>,
}

impl<'tcx> Visitor<'tcx> for Collect<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if let Some(read) = self.types.rc_member(self.check, expr)
            && let Ok(scalar) = self.types.signature_type(read.scalar)
        {
            self.slots
                .entry(read.field)
                .or_default()
                .insert(read.name.to_string(), format!("Option<{scalar}>"));
        }
        hir::intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Types<'tcx> {
    pub(super) fn collect_rc_members(
        &self,
        body: &'tcx hir::Body<'tcx>,
        slots: &mut HashMap<DefId, BTreeMap<String, String>>,
    ) {
        let check = self.tcx.typeck_body(body.id());
        Collect {
            types: self,
            check,
            slots,
        }
        .visit_expr(body.value);
    }

    pub(crate) fn optional_rc_member(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<Read<'tcx>> {
        let read = self.rc_member(check, expr)?;
        self.views
            .get(&read.owner)?
            .summaries
            .contains(&read.name)
            .then_some(read)
    }

    fn rc_member(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<Read<'tcx>> {
        let E::MethodCall(_, receiver, [callback], _) = expr.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let E::MethodCall(_, place, [], _) = receiver.kind else {
            return None;
        };
        let E::Field(base, _) = place.kind else {
            return None;
        };
        let tcx = self.tcx;
        let method = check.type_dependent_def_id(expr.hir_id)?;
        let borrow = check.type_dependent_def_id(receiver.hir_id)?;
        if !self.is_option_method(method)
            || !self.is_option_method(borrow)
            || tcx.item_name(borrow).as_str() != "as_ref"
        {
            return None;
        }
        let predicate = match tcx.item_name(method).as_str() {
            "map" => false,
            "is_some_and" => true,
            _ => return None,
        };
        let ty::Ref(_, record, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let owner = record.ty_adt_def()?;
        if !owner.is_struct()
            || !owner.did().is_local()
            || self.names.contains_key(&owner.did())
            || check.expr_ty_adjusted(base) != record
            || !matches!(base.kind, E::Path(hir::QPath::Resolved(_, p)) if matches!(p.res, Res::Local(_)))
        {
            return None;
        }
        let index = check.field_index(place.hir_id);
        let field = owner.non_enum_variant().fields[index].did;
        let optional = check.expr_ty(place);
        if tcx
            .type_of(field)
            .instantiate_identity()
            .skip_normalization()
            != optional
        {
            return None;
        }
        let rc = self.option_payload(optional)?;
        let target = self.rc_target(rc)?;
        let def = target.ty_adt_def()?;
        if !def.is_struct() || target.has_non_region_param() || def.has_dtor(tcx) {
            return None;
        }
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
            return None;
        };
        let E::Field(handle, _) = body.value.kind else {
            return None;
        };
        let scalar = check.expr_ty(body.value);
        if !local_path(handle, key)
            || !matches!(*check.expr_ty(handle).kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == rc)
            || check.expr_ty_adjusted(handle) != target
            || !check.expr_adjustments(body.value).is_empty()
            || !scalar.is_primitive()
            || !rc_leaf(scalar)
            || (predicate && !scalar.is_bool())
        {
            return None;
        }
        let member = check.field_index(body.value.hir_id);
        let name = Symbol::intern(&format!("baShared_{}_{}", index.as_u32(), member.as_u32()));
        if owner.all_fields().any(|f| ident(f.name) == ident(name)) {
            return None;
        }
        Some(Read {
            base,
            name,
            predicate,
            field,
            owner: owner.did(),
            scalar,
        })
    }
}
