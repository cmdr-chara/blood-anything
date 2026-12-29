//! Project lengths, presence flags or scalar fields of an otherwise hidden field.
//! Each RefCell carries its own borrow outcome in the host view.
use super::{DefId, E, Symbol, Types, getter_tail, ident, local_path};
use hir::{PatKind, def::{DefKind, Res}};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_middle::ty;
use rustc_span::sym;

#[derive(Clone, Copy)]
pub(super) enum Projection {
    Tag,
    Payload,
    Length,
    BorrowedLength,
    Presence,
    Member(DefId, Symbol),
}

struct TagArm<'tcx> {
    // An empty list denotes the wildcard arm.
    variants: Vec<usize>,
    result: &'tcx hir::Expr<'tcx>,
}

pub struct FieldSummary<'tcx> {
    owner: DefId,
    pub(super) field: DefId,
    name: Symbol,
    pub(super) projection: Projection,
    inverted: bool,
    arms: Vec<TagArm<'tcx>>,
}

impl<'tcx> FieldSummary<'tcx> {
    pub fn render(
        &self,
        input: &str,
        mut expr: impl FnMut(&'tcx hir::Expr<'tcx>) -> super::Code,
    ) -> super::Code {
        let field = format!("{input}.{}", ident(self.name));
        let value = match self.projection {
            Projection::Tag => {
                // Preserve first-match priority for overlapping alternatives.
                // An exhaustive match without a wildcard rejects invalid tags.
                let mut result = "assert false".to_owned();
                for arm in self.arms.iter().rev() {
                    let value = expr(arm.result)?;
                    if arm.variants.is_empty() {
                        result = value;
                        continue;
                    }
                    let tests = arm.variants.iter()
                        .map(|index| format!("{field} == {index}u64"))
                        .collect::<Vec<_>>()
                        .join(" || ");
                    result = format!("if {tests} {{ {value} }} else {{ {result} }}");
                }
                return Ok(format!("{{\n    {result}\n}}"));
            }
            Projection::Length => field,
            Projection::Payload => format!("{field}.clone()"),
            projection => {
                let result = match projection {
                    Projection::Member(_, member) => format!("v.{}", ident(member)),
                    _ => "v".to_owned(),
                };
                format!("(match {field} {{ .Some(v) => {result}, .None => {{ assert false }} }})")
            }
        };
        let result = match (self.inverted, self.projection) {
            (false, _) => value,
            (true, Projection::Presence) => format!("!{value}"),
            (true, _) => format!("{value} == 0u64"),
        };
        Ok(format!("{{\n    {result}\n}}"))
    }
}

