//! Keep alpha operations on the projected Pixel parameter. Only the
//! verified external trait has this callback contract.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    fn projected_pixel(&self, id: DefId, pixel: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "image"
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE_TRAITS",
                "md5=30eb6d831075442dd0da6b1fe63bb1af",
                "sha256=070fbe6aa657a043d56ecbfa129e4f56df58f04ce32cca5cbb4f57c21c0e3d8b",
            )
            || !self.named_projection(pixel)
        {
            return None;
        }
        let tr = tcx.trait_of_assoc(id)?;
        if tcx.item_name(tr).as_str() != "Pixel" {
            return None;
        }
        self.program.functions[&self.key].nested_projections.keys().copied().find(|ty| {
            matches!(ty.kind(), ty::Alias(_, part) if
                matches!(part.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == tr)
                && part.args.type_at(0) == pixel)
        })
    }

    pub(super) fn pixel_alpha_flag(&mut self, id: DefId, pixel: Ty<'tcx>) -> Option<Code> {
        if self.tcx.item_name(id).as_str() != "HAS_ALPHA" {
            return None;
        }
        self.projected_pixel(id, pixel)?;
        let name = "BaPixelHasAlpha";
        self.program.types.witness_declarations.borrow_mut().insert(
            name.into(),
            format!("pub trait {name} {{\n    fn has_alpha() -> bool\n}}"),
        );
        self.method_witnesses.push((
            rustc_span::Symbol::intern(name),
            self.tcx.mk_args(&[pixel.into()]),
        ));
        Some(self.ty(pixel).map(|p| format!("{name}.has_alpha<{p}>()")))
    }

    pub(super) fn pixel_alpha_method(
        &mut self,
        site: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(id) = self.check.type_dependent_def_id(site.hir_id) else {
            return Ok(None);
        };
        let pixel = self.check.expr_ty(recv);
        let Some(channel) = self.projected_pixel(id, pixel) else {
            return Ok(None);
        };
        if !Self::builtin_read(&self.check, recv)
            || self.expr_local(recv).is_none()
            || self.check.node_args(site.hir_id).type_at(0) != pixel
        {
            return Ok(None);
        }
        match (self.tcx.item_name(id).as_str(), args) {
            ("map_with_alpha", [f, g])
                if self.check.expr_ty(site) == pixel
                    && args.iter().all(|arg| matches!(arg.kind, E::Closure(_))) =>
            {
                let name = "BaPixelMapAlpha";
                let x = self.expr(recv)?;
                let a = self.closure_literal(f, Some(&[true]))?;
                let b = self.closure_literal(g, Some(&[true]))?;
                self.program.types.witness_declarations.borrow_mut().insert(name.into(),
                    format!("pub trait {name}<S> {{\n    fn map_with_alpha(pixel: Self, f: (move S) -> S, g: (move S) -> S) -> Self\n}}"));
                self.method_witnesses.push((
                    rustc_span::Symbol::intern(name),
                    self.tcx.mk_args(&[pixel.into(), channel.into()]),
                ));
                Ok(Some(format!("{name}.map_with_alpha({x}, {a}, {b})")))
            }
            ("blend", [src])
                if self.check.expr_ty(site).is_unit()
                    && matches!(src.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, value) if self.expr_local(value).is_some()) =>
            {
                let owner = self.tcx.trait_of_assoc(id).unwrap();
                self.operations.push(Operation {
                    owner,
                    method: id,
                    name: "blend".into(),
                    declaration: "fn blend(mut arg0: Self, arg1: Self) -> ()".into(),
                    result: "()".into(),
                    arg_count: 2,
                    fallible: false,
                    error_value: false,
                    constant: false,
                    projection: None,
                    method_types: vec![],
                    nested_witness: None,
                    witness: None,
                    byte_buffer_args: vec![],
                });
                Ok(Some(format!(
                    "{}.blend(mut {}, {})",
                    crate::types::trait_name(self.tcx, owner),
                    self.expr(recv)?,
                    self.expr(src)?
                )))
            }
            _ => Ok(None),
        }
    }
}
