use super::{ByteBufferCast, Lower, block};
use crate::types::{array_len, ident};
use hir::{Expr, ExprKind as E, Mutability, UnOp};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::def_id::DefId;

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
    fn strip_transparent_trivial<'e>(mut expr: &'e Expr<'tcx>) -> &'e Expr<'tcx> {
        loop {
            match expr.kind {
                E::DropTemps(inner) | E::Use(inner, _) => expr = inner,
                E::Block(block, _) if block.stmts.is_empty() && block.expr.is_some() => {
                    expr = block.expr.unwrap();
                }
                _ => return expr,
            }
        }
    }

    // A structural array or slice place whose evaluation has no effect.
    // Field projection through references to structs is built-in; custom
    // overloaded dereferences, indexing and method calls are rejected because
    // their effects would move from pointer construction to the later use.
    fn byte_buffer_place(&self, expr: &'tcx Expr<'tcx>) -> bool {
        match expr.kind {
            E::Path(_) => true,
            E::Field(base, _) => {
                let owner = self.check.expr_ty(base).peel_refs();
                matches!(owner.kind(), ty::Adt(def, _) if def.is_struct())
                    && self.byte_buffer_place(base)
            }
            E::DropTemps(inner) | E::Use(inner, _) => self.byte_buffer_place(inner),
            _ => false,
        }
    }

    // Prove the raw-pointer chain `slice.as_mut_ptr().cast::<P>()`, where
    // `P` is an associated type whose every closed-world implementation is a
    // fixed array of genuine MaybeUninit<u8>. The cast itself is only a
    // provenance fact: no Blood value represents the raw pointer.
    pub(super) fn byte_buffer_cast_parts(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<ByteBufferCast<'tcx>> {
        let expr = Self::strip_transparent_trivial(expr);
        let E::MethodCall(segment, cast_input, [], _) = expr.kind else {
            return None;
        };
        let cast = self.check.type_dependent_def_id(expr.hir_id)?;
        if !self
            .tcx
            .is_diagnostic_item(rustc_span::sym::ptr_cast, cast)
        {
            return None;
        }
        let ty::RawPtr(pointee, Mutability::Mut) = self.check.expr_ty(expr).kind() else {
            return None;
        };
        // A specialized instance normalizes the expression type to the
        // concrete array, while the checked generic argument still records
        // the projection written in Rust. Use that typed HIR argument as the
        // identity proof and require its instantiation to be exactly the
        // pointee rustc selected for this cast.
        let args = segment.args?;
        let [hir::GenericArg::Type(written_ty)] = args.args else {
            return None;
        };
        let written = self.check.raw.node_type(written_ty.hir_id);
        let ty::Alias(_, alias) = written.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return None;
        };
        if self.check.instantiate(written) != *pointee {
            return None;
        }
        let owner = self.tcx.parent(assoc);
        self.program.types.byte_assoc_array_impls(owner, assoc)?;

        let cast_input = Self::strip_transparent_trivial(cast_input);
        let E::MethodCall(_, source, [], _) = cast_input.kind else {
            return None;
        };
        let as_mut_ptr = self.check.type_dependent_def_id(cast_input.hir_id)?;
        if !self.inherent_slice_method(as_mut_ptr, &["as_mut_ptr"]) {
            return None;
        }
        let ty::RawPtr(element, Mutability::Mut) = self.check.expr_ty(cast_input).kind() else {
            return None;
        };
        if !crate::types::maybe_uninit_u8(self.tcx, *element) {
            return None;
        }
        let ty::Ref(_, adjusted_pointee, Mutability::Mut) =
            self.check.expr_ty_adjusted(source).kind()
        else {
            return None;
        };
        let ty::Slice(adjusted_element) = adjusted_pointee.kind() else {
            return None;
        };
        if *adjusted_element != *element || !self.byte_buffer_place(source) {
            return None;
        }
        Some(ByteBufferCast {
            source,
            owner,
            assoc,
        })
    }

    // The only supported use of that provenance is the unique direct mutable
    // reborrow `&mut *ptr` feeding a trait operation whose formal input is
    // the proven associated buffer type. Removing the entry makes a second
    // use of the raw pointer fail conservatively instead of aliasing a view.
    pub(super) fn byte_buffer_cast_place(&mut self, expr: &'tcx Expr<'tcx>) -> Option<String> {
        let expr = Self::strip_transparent_trivial(expr);
        let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, deref) = expr.kind else {
            return None;
        };
        let deref = Self::strip_transparent_trivial(deref);
        let E::Unary(UnOp::Deref, pointer) = deref.kind else {
            return None;
        };
        let pointer = Self::strip_transparent_trivial(pointer);
        let E::Path(ref path) = pointer.kind else {
            return None;
        };
        let hir::def::Res::Local(key) = self.check.qpath_res(path, pointer.hir_id) else {
            return None;
        };
        let cast = self.byte_buffer_casts.remove(&key)?;
        self.expr(cast.source).ok()
    }

    fn byte_buffer_cast_arg(&mut self, expr: &'tcx Expr<'tcx>) -> Option<String> {
        self.byte_buffer_cast_place(expr)
            .map(|source| format!("({source})[..]"))
    }


    // A statically resolved impl method may receive the concrete associated
    // buffer type rather than the projection seen by the generic caller.
    // Recover the rustc identity from the impl trait and require the formal
    // mutable input to be exactly that normalized associated array.
    pub(super) fn direct_byte_buffer_width(&self, method: DefId, formal: Ty<'tcx>) -> Option<u64> {
        let tcx = self.tcx;
        let imp = tcx.impl_of_assoc(method)?;
        if !matches!(tcx.def_kind(imp), hir::def::DefKind::Impl { of_trait: true }) {
            return None;
        }
        let tr = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
        let owner = tr.def_id;
        let implementor = tr.self_ty();
        if implementor.has_non_region_param() {
            return None;
        }
        let formal = tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::fully_monomorphized(),
                ty::Unnormalized::new_wip(formal),
            )
            .unwrap_or(formal);
        let ty::Ref(_, pointee, Mutability::Mut) = formal.kind() else {
            return None;
        };
        let ty::Array(element, len) = pointee.kind() else {
            return None;
        };
        if !crate::types::maybe_uninit_u8(tcx, *element) {
            return None;
        }
        let width = array_len(tcx, *len)?;
        for item in tcx.associated_items(owner).in_definition_order() {
            if !matches!(item.kind, ty::AssocKind::Type { .. }) {
                continue;
            }
            let projection = Ty::new_projection(tcx, ty::IsRigid::No, item.def_id, [implementor]);
            let normalized = tcx
                .try_normalize_erasing_regions(
                    ty::TypingEnv::fully_monomorphized(),
                    ty::Unnormalized::new_wip(projection),
                )
                .ok()?;
            if normalized == *pointee
                && self
                    .program
                    .types
                    .byte_assoc_array_impls(owner, item.def_id)
                    .is_some()
            {
                return Some(width);
            }
        }
        None
    }

    pub(super) fn byte_buffer_projection(&self, ty: Ty<'tcx>) -> Option<(DefId, DefId)> {
        let ty::Ref(_, pointee, Mutability::Mut) = ty.kind() else {
            return None;
        };
        let ty::Alias(_, alias) = pointee.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return None;
        };
        let owner = self.tcx.parent(assoc);
        self.program
            .types
            .byte_assoc_array_impls(owner, assoc)
            .map(|_| (owner, assoc))
    }

    // Reborrow a proven associated byte buffer as the witness ABI's mutable
    // byte slice. A direct fixed-array reborrow uses the same contiguous
    // memory; the raw-pointer form must carry the provenance recorded at its
    // let binding.
    pub(super) fn byte_buffer_operation_arg(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        formal: bool,
    ) -> Result<Option<String>, String> {
        if !formal && self.byte_buffer_projection(self.check.expr_ty(expr)).is_none() {
            return Ok(None);
        }
        if let Some(code) = self.byte_buffer_cast_arg(expr) {
            return Ok(Some(code));
        }
        let expr = Self::strip_transparent_trivial(expr);
        let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, place) = expr.kind else {
            return Err("associated byte buffer argument".into());
        };
        let place = Self::strip_transparent_trivial(place);
        if !self.byte_buffer_place(place) {
            return Err("associated byte buffer place".into());
        }
        let code = self.expr(place)?;
        Ok(Some(format!("({code})[..]")))
    }

}
