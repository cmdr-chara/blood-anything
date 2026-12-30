use super::*;
use hir::intravisit::Visitor;

#[derive(Clone, Copy, PartialEq)]
struct Buffer {
    root: hir::HirId,
    field: Option<usize>,
}

#[derive(Clone)]
pub(super) struct ChunkOrigin<'tcx> {
    buffer: Buffer,
    tail: &'tcx Expr<'tcx>,
    relative: String,
}

// A shared slice stored in a mutable struct is a copyable reference.
// Borrow checking allows replacing the field even while the tail lives.
// Check every use of the parameter through the end of this top-level
// loop, including before the tail (an earlier alias could write later).
struct StableField<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    buffer: Buffer,
    stable: bool,
}

impl<'tcx> Visitor<'tcx> for StableField<'_, '_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if !self.stable {
            return;
        }
        let lower = self.lower;
        if let E::Field(root, _) = expr.kind
            && lower.expr_local(root) == Some(self.buffer.root)
        {
            if !lower.direct_field_root(root) {
                self.stable = false;
                return;
            }
            if Some(lower.check.field_index(expr.hir_id).as_usize()) != self.buffer.field {
                return;
            }
            // Only reads through the inherent shared slice API. In
            // particular, reject assignments, &mut, and pattern borrows.
            self.stable = match lower.tcx.hir_parent_iter(expr.hir_id).next() {
                Some((_, hir::Node::Expr(parent))) => match parent.kind {
                    E::Index(base, ..) => base.hir_id == expr.hir_id,
                    E::MethodCall(_, receiver, [], _) if receiver.hir_id == expr.hir_id => lower
                        .check
                        .type_dependent_def_id(parent.hir_id)
                        .is_some_and(|id| lower.inherent_slice_method(id, &["len", "as_ptr"])),
                    _ => false,
                },
                _ => false,
            };
            return;
        }
        if lower.expr_local(expr) == Some(self.buffer.root) || matches!(expr.kind, E::Closure(..)) {
            self.stable = false;
            return;
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn direct_field_root(&self, root: &Expr<'tcx>) -> bool {
        matches!(self.check.expr_ty(root).kind(), ty::Ref(_, inner, _)
            if inner.ty_adt_def().is_some_and(|def| def.is_struct()))
            && !self
                .check
                .expr_adjustments(root)
                .iter()
                .any(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
    }

    fn byte_buffer(&self, expr: &Expr<'tcx>) -> Option<Buffer> {
        if !matches!(self.check.expr_ty(expr).kind(), ty::Ref(_, inner, hir::Mutability::Not)
            if matches!(inner.kind(), ty::Slice(t) if *t == self.tcx.types.u8))
        {
            return None;
        }
        let (root, field) = match expr.kind {
            E::Field(root, _) if self.direct_field_root(root) => {
                (root, Some(self.check.field_index(expr.hir_id).as_usize()))
            }
            E::Path(_) => (expr, None),
            _ => return None,
        };
        self.fixed_local(root).then_some(Buffer {
            root: self.expr_local(root)?,
            field,
        })
    }

    fn stable_buffer(&self, buffer: Buffer, head: &'tcx Expr<'tcx>) -> bool {
        if buffer.field.is_none() {
            return true;
        }
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if !body.params.iter().any(|p| p.pat.hir_id == buffer.root) {
            return false;
        }
        let E::Block(block, _) = body.value.kind else {
            return false;
        };
        let mut scan = StableField {
            lower: self,
            buffer,
            stable: true,
        };
        for stmt in block.stmts {
            scan.visit_stmt(stmt);
            if let StmtKind::Expr(e) | StmtKind::Semi(e) = stmt.kind {
                let e = if let E::DropTemps(inner) = e.kind {
                    inner
                } else {
                    e
                };
                if matches!(e.kind, E::Match(scrutinee, _, MatchSource::ForLoopDesugar)
                    if scrutinee.hir_id == head.hir_id)
                {
                    return scan.stable;
                }
            }
        }
        false
    }

    pub(super) fn chunk_origin(
        &self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
    ) -> Option<ChunkOrigin<'tcx>> {
        let relative = self.chunk_starts.get(&source.hir_id)?;
        let PatKind::Binding(hir::BindingMode::NONE, _, _, None) = pat.kind else {
            return None;
        };
        let E::MethodCall(_, tail, [_], _) = source.kind else {
            return None;
        };
        let Buffer {
            root: tail_key,
            field: None,
        } = self.byte_buffer(tail)?
        else {
            return None;
        };
        let (_, hir::Node::LetStmt(local)) = self.tcx.hir_parent_iter(tail_key).next()? else {
            return None;
        };
        if !matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
                if id == tail_key)
            || !self.inherent_slice_method(
                self.check.type_dependent_def_id(source.hir_id)?,
                &["chunks_exact"],
            )
        {
            return None;
        }
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, view) = local.init?.kind else {
            return None;
        };
        let E::Index(base, range, _) = view.kind else {
            return None;
        };
        let buffer = self.byte_buffer(base)?;
        let range_def = self.check.expr_ty(range).ty_adt_def()?;
        if !self
            .tcx
            .is_lang_item(range_def.did(), crate::LangItem::RangeFrom)
            || !self.stable_buffer(buffer, head)
        {
            return None;
        }
        Some(ChunkOrigin {
            buffer,
            tail,
            relative: relative.clone(),
        })
    }

    fn byte_pointer_source(&self, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(expr.hir_id)?;
        self.inherent_slice_method(method, &["as_ptr"])
            .then_some(receiver)
    }

    pub(super) fn chunk_offset(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        arg: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let method = self.check.type_dependent_def_id(expr.hir_id)?;
        if !byte_cursor::inherent_raw_pointer_method(self.tcx, method, "offset_from") {
            return None;
        }
        let chunk = self.byte_pointer_source(receiver)?;
        let base = self.byte_pointer_source(arg)?;
        let origin = self.chunk_origins.get(&self.expr_local(chunk)?)?.clone();
        if self.byte_buffer(base)? != origin.buffer {
            return None;
        }
        // The immutable tail's length captures the start at creation,
        // even if the cursor has changed since. The slice operation has
        // already checked the bound. The chunks_exact pipeline guarantees
        // relative + width <= tail.len(), and a valid [u8] fits isize.
        let relative = origin.relative;
        Some((|| {
            let buffer = self.expr(base)?;
            let tail = self.expr(origin.tail)?;
            Ok(format!(
                "({buffer}.len() - {tail}.len() + {relative}).to_i64()"
            ))
        })())
    }
}
