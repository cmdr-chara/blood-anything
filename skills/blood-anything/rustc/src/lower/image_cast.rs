//! With a known DynamicImage variant and identical channel layout, image
//! 0.25.9's cast_pixels_from_subpixels takes the channel-by-channel path.
//! Neither a color transform nor a luminance fallback runs on this path.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn image_float_cast(
        &mut self,
        site: &'tcx Expr<'tcx>,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "image"
            || tcx.trait_of_assoc(id).is_some()
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE",
                "md5=0495a541c513f5c8a569c8eed07464d1",
                "sha256=66001e5af9d022f5f73242405b62d44f6ec68805b2c9a417c83a954b697eb26f",
            )
        {
            return Ok(None);
        }
        let E::Call(fun, [arg]) = receiver.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = fun.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, fun.hir_id) else {
            return Ok(None);
        };
        let variant = tcx.parent(ctor);
        let owner = tcx.parent(variant);
        if owner.krate != id.krate
            || tcx.def_kind(owner) != DefKind::Enum
            || tcx.item_name(owner).as_str() != "DynamicImage"
            || !self.check.expr_adjustments(arg).is_empty()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
        {
            return Ok(None);
        }
        let channels = match (tcx.item_name(variant).as_str(), tcx.item_name(id).as_str()) {
            ("ImageLuma8", "to_luma32f") => 1,
            ("ImageLumaA8", "to_luma_alpha32f") => 2,
            ("ImageRgb8", "to_rgb32f") => 3,
            ("ImageRgba8", "to_rgba32f") => 4,
            _ => return Ok(None),
        };
        let input = self.check.expr_ty(arg);
        let output = self.check.expr_ty(site);
        let Some(buffer) = input.ty_adt_def() else {
            return Ok(None);
        };
        if output.ty_adt_def() != Some(buffer)
            || self.program.types.is_partial_view(input)
            || self.program.types.is_partial_view(output)
        {
            return Ok(None);
        }
        let src = self.expr(arg)?;
        let ty = self.ty(input)?;
        self.ty(output)?;
        let record = self.program.types.external_name(buffer.did());
        // inner_pixels skips any spare trailing elements in the input Vec.
        // On u8 the clamp after division by 255 is the identity.
        Ok(Some(block(&[
            format!("let baSource: {ty} = {src}"),
            format!(
                "let baLen = baSource.width.to_u64() * baSource.height.to_u64() * {channels}u64"
            ),
            "let baData: Vec<f32> = Vec.with_capacity<f32>(baLen)".into(),
            "for baAt in 0u64..baLen { baData.push(baSource.data[baAt].to_f32() / 255.0f32) }"
                .into(),
            format!(
                "{record} {{ width: baSource.width, height: baSource.height, _phantom: (), color: baSource.color, data: move baData }}"
            ),
        ])))
    }
}
