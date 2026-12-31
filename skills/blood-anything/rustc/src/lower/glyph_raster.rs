//! An OutlinedGlyph's rasterizer is pure until it calls the visitor. The
//! host supplies the exact ordered samples for this complete outline. The
//! source closure, clipping and all writes run in the translated caller.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    fn raster_call(&self, site: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, recv, [callback], _) = site.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let tcx = self.tcx;
        let id = self.check.type_dependent_def_id(site.hir_id)?;
        let ty = self.check.expr_ty(recv);
        if !glyph::verified(tcx, id)
            || tcx.item_name(id).as_str() != "draw"
            || tcx.trait_of_assoc(id).is_some()
            || !ty.ty_adt_def().is_some_and(|d| {
                d.did().krate == id.krate && tcx.item_name(d.did()).as_str() == "OutlinedGlyph"
            })
            || self.expr_local(recv).is_none()
            || !Self::builtin_read(&self.check, recv)
            || !self.check.expr_adjustments(callback).is_empty()
            || tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|c| !c.is_by_ref())
        {
            return None;
        }
        Some((recv, callback))
    }

    // Only permit a direct exclusive argument to be lent to an immediate
    // local visitor. Its nested raster closure is inlined into the same scope.
    pub(super) fn raster_capture(
        &self,
        expr: &'tcx Expr<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        capture: &ty::CapturedPlace<'tcx>,
    ) -> bool {
        let tcx = self.tcx;
        let E::Block(block, _) = body.value.kind else {
            return false;
        };
        let Some((recv, callback)) = block.expr.and_then(|call| self.raster_call(call)) else {
            return false;
        };
        let E::Closure(inner) = callback.kind else {
            return false;
        };
        let root = capture.get_root_variable();
        if !body
            .params
            .iter()
            .any(|arg| Some(arg.pat.hir_id) == self.expr_local(recv))
            || !tcx
                .closure_captures(inner.def_id)
                .iter()
                .any(|c| c.get_root_variable() == root)
        {
            return false;
        }
        let hir::Node::Expr(parent) = tcx.parent_hir_node(expr.hir_id) else {
            return false;
        };
        let E::Call(fun, args) = parent.kind else {
            return false;
        };
        let ty::FnDef(local, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        if !local.is_local()
            || !args.last().is_some_and(|arg| expr.hir_id == arg.hir_id)
            || !tcx.fn_sig(local).instantiate_identity().skip_binder().inputs().last()
                .is_some_and(|ty| matches!(ty.kind(), ty::Param(p)
                    if self.program.functions.get(&Key::original(local))
                        .is_some_and(|f| f.callables.contains_key(&p.index))))
            || self.program.types.borrowed(self.check.expr_ty(parent))
            || !tcx.hir_body_owned_by(self.id.expect_local()).params.iter()
                .any(|arg| matches!(arg.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None) if key == root))
        {
            return false;
        }
        let ty = self.check.instantiate(capture.place.base_ty);
        match capture.info.capture_kind {
            ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable | ty::BorrowKind::UniqueImmutable) => {
                matches!(*ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if matches!(inner.kind(), ty::Param(_)))
                    && matches!(capture.place.projections.as_slice(), [p] if p.kind == rustc_middle::hir::place::ProjectionKind::Deref)
            }
            ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable) => {
                capture.place.projections.is_empty()
                    && matches!(ty.kind(), ty::Alias(..))
                    && tcx
                        .type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), ty)
            }
            _ => false,
        }
    }

    pub(super) fn raster_draw(&mut self, site: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let Some((receiver, callback)) = self.raster_call(site) else {
            return Ok(None);
        };
        let glyph = self.ty(self.check.expr_ty(receiver))?;
        let source = self.expr(receiver)?;
        let samples = self.unique_local("baRaster".into());
        let index = self.unique_local("baSample".into());
        let mut lines = Vec::new();
        let body = self.closure(
            callback,
            &[
                &format!("{samples}[{index}].0"),
                &format!("{samples}[{index}].1"),
                &format!("{samples}[{index}].2"),
            ],
            &mut lines,
        )?;
        let service = "BaGlyphRaster";
        self.program.types.witness_declarations.borrow_mut().insert(service.into(),
            format!("pub service {service} {{\n    fn pixels(glyph: {glyph}) -> Vec<(u32, u32, f32)>;\n}}"));
        self.effects.needs.insert(service.into());
        lines.push(format!("let {samples} = {service}.pixels({source})"));
        lines.push(format!("for {index} in 0u64..{samples}.len() {{ {body} }}"));
        Ok(Some(block(&lines)))
    }
}
