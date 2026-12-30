//! A shared projection of one variant can travel as an optional snapshot.
//! The owner and all other payloads stay in Rust. A separate slot for each
//! variant keeps the existing discriminant available for tag-only readers.
use super::*;

pub(super) struct Payload {
    pub owner: DefId,
    pub field: DefId,
    pub name: Symbol,
    pub ty: String,
}

impl<'tcx> Types<'tcx> {
    pub(super) fn payload_getter(&self, body: &'tcx hir::Body<'tcx>) -> Option<Payload> {
        let (binding, tail) = getter_tail(body)?;
        let E::Match(input, [yes, no], hir::MatchSource::Normal) = tail.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = input.kind else {
            return None;
        };
        let E::Field(base, _) = place.kind else {
            return None;
        };
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let ty::Ref(_, owner, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = owner.ty_adt_def()?;
        if !def.is_struct()
            || !def.did().is_local()
            || !local_path(base, binding)
            || check.expr_ty_adjusted(base) != owner
            || !check.expr_adjustments(place).is_empty()
            || !check.expr_adjustments(input).is_empty()
            || yes.guard.is_some()
            || no.guard.is_some()
            || !matches!(no.pat.kind, PatKind::Wild)
        {
            return None;
        }
        let index = check.field_index(place.hir_id);
        let field = def.non_enum_variant().fields[index].did;
        let kind = check.expr_ty(place);
        let ty::Adt(enumeration, args) = *kind.kind() else {
            return None;
        };
        if !enumeration.is_enum()
            || !args.is_empty()
            || tcx
                .type_of(field)
                .instantiate_identity()
                .skip_normalization()
                != kind
        {
            return None;
        }
        let PatKind::TupleStruct(ref path, [inner], dots) = yes.pat.kind else {
            return None;
        };
        let PatKind::Binding(_, key, _, None) = inner.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, yes.pat.hir_id) else {
            return None;
        };
        let variant = enumeration
            .variants()
            .iter()
            .find(|v| v.def_id == tcx.parent(ctor))?;
        if dots.as_opt_usize().is_some() || variant.fields.len() != 1 {
            return None;
        }
        let E::Call(fun, [arg]) = yes.body.kind else {
            return None;
        };
        let constructor = |expr: &hir::Expr<'tcx>, expected| {
            let E::Path(ref path) = expr.kind else {
                return false;
            };
            matches!(check.qpath_res(path, expr.hir_id), Res::Def(DefKind::Ctor(..), id)
                if tcx.is_lang_item(tcx.parent(id), expected))
        };
        if !constructor(fun, LangItem::OptionSome)
            || !constructor(no.body, LangItem::OptionNone)
            || !local_path(arg, key)
        {
            return None;
        }
        let ty::Ref(_, stored, hir::Mutability::Not) = *check.expr_ty(arg).kind() else {
            return None;
        };
        let payload = match *stored.kind() {
            ty::Adt(box_def, args) if box_def.is_box() && self.global_allocator(args) => {
                args.type_at(0)
            }
            _ => stored,
        };
        let output = self.option_payload(check.expr_ty(tail))?;
        if !matches!(*output.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == payload)
            || !matches!(*check.expr_ty_adjusted(arg).kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == payload)
            || payload.has_non_region_param()
            || payload.walk().any(|part| part.as_region().is_some())
            || !self.slice_snapshot_element(payload)
        {
            return None;
        }
        let name = Symbol::intern(&format!("baVariant_{}_{}", index.as_u32(), variant.name));
        if def.all_fields().any(|f| ident(f.name) == ident(name)) {
            return None;
        }
        Some(Payload {
            owner: def.did(),
            field,
            name,
            ty: self.signature_type(check.expr_ty(tail)).ok()?,
        })
    }
}
