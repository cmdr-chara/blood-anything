use super::{Lower, block};
use crate::types::{array_len, ident};
use hir::{Expr, ExprKind as E, Mutability, UnOp};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeckResults};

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

fn maybe_uninit_u8<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    matches!(
        ty.kind(),
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::MaybeUninit)
                && args.type_at(0) == tcx.types.u8
    )
}

fn raw_slice_element<'tcx>(ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::RawPtr(pointee, mutability) = ty.kind() else {
        return None;
    };
    if mutability.is_mut() {
        return None;
    }
    let ty::Slice(element) = pointee.kind() else {
        return None;
    };
    Some(*element)
}

// `&*(uninit as *const [MaybeUninit<u8>] as *const [u8])` is the
// layout-preserving slice reinterpretation guaranteed by MaybeUninit.  Blood
// represents initialization explicitly as Option<u8>, so the memory view
// itself cannot be borrowed; callers lower it as a checked byte copy.  Only a
// shared original slice and a chain of shared raw-slice casts are accepted.
pub(crate) fn uninit_byte_slice_cast_parts<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    mut cursor: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Vec<hir::HirId>)> {
    let mut casts = Vec::new();
    let mut changed = false;
    loop {
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::Cast(inner, _) = cursor.kind else {
            break;
        };
        casts.push(cursor.hir_id);
        let output = raw_slice_element(check.expr_ty(cursor))?;
        let input = raw_slice_element(check.expr_ty(inner));
        if input.is_none() {
            // The first cast may come directly from a shared slice reference.
            if !matches!(
                check.expr_ty(inner).kind(),
                ty::Ref(_, pointee, Mutability::Not)
                    if matches!(pointee.kind(), ty::Slice(_))
            ) {
                return None;
            }
        } else if input == Some(output) {
            // A same-type raw-pointer cast carries no additional meaning.
        } else if input.is_some_and(|input| maybe_uninit_u8(tcx, input))
            && output == tcx.types.u8
        {
            changed = true;
        } else {
            return None;
        }
        cursor = inner;
    }
    if !changed {
        return None;
    }
    let ty::Ref(_, pointee, Mutability::Not) = check.expr_ty(cursor).kind() else {
        return None;
    };
    let ty::Slice(element) = pointee.kind() else {
        return None;
    };
    maybe_uninit_u8(tcx, *element).then_some((cursor, casts))
}

pub(crate) fn uninit_byte_slice_cast_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    cursor: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
    uninit_byte_slice_cast_parts(tcx, check, cursor).map(|(source, _)| source)
}

pub(crate) fn uninit_byte_slice_reborrow_parts<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Vec<hir::HirId>)> {
    let ty::Ref(_, result_pointee, Mutability::Not) = check.expr_ty(expr).kind() else {
        return None;
    };
    if !matches!(result_pointee.kind(), ty::Slice(element) if *element == tcx.types.u8) {
        return None;
    }
    let E::AddrOf(hir::BorrowKind::Ref, Mutability::Not, deref) = expr.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, cursor) = deref.kind else {
        return None;
    };
    uninit_byte_slice_cast_parts(tcx, check, cursor)
}

pub(crate) fn uninit_byte_slice_reborrow<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
    uninit_byte_slice_reborrow_parts(tcx, check, expr).map(|(source, _)| source)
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
