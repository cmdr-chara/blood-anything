//! Only value casts and the source of an immediate copy can materialize
//! native bytes. No cast slice is handed to another user of the loan.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn reader_sample_bytes(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::Call(fun, [arg]) = e.kind else {
            return None;
        };
        let ty::FnDef(id, params) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "bytemuck"
            || !matches!(fun.kind, E::Path(_))
            || !builtin_reborrow(self.check.expr_adjustments(e))
        {
            return None;
        }
        let params = params.skip_binder();
        let input = self.check.expr_ty(arg);
        let output = self.check.expr_ty(e);
        if pod::verified_bytemuck(tcx, id, "bytemuck::cast") {
            let ty::Array(element, n) = *input.kind() else {
                return None;
            };
            let ty::Array(byte, m) = *output.kind() else {
                return None;
            };
            let count = n.try_to_target_usize(tcx)?;
            let width = self.scalar_width(element)?;
            if !matches!(
                element.kind(),
                ty::Uint(ty::UintTy::U16 | ty::UintTy::U32 | ty::UintTy::U64)
            ) || params.type_at(0) != input
                || params.type_at(1) != output
                || byte != tcx.types.u8
                || !self.check.expr_adjustments(arg).is_empty()
                || count == 0
                || count > 16
                || count * width / 8 != m.try_to_target_usize(tcx)?
            {
                return None;
            }
            return Some((|| {
                let name = self.unique_local("baNativeSamples".into());
                let big = self.big_endian_bytes("to_ne_bytes");
                let bytes = (0..count)
                    .flat_map(|i| Self::byte_expressions(&format!("{name}[{i}]"), width, big))
                    .collect::<Vec<_>>();
                Ok(block(&[
                    format!("let {name}: {} = {}", self.ty(input)?, self.expr(arg)?),
                    format!("[{}]", bytes.join(", ")),
                ]))
            })());
        }
        if !pod::verified_bytemuck(tcx, id, "bytemuck::cast_slice") {
            return None;
        }
        let copy = parent(tcx, e.hir_id)?;
        let ty::Ref(_, vec, Mutability::Not) = *input.kind() else {
            return None;
        };
        let element = self.program.types.vec_element(vec)?;
        if !matches!(copy.kind,E::MethodCall(_,_,[a],_) if a.hir_id==e.hir_id)
            || !self.inherent_slice_method(
                self.check.type_dependent_def_id(copy.hir_id)?,
                &["copy_from_slice"],
            )
            || !matches!(arg.kind, E::Path(_))
            || !matches!(self.check.expr_ty_adjusted(arg).kind(),ty::Ref(_,t,Mutability::Not)
                if matches!(t.kind(),ty::Slice(elem) if *elem==element))
            || !matches!(output.kind(),ty::Ref(_,t,Mutability::Not)
                if matches!(t.kind(),ty::Slice(elem) if *elem==tcx.types.u8))
            || params.type_at(0) != element
            || params.type_at(1) != tcx.types.u8
            || !matches!(
                element.kind(),
                ty::Uint(ty::UintTy::U8 | ty::UintTy::U16 | ty::UintTy::U32 | ty::UintTy::U64)
                    | ty::Int(ty::IntTy::I8 | ty::IntTy::I16 | ty::IntTy::I32 | ty::IntTy::I64)
                    | ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)
            )
        {
            return None;
        }
        Some((|| {
            let source = self.expr(arg)?;
            self.pod_bytes(format!("{source}[..]"), element)
        })())
    }
}
