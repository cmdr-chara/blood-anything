//! Project lengths, presence flags or scalar fields of an otherwise hidden field.
//! Each RefCell carries its own borrow outcome in the host view.
use super::{DefId, E, Symbol, Types, getter_tail, ident, local_path};
use hir::{PatKind, def::{DefKind, Res}};
use rustc_ast::LitKind;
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

pub struct FieldSummary {
    owner: DefId,
    pub(super) field: DefId,
    name: Symbol,
    pub(super) projection: Projection,
    inverted: bool,
    variants: Vec<usize>,
}

impl FieldSummary {
    pub fn render(&self, input: &str) -> String {
        let field = format!("{input}.{}", ident(self.name));
        let value = match self.projection {
            Projection::Tag => {
                let tests = self.variants.iter()
                    .map(|index| format!("{field} == {index}u64"))
                    .collect::<Vec<_>>()
                    .join(" || ");
                return format!("{{\n    {tests}\n}}");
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
        format!("{{\n    {result}\n}}")
    }
}

impl<'tcx> Types<'tcx> {
    pub fn field_summary(&self, body: &'tcx hir::Body<'tcx>) -> Option<FieldSummary> {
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
                variants: Vec::new(),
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

    pub(super) fn summary_getter(&self, body: &'tcx hir::Body<'tcx>) -> Option<FieldSummary> {
        let (binding, tail) = getter_tail(body)?;
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        if let E::Match(input, [yes, no], hir::MatchSource::Normal) = tail.kind {
            // Only test the declaration-order index. A binding, guard or
            // payload pattern could observe data omitted from the view.
            if yes.guard.is_some() || no.guard.is_some()
                || !matches!(no.pat.kind, PatKind::Wild)
                || !matches!(yes.body.kind, E::Lit(lit) if matches!(lit.node, LitKind::Bool(true)))
                || !matches!(no.body.kind, E::Lit(lit) if matches!(lit.node, LitKind::Bool(false)))
                || !check.expr_adjustments(input).is_empty()
            {
                return None;
            }
            let E::Field(base, name) = input.kind else { return None };
            let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
                return None;
            };
            let def = owner.ty_adt_def()?;
            if !def.is_struct() || !local_path(base, binding) || check.expr_ty_adjusted(base) != owner {
                return None;
            }
            let field = def.non_enum_variant().fields[check.field_index(input.hir_id)].did;
            let ty = check.expr_ty(input);
            let ty::Adt(kind, args) = *ty.kind() else { return None };
            if !kind.is_enum() || !args.is_empty()
                || tcx.type_of(field).instantiate_identity().skip_normalization() != ty
            {
                return None;
            }
            let patterns = match yes.pat.kind {
                PatKind::Or(parts) => parts,
                _ => std::slice::from_ref(yes.pat),
            };
            let mut variants = Vec::new();
            for pat in patterns {
                let resolution = match pat.kind {
                    PatKind::TupleStruct(ref path, fields, _)
                        if fields.iter().all(|p| matches!(p.kind, PatKind::Wild)) =>
                            check.qpath_res(path, pat.hir_id),
                    PatKind::Expr(expr) => {
                        let hir::PatExprKind::Path(ref path) = expr.kind else { return None };
                        check.qpath_res(path, expr.hir_id)
                    }
                    _ => return None,
                };
                let Res::Def(DefKind::Ctor(..), ctor) = resolution else { return None };
                let variant = tcx.parent(ctor);
                variants.push(kind.variants().iter().position(|v| v.def_id == variant)?);
            }
            return Some(FieldSummary {
                owner: def.did(), field, name: name.name, projection: Projection::Tag,
                inverted: false, variants,
            });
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
            variants: Vec::new(),
        })
    }
}