impl<'tcx> Types<'tcx> {
    pub fn field_summary(&self, body: &'tcx hir::Body<'tcx>) -> Option<FieldSummary<'tcx>> {
        if let Some(read) = self.payload_getter(body) {
            if !self.views.get(&read.owner)?.summaries.contains(&read.name) {
                return None;
            }
            return Some(FieldSummary {
                owner: read.owner,
                field: read.field,
                name: read.name,
                projection: Projection::Payload,
                inverted: false,
                arms: Vec::new(),
            });
        }
        let read = self.summary_getter(body)?;
        if let Projection::Member(id, member) = read.projection
            && self.views.get(&id)?.fields.get(&member) != Some(&None)
        {
            return None;
        }
        self.views
            .get(&read.owner)?
            .summaries
            .contains(&read.name)
            .then_some(read)
    }

    // A summary can distinguish variants, but it never sees their payload.
    // Check both the projected place and every pattern against the same ADT.
    fn tag_summary(
        &self,
        check: &'tcx ty::TypeckResults<'tcx>,
        binding: hir::HirId,
        input: &'tcx hir::Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Option<FieldSummary<'tcx>> {
        let tcx = self.tcx;
        if arms.is_empty() || !check.expr_adjustments(input).is_empty() {
            return None;
        }
        let place = match input.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field) => field,
            _ => input,
        };
        let E::Field(base, name) = place.kind else { return None };
        let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = owner.ty_adt_def()?;
        if !def.is_struct() || !local_path(base, binding)
            || check.expr_ty_adjusted(base) != owner
            || !check.expr_adjustments(base).iter().all(|a|
                matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
            || !check.expr_adjustments(place).is_empty()
        {
            return None;
        }
        let field = def.non_enum_variant().fields[check.field_index(place.hir_id)].did;
        let ty = check.expr_ty(place);
        let ty::Adt(kind, args) = *ty.kind() else { return None };
        if !kind.is_enum() || !args.is_empty()
            || tcx.type_of(field).instantiate_identity().skip_normalization() != ty
        {
            return None;
        }
        let mut cases = Vec::new();
        for arm in arms {
            let result = arm.body;
            let ty = check.expr_ty(result);
            if arm.guard.is_some() || !check.expr_adjustments(result).is_empty()
                || !(ty.is_bool() || ty.is_integral() || ty.is_char())
            {
                return None;
            }
            match result.kind {
                E::Lit(_) => {}
                E::Path(ref path) if matches!(check.qpath_res(path, result.hir_id),
                    Res::Def(DefKind::Const, _)) => {}
                _ => return None,
            }
            let patterns = match arm.pat.kind {
                PatKind::Wild => &[][..],
                PatKind::Or(parts) => parts,
                _ => std::slice::from_ref(arm.pat),
            };
            let mut variants = Vec::new();
            for pat in patterns {
                let resolution = match pat.kind {
                    PatKind::TupleStruct(ref path, fields, _)
                        if fields.iter().all(|p| matches!(p.kind, PatKind::Wild)) =>
                            check.qpath_res(path, pat.hir_id),
                    PatKind::Struct(ref path, fields, _)
                        if fields.iter().all(|f| matches!(f.pat.kind, PatKind::Wild)) =>
                            check.qpath_res(path, pat.hir_id),
                    PatKind::Expr(expr) => {
                        let hir::PatExprKind::Path(ref path) = expr.kind else { return None };
                        check.qpath_res(path, expr.hir_id)
                    }
                    _ => return None,
                };
                let variant = match resolution {
                    Res::Def(DefKind::Ctor(..), ctor) => tcx.parent(ctor),
                    Res::Def(DefKind::Variant, id) => id,
                    _ => return None,
                };
                variants.push(kind.variants().iter().position(|v| v.def_id == variant)?);
            }
            cases.push(TagArm { variants, result });
        }
        Some(FieldSummary {
            owner: def.did(), field, name: name.name, projection: Projection::Tag,
            inverted: false, arms: cases,
        })
    }

    pub(super) fn summary_getter(&self, body: &'tcx hir::Body<'tcx>) -> Option<FieldSummary<'tcx>> {
        let (binding, tail) = getter_tail(body)?;
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        if let E::Match(input, arms, hir::MatchSource::Normal) = tail.kind {
            return self.tag_summary(check, binding, input, arms);
        }
        let (receiver, member, inverted) = match tail.kind {
            E::Field(guard, name)
                if self.is_copy(check.expr_ty(tail))
                    && !check.expr_ty(tail).walk().any(|arg| arg.as_region().is_some())
                    && check.expr_adjustments(tail).is_empty() =>
            {
                (guard, Some(name.name), false)
            }
            E::MethodCall(_, receiver, [], _) => {
                let method = check.type_dependent_def_id(tail.hir_id)?;
                match tcx.item_name(method).as_str() {
                    "len" | "is_some" => (receiver, None, false),
                    "is_empty" | "is_none" => (receiver, None, true),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let (place, borrowed) = match receiver.kind {
            E::Field(..) => (receiver, false),
            E::MethodCall(_, place, [], _) => {
                let borrow = check.type_dependent_def_id(receiver.hir_id)?;
                if tcx.item_name(borrow).as_str() != "borrow"
                    || tcx.trait_of_assoc(borrow).is_some()
                    || !tcx.is_diagnostic_item(
                        sym::RefCell,
                        tcx.type_of(tcx.impl_of_assoc(borrow)?)
                            .instantiate_identity()
                            .skip_normalization()
                            .ty_adt_def()?
                            .did(),
                    )
                {
                    return None;
                }
                (place, true)
            }
            _ => return None,
        };
        let E::Field(base, name) = place.kind else {
            return None;
        };
        let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = owner.ty_adt_def()?;
        if !local_path(base, binding)
            || check.expr_ty_adjusted(base) != owner
            || !def.is_struct()
            || !def.did().is_local()
        {
            return None;
        }
        let field = def.non_enum_variant().fields[check.field_index(place.hir_id)].did;
        let mut payload = check.expr_ty(place);
        // A view is shared by all instantiations of the owner. Never infer
        // the representation of a type parameter from a specialized impl.
        if tcx
            .type_of(field)
            .instantiate_identity()
            .skip_normalization()
            != payload
        {
            return None;
        }
        if borrowed {
            let cell_ty = self.rc_target(payload).unwrap_or(payload);
            if cell_ty != payload && def.non_enum_variant().fields.len() == 1 {
                // Single-field Rc wrappers use the identity or payload ABI.
                return None;
            }
            let ty::Adt(cell, args) = *cell_ty.kind() else {
                return None;
            };
            if !tcx.is_diagnostic_item(sym::RefCell, cell.did()) {
                return None;
            }
            payload = args.type_at(0);
        }
        let projection = if let Some(member) = member {
            let ty::Adt(state, args) = *payload.kind() else {
                return None;
            };
            if !borrowed
                || check.expr_ty_adjusted(receiver) != payload
                || !state.is_struct()
                || !args.is_empty()
                || !state.did().is_local()
                || state.has_dtor(tcx)
            {
                return None;
            }
            Projection::Member(state.did(), member)
        } else {
            let method = check.type_dependent_def_id(tail.hir_id)?;
            if borrowed && self.is_option_method(method) && self.option_payload(payload).is_some() {
                Projection::Presence
            } else if self.collection_method(payload, method) {
                if borrowed {
                    Projection::BorrowedLength
                } else {
                    Projection::Length
                }
            } else {
                return None;
            }
        };
        Some(FieldSummary {
            owner: def.did(),
            field,
            name: name.name,
            projection,
            inverted,
            arms: Vec::new(),
        })
    }
}
