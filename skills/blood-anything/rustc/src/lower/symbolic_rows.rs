//! Named views of const-generic array chunks. Blood has no array type of
//! symbolic width, so keep row indices separate from scalar storage.
use super::*;

#[derive(Clone)]
pub(super) struct Rows {
    source: String,
    offset: String,
    width: String,
    pub(super) len: String,
    mutable: bool,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn symbolic_rows_binding(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind else {
            return Ok(false);
        };
        let ty::Ref(_, slice, mode) = *self.check.pat_ty(pat).kind() else {
            return Ok(false);
        };
        let ty::Slice(row) = *slice.kind() else {
            return Ok(false);
        };
        let ty::Array(element, size) = *row.kind() else {
            return Ok(false);
        };
        if !matches!(size.kind(), ty::ConstKind::Param(_))
            || !(matches!(element.kind(), ty::Param(_)) || scalar_default(element).is_some())
            || wide_int(element)
        {
            return Ok(false);
        }
        let mutable = mode == hir::Mutability::Mut;
        let method = if mutable {
            "as_chunks_mut"
        } else {
            "as_chunks"
        };
        if let Some((base, param)) = self.symbolic_array_chunks(init, method) {
            let suffix = key.local_id.as_u32();
            let width = self.unique_local(format!("baRowWidth{suffix}"));
            let len = self.unique_local(format!("baRowCount{suffix}"));
            let (source, count, offset) = if mutable {
                self.mutable_array_chunk_owner(base)?
                    .ok_or("symbolic row owner")?
            } else {
                let source = self.unique_local(format!("baRowData{suffix}"));
                lines.push(format!(
                    "let {source}: [{}] = {}",
                    self.ty(element)?,
                    self.expr(base)?
                ));
                let count = format!("{source}.len()");
                (source, count, None)
            };
            lines.push(format!("let {width}: u64 = {}", self.const_param(param)?));
            lines.push(format!("assert {width} > 0"));
            lines.push(format!("let {len}: u64 = {count} / {width}"));
            self.symbolic_rows.insert(
                key,
                Rows {
                    source,
                    offset: offset.unwrap_or_else(|| "0u64".into()),
                    width,
                    len,
                    mutable,
                },
            );
            return Ok(true);
        }
        if let E::AddrOf(hir::BorrowKind::Ref, _, inner) = init.kind
            && let Some(view) = self.symbolic_row_view(inner, lines)?
            && view.mutable == mutable
        {
            self.symbolic_rows.insert(key, view);
            return Ok(true);
        }
        Ok(false)
    }

    // Every intermediate slice has its own bounds check. In particular a
    // subrange cannot reach a partial row at the end of the scalar storage.
    pub(super) fn symbolic_row_view(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<Rows>, String> {
        if self.symbolic_rows.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.expr_local(expr) {
            return Ok(self.symbolic_rows.get(&id).cloned());
        }
        let E::Index(base, range, _) = expr.kind else {
            return Ok(None);
        };
        if !self.check.expr_ty(expr).is_slice() {
            return Ok(None);
        }
        let Some(mut rows) = self.symbolic_row_view(base, lines)? else {
            return Ok(None);
        };
        let (start, end) = self
            .checked_edit_range_with_len(range, lines, &rows.len)?
            .ok_or("symbolic row bounds")?;
        rows.offset = format!("({} + {start} * {})", rows.offset, rows.width);
        rows.len = format!("({end} - {start})");
        Ok(Some(rows))
    }

    pub(super) fn write_symbolic_rows(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        argument: &'tcx Expr<'tcx>,
        fill: bool,
    ) -> Result<Option<String>, String> {
        let mut lines = Vec::new();
        let Some(dst) = self.symbolic_row_view(receiver, &mut lines)? else {
            return Ok(None);
        };
        let ty::Slice(row) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return Err("symbolic row destination".into());
        };
        let ty::Array(element, _) = *row.kind() else {
            return Err("symbolic row element".into());
        };
        if !dst.mutable {
            return Err("immutable row destination".into());
        }
        // A fill reads a whole copied array before the first write. Only
        // immutable sources are accepted, so the lanes stay stable.
        let (source, last) = if fill {
            let E::Unary(UnOp::Deref, unwrap) = argument.kind else {
                return Err("symbolic row fill value".into());
            };
            let E::MethodCall(_, endpoint, [], _) = unwrap.kind else {
                return Err("symbolic row fill unwrap".into());
            };
            let E::MethodCall(_, source, [], _) = endpoint.kind else {
                return Err("symbolic row endpoint".into());
            };
            let Some(method) = self.check.type_dependent_def_id(endpoint.hir_id) else {
                return Err("symbolic row method".into());
            };
            if !self.inherent_slice_method(method, &["first", "last"])
                || !self
                    .check
                    .type_dependent_def_id(unwrap.hir_id)
                    .is_some_and(|id| self.is_option_unwrap(id))
            {
                return Err("symbolic row endpoint".into());
            }
            (source, self.tcx.item_name(method).as_str() == "last")
        } else {
            (argument, false)
        };
        let Some(src) = self.symbolic_row_view(source, &mut lines)? else {
            return Err("symbolic row source".into());
        };
        if src.mutable
            || !matches!(self.check.expr_ty(source).peel_refs().kind(), ty::Slice(item) if item == row)
        {
            return Err("incompatible symbolic rows".into());
        }
        let at = self.unique_local("baRow".into());
        let lane = self.unique_local("baLane".into());
        let src_at = if fill {
            lines.push(format!("assert {} > 0", src.len));
            if last {
                format!("({} - 1)", src.len)
            } else {
                "0u64".into()
            }
        } else {
            lines.push(format!("assert {} == {}", src.len, dst.len));
            at.clone()
        };
        let input = format!(
            "{}[{} + {src_at} * {} + {lane}]",
            src.source, src.offset, src.width
        );
        let slot = format!(
            "{}[{} + {at} * {} + {lane}]",
            dst.source, dst.offset, dst.width
        );
        let generic = matches!(element.kind(), ty::Param(_));
        let copy = if generic {
            format!("{}.copy_value({input})", self.copy_witness(element)?)
        } else {
            input.clone()
        };
        // Array clone_from visits lanes in order. Even Copy elements may
        // override it. The final row receives the moved fill value.
        let write = if generic && fill {
            let clone = self
                .clone_from_witness(element)
                .ok_or("row Clone witness")?;
            format!(
                "if {at} + 1 < {} {{ {clone}.clone_from(mut {slot}, {input}) }} else {{ {slot} = {copy} }}",
                dst.len
            )
        } else {
            format!("{slot} = {copy}")
        };
        lines.push(format!(
            "for {at} in 0u64..{} {{ for {lane} in 0u64..{} {{ {write} }} }}",
            dst.len, dst.width
        ));
        lines.push("()".into());
        Ok(Some(block(&lines)))
    }
}
