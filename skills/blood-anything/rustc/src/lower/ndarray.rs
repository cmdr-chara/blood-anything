//! Operations on the verified ndarray release. Keep all other storage
//! representations and user-defined traits on the normal lowering path.
use super::*;
use crate::types::ndarray::{declare, rank};

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn ndarray_inherent(&self, id: DefId, ty: Ty<'tcx>) -> Option<usize> {
        let n = rank(self.tcx, ty)?;
        (id.krate == ty.ty_adt_def()?.did().krate
            && self.tcx.def_kind(id) == DefKind::AssocFn
            && self.tcx.inherent_impl_of_assoc(id).is_some())
        .then_some(n)
    }

    pub(super) fn ndarray_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let Some(n) = self.ndarray_inherent(id, self.check.expr_ty(e)) else {
            return Ok(None);
        };
        let (size, value) = match (self.tcx.item_name(id).as_str(), args) {
            ("zeros", [size]) => (size, None),
            ("from_elem", [size, v]) if self.check.expr_ty(v) == self.tcx.types.f64 => {
                (size, Some(v))
            }
            _ => return Ok(None),
        };
        let usize_ty = self.tcx.types.usize;
        let fill = match (n, self.check.expr_ty(size)) {
            (1, t) if t == usize_ty => "baArrayFill",
            (2, t) if matches!(t.kind(), ty::Tuple(parts) if parts.as_slice() == [usize_ty, usize_ty]) => {
                "baMatrixFill"
            }
            _ => return Ok(None),
        };
        declare(&self.program.types, n);
        let dims = self.expr(size)?;
        let value = match value {
            Some(v) => self.expr(v)?,
            None => "0.0f64".into(),
        };
        Ok(Some(format!("{fill}({dims}, {value})")))
    }

    pub(super) fn ndarray_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(recv).peel_refs();
        if self.ndarray_inherent(id, ty) != Some(1) {
            return Ok(None);
        }
        match (self.tcx.item_name(id).as_str(), args) {
            ("len", []) => Ok(Some(format!("{}.data.len()", self.expr(recv)?))),
            ("is_empty", []) => Ok(Some(format!("({}.data.len() == 0u64)", self.expr(recv)?))),
            ("dot", [rhs])
                if self.check.expr_ty(rhs).peel_refs() == ty
                    && self.check.expr_ty(e) == self.tcx.types.f64 =>
            {
                Ok(Some(format!(
                    "baArrayDot({}, {})",
                    self.expr(recv)?,
                    self.expr(rhs)?
                )))
            }
            _ => Ok(None),
        }
    }

    fn ndarray_op(&self, e: &Expr<'tcx>, ty: Ty<'tcx>) -> bool {
        let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
            return false;
        };
        let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
        ty.ty_adt_def()
            .is_some_and(|def| target.krate == def.did().krate)
    }

    pub(super) fn ndarray_binary(
        &mut self,
        e: &'tcx Expr<'tcx>,
        op: hir::BinOpKind,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let out = self.check.expr_ty(e);
        if rank(self.tcx, out) != Some(1) || !self.ndarray_op(e, out) {
            return Ok(None);
        }
        let l = self.check.expr_ty(left);
        let r = self.check.expr_ty(right);
        let shared = |t: Ty<'tcx>| matches!(*t.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == out);
        match op {
            hir::BinOpKind::Mul if l == self.tcx.types.f64 && shared(r) => Ok(Some(format!(
                "baArrayScale({}, {})",
                self.expr(left)?,
                self.expr(right)?
            ))),
            hir::BinOpKind::Sub if shared(l) && (shared(r) || r == out) => Ok(Some(format!(
                "baArraySubtract({}, {}, {})",
                self.expr(left)?,
                self.expr(right)?,
                r == out
            ))),
            _ => Ok(None),
        }
    }

    pub(super) fn ndarray_index(
        &mut self,
        e: &'tcx Expr<'tcx>,
        base: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
        write: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let ty = self.check.expr_ty(base).peel_refs();
        let Some(n) = rank(self.tcx, ty) else {
            return Ok(None);
        };
        if !self.ndarray_op(e, ty) || self.check.expr_ty(e) != self.tcx.types.f64 {
            return Ok(None);
        }
        let mut lines = Vec::new();
        // A Rust assignment evaluates the right hand side before indexing.
        let serial = e.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baNdValue{serial}"));
        if let Some(rhs) = write {
            lines.push(format!("let {value}: f64 = {}", self.expr(rhs)?));
        }
        let Some(place) = self.exclusive_place(base, &mut lines)? else {
            return Ok(None);
        };
        let usize_ty = self.tcx.types.usize;
        let at = match (n, index.kind) {
            (1, _) if self.check.expr_ty(index) == usize_ty => self.expr(index)?,
            (2, E::Array([i, j]))
                if self.check.expr_ty(i) == usize_ty && self.check.expr_ty(j) == usize_ty =>
            {
                format!("baMatrixAt({place}, {}, {})", self.expr(i)?, self.expr(j)?)
            }
            _ => return Ok(None),
        };
        if write.is_some() {
            let slot = self.unique_local(format!("baNdIndex{serial}"));
            lines.push(format!("let {slot}: u64 = {at}"));
            lines.push(format!("{place}.data[{slot}] = {value}"));
        } else if lines.is_empty() {
            return Ok(Some(format!("{place}.data[{at}]")));
        } else {
            lines.push(format!("{place}.data[{at}]"));
        }
        Ok(Some(block(&lines)))
    }
}
