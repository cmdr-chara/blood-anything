//! The pinned standard library copies Take<&mut R> to a freshly-created
//! Cursor<&mut [u8]> through a reusable read buffer. A proved byte limit
//! below the buffer capacity rules out a short write to the cursor.
use super::*;
use crate::program::builtin_reborrow;
use hir::Mutability::Mut;

type Node<'tcx> = &'tcx Expr<'tcx>;

impl<'tcx> Lower<'_, 'tcx> {
    fn copy_places(
        &self,
        src: Node<'tcx>,
        dst: Node<'tcx>,
    ) -> Option<(Node<'tcx>, DefId, u64, Node<'tcx>)> {
        let tcx = self.tcx;
        let E::AddrOf(hir::BorrowKind::Ref, Mut, take) = src.kind else {
            return None;
        };
        let E::MethodCall(_, by_ref, [limit], _) = take.kind else {
            return None;
        };
        let E::MethodCall(_, reader, [], _) = by_ref.kind else {
            return None;
        };
        let E::Lit(literal) = limit.kind else {
            return None;
        };
        let LitKind::Int(n, _) = literal.node else {
            return None;
        };
        let n = u64::try_from(n.get()).ok()?;
        let method = self.check.type_dependent_def_id(take.hir_id)?;
        let owner = tcx.trait_of_assoc(method)?;
        let reader_ty = self.check.expr_ty(reader);
        if method.is_local()
            || !matches!(tcx.crate_name(method.krate).as_str(), "core" | "alloc" | "std")
            || !crate::program::is_io_read(tcx, owner)
            || tcx.item_name(method).as_str() != "take"
            || !self.inherited_by_ref(by_ref, reader)
            || tcx.trait_of_assoc(self.check.type_dependent_def_id(by_ref.hir_id)?) != Some(owner)
            || !matches!(reader_ty.kind(), ty::Param(_))
            || !self.local_field_place(reader)
            || !self.builtin_projection(reader)
            || !matches!(self.check.node_args(take.hir_id).type_at(0).kind(),
                ty::Ref(_, t, Mut) if *t == reader_ty)
            || !builtin_reborrow(self.check.expr_adjustments(by_ref))
            || !self.check.expr_adjustments(take).is_empty()
            || !self.check.expr_adjustments(limit).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(src))
            || tcx
                .all_local_trait_impls(())
                .get(&owner)
                .into_iter()
                .flatten()
                .any(|&imp| {
                    tcx.associated_items(imp)
                        .in_definition_order()
                        .any(|item| item.name().as_str() == "read_buf")
                })
        {
            return None;
        }
        let E::AddrOf(hir::BorrowKind::Ref, Mut, cursor) = dst.kind else {
            return None;
        };
        let E::Call(ctor, [buffer]) = cursor.kind else {
            return None;
        };
        let E::Path(ref path) = ctor.kind else {
            return None;
        };
        let ty::FnDef(new, _) = *self.check.expr_ty(ctor).kind() else {
            return None;
        };
        let ty::Adt(def, args) = *self.check.expr_ty(cursor).kind() else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, Mut, slice) = buffer.kind else {
            return None;
        };
        let E::Index(out, range, _) = slice.kind else {
            return None;
        };
        let ty::Array(element, size) = *self.check.expr_ty(out).kind() else {
            return None;
        };
        let size = crate::types::array_len(tcx, size)?;
        if self.check.qpath_res(path, ctor.hir_id).opt_def_id() != Some(new)
            || new.krate != def.did().krate
            || !matches!(tcx.crate_name(new.krate).as_str(), "core" | "alloc" | "std")
            || tcx.item_name(new).as_str() != "new"
            || tcx.trait_of_assoc(new).is_some()
            || !matches!(tcx.def_path_str(def.did()).as_str(), "std::io::Cursor" | "core::io::Cursor")
            || tcx
                .type_of(tcx.impl_of_assoc(new)?)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                != Some(def)
            || !matches!(args.type_at(0).kind(), ty::Ref(_, t, Mut) if t.is_slice())
            || !builtin_reborrow(self.check.expr_adjustments(dst))
            || !self.check.expr_adjustments(cursor).is_empty()
            || !self.check.expr_adjustments(ctor).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(buffer))
            || !self.check.expr_adjustments(slice).is_empty()
            || !crate::program::object_reborrow(self.check.expr_adjustments(out))
            || !self.range_full(range)
            || element != tcx.types.u8
            || self.expr_local(out).is_none()
            || self.place_root(reader) == self.place_root(out)
            || n > size
            || n > 8192
        {
            return None;
        }
        Some((reader, owner, n, out))
    }

    pub(super) fn bounded_copy(
        &mut self,
        e: Node<'tcx>,
        id: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [src, dst] = args else { return Ok(None) };
        if id.is_local() || self.tcx.def_path_str(id) != "std::io::copy" {
            return Ok(None);
        }
        let Some((reader, owner, limit, dest)) = self.copy_places(src, dst) else {
            return Err("unsupported io::copy adapters".into());
        };
        if !matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc")
            || self.tcx.def_kind(id) != DefKind::Fn
        {
            return Err("nonstandard bounded copy".into());
        }
        let ty = self.check.expr_ty(reader);
        self.propagated_refs
            .borrow_mut()
            .push(ty::TraitRef::new(self.tcx, owner, [ty]));
        for place in [reader, dest] {
            if let Some(root) = self.origin(place) {
                self.effects.mutable.insert(root);
            }
        }
        let source = self.expr(reader)?;
        let target = self.expr(dest)?;
        let read = self.io_byte_read_operation(owner)?;
        let result = self.ty(self.check.expr_ty(e))?;
        self.std_results.insert(e.hir_id);
        let [scratch, used, view, count, i, error, status] = [
            "Buffer", "Used", "View", "Count", "Index", "Error", "Result",
        ]
        .map(|s| self.unique_local(format!("baCopy{s}{}", e.hir_id.local_id.as_u32())));
        // A short read only commits the bytes reported by Read. Backing
        // storage survives short reads and Interrupted, even if a reader
        // inspected or dirtied the remainder of the previous buffer.
        Ok(Some(format!(
            "{{
    let {scratch}: Vec<u8> = Vec.filled({limit}u64, 0u8)
    let {used} = 0u64
    let {status}: {result} = .Ok(0u64)
    while {used} < {limit}u64 {{
        let {view} = {scratch}.slice_mut(0u64, {limit}u64 - {used})
        match move {read}(mut {source}, mut {view}) {{
            .Ok({count}) => {{
                assert {count} <= {limit}u64 - {used}
                if {count} == 0u64 {{ break }}
                for {i} in 0u64..{count} {{ {target}[{used} + {i}] = {view}[{i}] }}
                {used} += {count}
                {status} = .Ok({used})
            }}
            .Err({error}) => {{
                if {error}.kind != .Interrupted {{ {status} = .Err(move {error}); break }}
            }}
        }}
    }}
    move {status}
}}"
        )))
    }
}
