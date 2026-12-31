//! Keep profile construction and edits in the translated caller. The host
//! supplies only the moxcms operations on the complete profile.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn profile_call(
        &mut self,
        site: &'tcx Expr<'tcx>,
        id: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "moxcms"
            || tcx.def_kind(id) != DefKind::AssocFn
            || tcx.trait_of_assoc(id).is_some()
            || !tcx.visibility(id).is_public()
            || tcx.generics_of(id).count() != 0
            || track_caller(tcx, id)
        {
            return Ok(None);
        }
        let Some(owner) = tcx.impl_of_assoc(id) else {
            return Ok(None);
        };
        let profile = tcx
            .type_of(owner)
            .instantiate_identity()
            .skip_normalization();
        let ty::Adt(def, _) = *profile.kind() else {
            return Ok(None);
        };
        if def.did().krate != id.krate
            || tcx.item_name(def.did()).as_str() != "ColorProfile"
            || !verified_definition(
                tcx,
                def.did(),
                "BA_VERIFIED_MOXCMS",
                "md5=832c477bb53e17ca51700de104a64460",
                "sha256=b2314524ccd589a068db1ff874a808a8763a31e7fdb3fc80ec4b7a5e6bfdd3cf",
            )
            || self.program.types.is_partial_view(profile)
        {
            return Ok(None);
        }
        let signature = normalized_signature(tcx, Key::original(id))?;
        let output = self.check.expr_ty(site);
        if signature.safety().is_unsafe() || signature.output() != output {
            return Ok(None);
        }
        let name = self.ty(profile)?;
        let (service, operation, call) = match (tcx.item_name(id).as_str(), args) {
            ("update_rgb_colorimetry_from_cicp", [receiver, cicp])
                if let [owner, value] = signature.inputs()
                    && matches!(owner.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                        if *inner == profile)
                    && self.check.expr_ty(receiver) == profile
                    && self.expr_local(receiver).is_some()
                    && self.check.expr_ty(cicp) == *value
                    && self.check.expr_adjustments(cicp).is_empty()
                    && self.program.types.is_copy(*value)
                    && output.is_bool() =>
            {
                let input = self.ty(*value)?;
                let profile = self.expr(receiver)?;
                let arg = self.expr(cicp)?;
                (
                    "BaColorProfileUpdateCicp",
                    format!("update(mut profile: {name}, cicp: {input}) -> bool"),
                    format!("update(mut {profile}, {arg})"),
                )
            }
            ("new_srgb", []) if output == profile && signature.inputs().is_empty() => (
                "BaColorProfileNew",
                format!("srgb() -> {name}"),
                "srgb()".into(),
            ),
            ("update_rgb_colorimetry", [receiver, white, primaries])
                if self.check.expr_ty(receiver) == profile
                    && self.expr_local(receiver).is_some()
                    && output.is_unit()
                    && [white, primaries].iter().all(|arg| {
                        self.check.expr_adjustments(arg).is_empty()
                            && self.program.types.is_copy(self.check.expr_ty(arg))
                    }) =>
            {
                let left = self.ty(self.check.expr_ty(white))?;
                let right = self.ty(self.check.expr_ty(primaries))?;
                let owner = self.expr(receiver)?;
                let a = self.expr(white)?;
                let b = self.expr(primaries)?;
                (
                    "BaColorProfileUpdate",
                    format!("update(mut profile: {name}, white: {left}, primaries: {right})"),
                    format!("update(mut {owner}, {a}, {b})"),
                )
            }
            ("encode", [receiver])
                if self.check.expr_ty(receiver) == profile
                    && result_parts(tcx, output).is_some() =>
            {
                let result = self.ty(output)?;
                let input = self.expr(receiver)?;
                self.std_results.insert(site.hir_id);
                (
                    "BaColorProfileEncode",
                    format!("encode(profile: {name}) -> {result}"),
                    format!("encode({input})"),
                )
            }
            _ => return Ok(None),
        };
        let declaration = format!("pub service {service} {{\n    fn {operation};\n}}");
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations
            .entry(service.into())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("conflicting color profile service".into());
        }
        self.effects.needs.insert(service.into());
        Ok(Some(format!("{service}.{call}")))
    }
}
