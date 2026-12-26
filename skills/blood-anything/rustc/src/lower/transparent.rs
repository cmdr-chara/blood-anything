use super::{Lower, block};
use crate::types::{array_len, ident};
use hir::{Expr, ExprKind as E};
use rustc_middle::ty::{self, Ty, TyCtxt};

#[derive(Clone, Copy)]
pub(super) struct TransparentArray<'tcx> {
    pub wrapper: Ty<'tcx>,
    pub element: Ty<'tcx>,
    pub field: rustc_span::Symbol,
    pub width: u64,
}

// A repr(transparent) struct whose only field is a fixed array has exactly
// the array's layout. A pointer to that many contiguous elements can
// therefore be viewed as the wrapper. Blood cannot express the memory
// reinterpretation, but it can copy the same elements into the same typed
// value; for plain Copy elements this is observationally identical to a
// shared read of the cast reference.
pub(super) fn transparent_array<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
) -> Option<TransparentArray<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if !def.repr().transparent() || !def.is_struct() || def.has_dtor(tcx) {
        return None;
    }
    let variant = def.non_enum_variant();
    if variant.fields.len() != 1 {
        return None;
    }
    let field = variant.fields.iter().next()?;
    let field_ty = tcx
        .type_of(field.did)
        .instantiate(tcx, args)
        .skip_normalization();
    let ty::Array(element, len) = field_ty.kind() else {
        return None;
    };
    let width = array_len(tcx, *len)?;
    (width > 0 && width <= 64).then_some(TransparentArray {
        wrapper: ty,
        element: *element,
        field: field.name,
        width,
    })
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // Recognize `*(slice.as_ptr() as *const Wrapper)` by its memory
    // operation, not by any enclosing function. The inherent slice method,
    // both raw-pointer mutabilities and the transparent field layout carry
    // the semantics.
    fn transparent_slice_cast(
        &self,
        cast: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, TransparentArray<'tcx>)> {
        let E::Cast(inner, _) = cast.kind else {
            return None;
        };
        let ty::RawPtr(pointee, cast_mutability) = self.check.expr_ty(cast).kind() else {
            return None;
        };
        if cast_mutability.is_mut() {
            return None;
        }
        let layout = transparent_array(self.tcx, *pointee)?;
        let mut cursor = inner;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::MethodCall(_, receiver, [], _) = cursor.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(cursor.hir_id)?;
        // Only the inherent shared slice pointer is an immutable snapshot:
        // another as_ptr method, a mutable raw pointer, or a different pointee
        // can carry writes or unrelated memory rather than the array field.
        if self.tcx.item_name(method).as_str() != "as_ptr" {
            return None;
        }
        let Some(imp) = self.tcx.impl_of_assoc(method) else {
            return None;
        };
        if self.tcx.impl_opt_trait_ref(imp).is_some() {
            return None;
        }
        let impl_self = self
            .tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization();
        if !impl_self.is_slice() {
            return None;
        }
        let ty::RawPtr(pointed_element, pointer_mutability) = self.check.expr_ty(cursor).kind()
        else {
            return None;
        };
        if pointer_mutability.is_mut() || *pointed_element != layout.element {
            return None;
        }
        let ty::Slice(element) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return None;
        };
        if *element != layout.element || !self.program.types.is_copy(layout.element) {
            return None;
        }
        Some((receiver, layout))
    }

    pub(super) fn transparent_slice_value(
        &mut self,
        cast: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((receiver, layout)) = self.transparent_slice_cast(cast) else {
            return Ok(None);
        };
        let source = self.unique_local(format!(
            "baTransparent{}",
            cast.hir_id.local_id.as_u32()
        ));
        let source_code = self.expr(receiver)?;
        let element = self.ty(layout.element)?;
        let wrapper = self.ty(layout.wrapper)?;
        let values = (0..layout.width)
            .map(|index| format!("{source}[{index}]"))
            .collect::<Vec<_>>()
            .join(", ");
        Ok(Some(block(&[
            format!("let {source}: [{element}] = {source_code}"),
            format!(
                "{wrapper} {{ {}: [{values}] }}",
                ident(layout.field)
            ),
        ])))
    }
}
