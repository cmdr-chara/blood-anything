//! A length snapshot has one meaning per input type. The host observes the
//! collection under a single try_borrow, without copying its keys or values.
use super::{E, Types, getter_tail, ident, local_path};
use crate::types::result_parts;
use hir::def::DefKind;
use rustc_middle::ty::{self, Ty};
use rustc_span::sym;

pub struct CollectionRead {
    empty: bool,
    conflict: Option<String>,
}

impl CollectionRead {
    pub fn render(&self, input: &str, error: Option<&str>) -> Result<String, String> {
        let value = if self.empty {
            "baCount == 0u64"
        } else {
            "baCount"
        };
        let conflict = match (&self.conflict, error) {
            (None, None) => "{ assert false }".to_owned(),
            (Some(variant), Some(wrapper)) => format!("fail {wrapper} {{ value: .{variant} }}"),
            _ => return Err("unsupported Rc collection error representation".into()),
        };
        Ok(format!(
            "{{\n    match {input} {{ .Some(baCount) => {value}, .None => {conflict} }}\n}}"
        ))
    }
}

impl<'tcx> Types<'tcx> {
    fn counted_collection(&self, ty: Ty<'tcx>) -> bool {
        let Some(def) = ty.ty_adt_def() else {
            return false;
        };
        let id = def.did();
        !id.is_local()
            && (self.tcx.is_diagnostic_item(sym::Vec, id)
                || matches!(
                    self.tcx.def_path_str(id).as_str(),
                    "std::collections::HashMap"
                        | "std::collections::HashSet"
                        | "std::collections::BTreeMap"
                        | "std::collections::BTreeSet"
                        | "indexmap::map::IndexMap"
                        | "indexmap::IndexMap"
                ))
    }

    pub(super) fn collection_method(&self, collection: Ty<'tcx>, method: super::DefId) -> bool {
        let tcx = self.tcx;
        tcx.trait_of_assoc(method).is_none()
            && self.counted_collection(collection)
            && tcx.impl_of_assoc(method).is_some_and(|id| {
                tcx.type_of(id)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()
                    == collection.ty_adt_def()
            })
    }

    pub fn rc_collection(&self, body: &'tcx hir::Body<'tcx>) -> Option<CollectionRead> {
        let (binding, tail) = getter_tail(body)?;
        let tcx = self.tcx;
        let check = tcx.typeck_body(body.id());
        let (tail, error) = if let E::Call(ctor, [value]) = tail.kind {
            // Evaluating a block that yields the constructor could have effects.
            if !matches!(ctor.kind, E::Path(_)) {
                return None;
            }
            let ty::FnDef(id, _) = *check.expr_ty(ctor).kind() else {
                return None;
            };
            if !matches!(tcx.def_kind(id), DefKind::Ctor(..))
                || !tcx.is_lang_item(tcx.parent(id), crate::LangItem::ResultOk)
            {
                return None;
            }
            (value, Some(result_parts(tcx, check.expr_ty(tail))?.1))
        } else {
            (tail, None)
        };
        let E::MethodCall(_, field, [], _) = tail.kind else {
            return None;
        };
        let E::Field(guard, _) = field.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(tail.hir_id)?;
        let empty = match tcx.item_name(method).as_str() {
            "len" => false,
            "is_empty" => true,
            _ => return None,
        };
        let collection = check.expr_ty(field);
        // Resolve the inherent operation on the actual field. A Deref or
        // extension trait with a similarly named method may run user code.
        if !self.collection_method(collection, method) {
            return None;
        }
        let (payload, conflict) = if let Some(error) = error {
            let (payload, variant) = self.checked_borrow(check, binding, guard, error)?;
            (payload, Some(variant))
        } else {
            (self.rc_borrow(body, binding, guard, "borrow")?.1, None)
        };
        let ty::Adt(def, args) = *payload.kind() else {
            return None;
        };
        if !def.is_struct() || check.expr_ty_adjusted(guard) != payload {
            return None;
        }
        // Two collection fields would need separate selectors at the boundary.
        let count = def
            .all_fields()
            .filter(|f| self.counted_collection(f.ty(tcx, args).skip_normalization()))
            .count();
        (count == 1).then_some(CollectionRead { empty, conflict })
    }

    // Follow a local accessor only when its entire body is a RefCell
    // try_borrow with a constant error mapping. No user conversion, custom
    // Deref or closure effects may disappear when the host takes a snapshot.
    fn checked_borrow(
        &self,
        check: &ty::TypeckResults<'tcx>,
        binding: hir::HirId,
        guard: &'tcx hir::Expr<'tcx>,
        error: Ty<'tcx>,
    ) -> Option<(Ty<'tcx>, String)> {
        let tcx = self.tcx;
        let E::Match(head, _, hir::MatchSource::TryDesugar(_)) = guard.kind else {
            return None;
        };
        let E::Call(_, [call]) = head.kind else {
            return None;
        };
        let E::MethodCall(_, receiver, [], _) = call.kind else {
            return None;
        };
        let id = check.type_dependent_def_id(call.hir_id)?;
        if !local_path(receiver, binding)
            || !self.rc_identity_input(check.expr_ty(receiver))
            || check.expr_ty_adjusted(receiver).peel_refs() != check.expr_ty(receiver).peel_refs()
            || tcx.trait_of_assoc(id).is_some()
            || result_parts(tcx, check.expr_ty(call))?.1 != error
            || !error.ty_adt_def()?.is_enum()
        {
            return None;
        }
        let accessor = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let (this, tail) = getter_tail(accessor)?;
        let E::MethodCall(_, borrow, [map], _) = tail.kind else {
            return None;
        };
        let types = tcx.typeck_body(accessor.id());
        let method = types.type_dependent_def_id(tail.hir_id)?;
        let result = types.expr_ty(borrow).ty_adt_def()?;
        if result_parts(tcx, types.expr_ty(borrow)).is_none()
            || tcx.trait_of_assoc(method).is_some()
            || tcx.item_name(method).as_str() != "map_err"
            || tcx
                .type_of(tcx.impl_of_assoc(method)?)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()?
                != result
        {
            return None;
        }
        let (_, payload) = self.rc_borrow(accessor, this, borrow, "try_borrow")?;
        let E::Closure(closure) = map.kind else {
            return None;
        };
        let value = tcx.hir_body(closure.body).value;
        let E::Path(ref path) = value.kind else {
            return None;
        };
        let ctor = types.qpath_res(path, value.hir_id).opt_def_id()?;
        if !matches!(tcx.def_kind(ctor), DefKind::Ctor(..)) || types.expr_ty(value) != error {
            return None;
        }
        let variant = tcx.parent(ctor);
        if tcx.def_kind(variant) != DefKind::Variant
            || tcx.parent(variant) != error.ty_adt_def()?.did()
        {
            return None;
        }
        Some((payload, ident(tcx.item_name(variant))))
    }
}
