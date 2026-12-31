//! Configuration operations of ravif 0.13.0. Keep the entire Encoder value
//! through each consuming builder call, including any previously owned Exif.
use super::*;

const QUANTIZER: &str = r#"priv fn baRavifQuantizer(quality: f32) -> u8 {
    assert quality >= 1.0f32 && quality <= 100.0f32
    let q = quality / 100.0f32
    let x = if q >= 0.82f32 { (1.0f32 - q) * 2.6f32 }
        else if q > 0.25f32 { q.fma(-0.5f32, 0.875f32) }
        else { 1.0f32 - q }
    (x * 255.0f32).round().to_u8()
}"#;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn ravif_call(
        &mut self,
        site: &'tcx Expr<'tcx>,
        id: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "ravif"
            || tcx.def_kind(id) != DefKind::AssocFn
            || tcx.trait_of_assoc(id).is_some()
            || !tcx.visibility(id).is_public()
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_RAVIF",
                "md5=ec49a8853ce95e35985be7e16fcc3e1d",
                "sha256=fe336ff30553107ec15b7df18d6abbf8c6868f915809a8d24c05870a39c4e7d4",
            )
        {
            return Ok(None);
        }
        let output = self.check.expr_ty(site);
        let Some(owner) = tcx.impl_of_assoc(id) else {
            return Ok(None);
        };
        let Some(def) = output.ty_adt_def() else {
            return Ok(None);
        };
        if def.did().krate != id.krate
            || tcx.item_name(def.did()).as_str() != "Encoder"
            || tcx.type_of(owner).skip_binder().ty_adt_def() != Some(def)
            || self.program.types.is_partial_view(output)
            || args
                .iter()
                .any(|arg| !self.check.expr_adjustments(arg).is_empty())
        {
            return Ok(None);
        }

        let name = tcx.item_name(id);
        let record = self.ty(output)?;
        if matches!(name.as_str(), "new" | "with_quality" | "with_alpha_quality") {
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert("baRavifQuantizer".into(), QUANTIZER.into());
        }
        if name.as_str() == "new" && args.is_empty() {
            return Ok(Some(format!(
                "{record} {{ quantizer: baRavifQuantizer(80.0f32), \
                alpha_quantizer: baRavifQuantizer(80.0f32), speed: 5u8, \
                premultiplied_alpha: false, color_model: .YCbCr, threads: .None, \
                alpha_color_mode: .UnassociatedClean, output_depth: .Auto, exif: .None }}"
            )));
        }
        let [receiver, value] = args else {
            return Ok(None);
        };
        if self.check.expr_ty(receiver) != output {
            return Ok(None);
        }
        let input = self.check.expr_ty(value);
        let variant = |name| {
            input.ty_adt_def().is_some_and(|ty| {
                ty.did().krate == id.krate && tcx.item_name(ty.did()).as_str() == name
            })
        };
        let suffix = site.hir_id.local_id.as_u32();
        let data = self.unique_local(format!("baEncoder{suffix}"));
        let arg = self.unique_local(format!("baSetting{suffix}"));
        // These track_caller methods use the location only for an assertion.
        // Keep the rejection before changing state, including NaN and zero.
        let mut check = None;
        let (field, rhs) = match name.as_str() {
            "with_quality" if input == tcx.types.f32 => {
                ("quantizer", format!("baRavifQuantizer({arg})"))
            }
            "with_alpha_quality" if input == tcx.types.f32 => {
                ("alpha_quantizer", format!("baRavifQuantizer({arg})"))
            }
            "with_speed" if input == tcx.types.u8 => {
                check = Some(format!("assert {arg} >= 1u8 && {arg} <= 10u8"));
                ("speed", arg.clone())
            }
            "with_bit_depth" if variant("BitDepth") => ("output_depth", arg.clone()),
            "with_internal_color_model" if variant("ColorModel") => ("color_model", arg.clone()),
            "with_num_threads"
                if self.program.types.option_payload(input) == Some(tcx.types.usize) =>
            {
                check = Some(format!(
                    "assert match {arg} {{ .None => true, .Some(n) => n > 0u64 }}"
                ));
                ("threads", arg.clone())
            }
            // Only Vec<u8> selects the standard, ownership-preserving Into
            // operation. A different Into implementation may run user code.
            "with_exif"
                if self.program.types.vec_element(input) == Some(tcx.types.u8)
                    && matches!(input.kind(), ty::Adt(_, params) if self.program.types.global_allocator(params)) =>
            {
                (
                    "exif",
                    format!("Option<BaCowBytes>.Some(BaCowBytes.Owned {{ field0: move {arg} }})"),
                )
            }
            _ => return Ok(None),
        };
        let mode = if matches!(receiver.kind, E::Path(_) | E::Field(..)) {
            "move "
        } else {
            ""
        };
        let mut lines = vec![
            format!("let {data}: {record} = {mode}{}", self.expr(receiver)?),
            format!("let {arg}: {} = {}", self.ty(input)?, self.expr(value)?),
        ];
        lines.extend(check);
        lines.push(format!("{data}.{field} = {rhs}"));
        lines.push(data);
        Ok(Some(block(&lines)))
    }
}
