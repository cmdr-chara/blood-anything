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

// image 0.25.9's Pixel::to_rgb delegates to FromColor. With the same
// channel type all three components copy the one luminance sample.
impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn image_luma_rgb(
        &mut self,
        site: &'tcx Expr<'tcx>,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let input = self.check.expr_ty(receiver).peel_refs();
        let output = self.check.expr_ty(site);
        let (ty::Adt(gray, a), ty::Adt(rgb, b)) = (input.kind(), output.kind()) else {
            return Ok(None);
        };
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "image"
            || tcx.item_name(id).as_str() != "to_rgb"
            || !tcx.trait_of_assoc(id).is_some_and(|tr| tcx.item_name(tr).as_str() == "Pixel")
            || gray.did().krate != id.krate
            || rgb.did().krate != id.krate
            || tcx.item_name(gray.did()).as_str() != "Luma"
            || tcx.item_name(rgb.did()).as_str() != "Rgb"
            || a != b || a.len() != 1
            || a.type_at(0) != tcx.types.u8
            || !Self::builtin_read(&self.check, receiver)
            || !verified_definition(
                tcx, id, "BA_VERIFIED_IMAGE_TRAITS",
                "md5=30eb6d831075442dd0da6b1fe63bb1af",
                "sha256=070fbe6aa657a043d56ecbfa129e4f56df58f04ce32cca5cbb4f57c21c0e3d8b",
            )
        {
            return Ok(None);
        }
        let source = self.expr(receiver)?;
        let dest = self.ty(output)?;
        let y = self.unique_local(format!("baGray{}", site.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {y} = ({source}).field0[0]"),
            format!("{dest} {{ field0: [{y}, {y}, {y}] }}"),
        ])))
    }
}

// In image 0.25.9 from_fn and from_par_fn allocate the same buffer and
// assign each pixel once. Reuse the MIR proof for from_fn only when the
// parallel callback copies a shared pixel view with scalar coordinates.
// The projection witness must be a pure view of the underlying channels.
// A failed bounds check cannot publish the partially initialized buffer.
impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn parallel_grid_read(
        &self,
        id: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<DefId> {
        let tcx = self.tcx;
        let [_, _, callback] = args else { return None };
        if id.is_local()
            || tcx.def_kind(id) != DefKind::AssocFn
            || tcx.crate_name(id.krate).as_str() != "image"
            || tcx.item_name(id).as_str() != "from_par_fn"
            || tcx.trait_of_assoc(id).is_some()
            || !verified_definition(
                tcx, id, "BA_VERIFIED_IMAGE_BUFFER_PAR",
                "md5=22012b666cac32d72e73678fe7946cd7",
                "sha256=b1072a035617df35dbc5c5dda8777cf3027cbe1b46b9d3fd233faeae72404f62",
            )
        {
            return None;
        }
        let E::Closure(closure) = callback.kind else { return None };
        let body = tcx.hir_body(closure.body);
        let E::Unary(UnOp::Deref, read) = crate::program::strip_trivial_hir(body.value).kind else {
            return None;
        };
        let E::MethodCall(_, image, coords, _) = read.kind else { return None };
        let get = self.check.type_dependent_def_id(read.hir_id)?;
        let ty::Ref(_, buffer, hir::Mutability::Not) = *self.check.expr_ty(image).kind() else {
            return None;
        };
        let def = buffer.ty_adt_def()?.did();
        self.expr_local(image)?;
        if get.krate != id.krate || def.krate != id.krate
            || coords.len() != 2 || !self.check.expr_ty(read).is_ref()
            || tcx.trait_of_assoc(get).is_some() || tcx.item_name(get).as_str() != "get_pixel"
            || tcx.item_name(def).as_str() != "ImageBuffer"
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(image))
            || !verified_definition(
                tcx, get, "BA_VERIFIED_IMAGE_BUFFER",
                "md5=5b3739d2524555e3f1866b44aa21d234",
                "sha256=7d6e7ce7adf420019321c2289ff9333f8c9a814c43a45e61eb501b39a700d341",
            )
        {
            return None;
        }
        for coord in coords {
            let E::Binary(op, offset, index) = coord.kind else { return None };
            let E::Field(base, _) = offset.kind else { return None };
            self.expr_local(base)?;
            self.expr_local(index)?;
            if op.node != hir::BinOpKind::Add
                || !self.check.expr_adjustments(base).is_empty()
                || [offset, index].iter().any(|e| self.check.expr_ty(e) != tcx.types.u32)
            {
                return None;
            }
        }
        tcx.inherent_impls(def).iter()
            .flat_map(|&imp| tcx.associated_items(imp).in_definition_order())
            .find(|item| item.is_fn() && item.name().as_str() == "from_fn"
                && tcx.generics_of(item.def_id).count() == site.len()
                && tcx.fn_sig(item.def_id).instantiate(tcx, site) == tcx.fn_sig(id).instantiate(tcx, site))
            .map(|item| item.def_id)
    }
}
