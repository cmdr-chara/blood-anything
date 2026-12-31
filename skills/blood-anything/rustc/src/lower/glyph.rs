//! Operations on the verified ab_glyph 0.2.33. A Font witness represents
//! shared font handles, including the handle in a borrowed PxScaleFont.
//! Keep the layout loop and the glyph callback in the caller's HIR.
use super::*;
use rustc_span::Symbol;

pub(super) fn verified(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if id.is_local() || tcx.crate_name(id.krate).as_str() != "ab_glyph" {
        return false;
    }
    let Some(path) = std::env::var_os("BA_VERIFIED_AB_GLYPH") else {
        return false;
    };
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    let filename = match file.src_hash.to_string().as_str() {
        "md5=aacec93bc7dc4bf81db7c19698c504e7"
        | "sha256=1ba222e0473c71c3cd9a62be10eb623cb20b838ed85420735d7ced67b9926530" => "scale.rs",
        "md5=b58cb28f8ef20ae9d644b6ffbfa2b69f"
        | "sha256=a61302576d34f159779f6ec7b6153c1c6e61d64f45e3d05f75c3e835d8fbd0b6" => "glyph.rs",
        "md5=2e0026ef44c96de087b4522e17d4d8f0"
        | "sha256=5d25736bc1c9e87c8e2056d9ec36ebac45fc393501303651d0f348e825cc2afd" => "font.rs",
        "md5=5eaf0191a0b6dd1db41aa3dd30bf32c9"
        | "sha256=33832fe03d31a51a7fb80e0575f7ca8b29178dcc42f7f0afaa671b4cfd66ff7d" => {
            "outlined.rs"
        }
        _ => return false,
    };
    file.name.clone().into_local_path()
        == Some(std::path::Path::new(&path).with_file_name(filename))
}

// Keep the erased shared handle confined to locals. The ordinary signature
// checks still reject escaping or mutable borrowed generic arguments.
fn scaled_font<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<(DefId, Ty<'tcx>)> {
    let ty::Adt(def, args) = *ty.kind() else {
        return None;
    };
    if def.did().is_local()
        || tcx.item_name(def.did()).as_str() != "PxScaleFont"
        || !verified(tcx, def.did())
    {
        return None;
    }
    let ty::Ref(_, font, hir::Mutability::Not) = *args.type_at(0).kind() else {
        return None;
    };
    matches!(font.kind(), ty::Param(_)).then_some((def.did(), font))
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn scaled_font_binding(
        &self,
        local: &hir::LetStmt<'tcx>,
        ty: Ty<'tcx>,
    ) -> Option<Code> {
        let (def, font) = scaled_font(self.tcx, ty)?;
        let init = local.init?;
        let E::MethodCall(_, _, [_], _) = init.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(init.hir_id)?;
        if !matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::NONE, ..))
            || method.krate != def.krate
            || self.tcx.item_name(method).as_str() != "as_scaled"
            || !verified(self.tcx, method)
        {
            return None;
        }
        Some((|| {
            Ok(format!(
                "{}<{}>",
                self.program.types.external_type(def)?,
                self.ty(font)?
            ))
        })())
    }

    fn glyph_witness(
        &mut self,
        name: &str,
        args: ty::GenericArgsRef<'tcx>,
        declaration: String,
    ) -> Result<(), String> {
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if *declarations
            .entry(name.into())
            .or_insert_with(|| declaration.clone())
            != declaration
        {
            return Err("conflicting font witness".into());
        }
        self.method_witnesses.push((Symbol::intern(name), args));
        Ok(())
    }

    pub(super) fn glyph_method(
        &mut self,
        site: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(id) = self.check.type_dependent_def_id(site.hir_id) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        if !verified(tcx, id)
            || self.expr_local(receiver).is_none()
            || !Self::builtin_read(&self.check, receiver)
            || args
                .iter()
                .any(|arg| !self.check.expr_adjustments(arg).is_empty())
        {
            return Ok(None);
        }
        let input = self.check.expr_ty(receiver);
        let output = self.check.expr_ty(site);
        let method = tcx.item_name(id);
        let owner = tcx.trait_of_assoc(id).map(|id| tcx.item_name(id));
        let copy_param = |ty: Ty<'tcx>| {
            matches!(ty.kind(), ty::Param(_))
                && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), ty)
        };
        let op = match (
            owner.as_ref().map(|name| name.as_str()),
            method.as_str(),
            args,
        ) {
            (Some("Font"), "as_scaled", [scale]) if copy_param(self.check.expr_ty(scale)) => {
                let Some((def, font)) = scaled_font(tcx, output) else {
                    return Ok(None);
                };
                if !matches!(*input.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == font)
                    || self.check.node_args(site.hir_id).type_at(0) != font
                {
                    return Ok(None);
                }
                let record = self.program.types.external_type(def)?;
                self.glyph_witness("BaFontScale", tcx.mk_args(&[font.into(), self.check.expr_ty(scale).into()]),
                    format!("pub trait BaFontScale<S> {{\n    fn as_scaled(font: Self, scale: S) -> {record}<Self>\n}}"))?;
                format!(
                    "BaFontScale.as_scaled({}, {})",
                    self.expr(receiver)?,
                    self.expr(scale)?
                )
            }
            (
                Some("ScaleFont"),
                "ascent" | "height" | "glyph_id" | "h_advance" | "kern" | "outline_glyph",
                _,
            ) => {
                let Some((def, font)) = scaled_font(tcx, input) else {
                    return Ok(None);
                };
                if self.check.node_args(site.hir_id).type_at(0) != input {
                    return Ok(None);
                }
                let recv = self.expr(receiver)?;
                if method.as_str() == "height" {
                    return Ok(Some(format!("{recv}.scale.y")));
                }
                let scale = tcx
                    .adt_def(def)
                    .all_fields()
                    .find(|f| f.name.as_str() == "scale")
                    .ok_or("font scale")?;
                let scale = self.ty(tcx
                    .type_of(scale.did)
                    .instantiate_identity()
                    .skip_normalization())?;
                let name = format!("BaScaled_{method}");
                let mut actual = vec![format!("{recv}.font"), format!("{recv}.scale")];
                let mut params = vec!["font: Self".into(), format!("scale: {scale}")];
                for (n, arg) in args.iter().enumerate() {
                    let ty = self.check.expr_ty(arg);
                    let mode = if self.program.types.is_copy(ty) {
                        ""
                    } else {
                        "move "
                    };
                    params.push(format!("{mode}arg{n}: {}", self.ty(ty)?));
                    actual.push(format!("{mode}{}", self.expr(arg)?));
                }
                let result = self.ty(output)?;
                self.glyph_witness(
                    &name,
                    tcx.mk_args(&[font.into()]),
                    format!(
                        "pub trait {name} {{\n    fn {method}({}) -> {result}\n}}",
                        params.join(", ")
                    ),
                )?;
                format!("{name}.{method}({})", actual.join(", "))
            }
            (None, "with_scale_and_position", [scale, pos])
                if copy_param(self.check.expr_ty(scale))
                    && input.ty_adt_def().is_some_and(|d| {
                        d.did().krate == id.krate && tcx.item_name(d.did()).as_str() == "GlyphId"
                    }) =>
            {
                let glyph = output.ty_adt_def().ok_or("glyph result")?;
                let field_ty = |name: &str| {
                    let field = glyph
                        .all_fields()
                        .find(|f| f.name.as_str() == name)
                        .ok_or("glyph field")?;
                    Ok::<_, String>(
                        tcx.type_of(field.did)
                            .instantiate_identity()
                            .skip_normalization(),
                    )
                };
                if field_ty("position")? != self.check.expr_ty(pos) {
                    return Ok(None);
                }
                let dest = self.ty(field_ty("scale")?)?;
                self.glyph_witness(
                    "BaIntoPxScale",
                    tcx.mk_args(&[self.check.expr_ty(scale).into()]),
                    format!(
                        "pub trait BaIntoPxScale {{\n    fn convert(scale: Self) -> {dest}\n}}"
                    ),
                )?;
                // Rust evaluates all arguments before converting the scale.
                let ty = self.ty(output)?;
                let id = self.unique_local("baGlyphId".into());
                let size = self.unique_local("baScale".into());
                let position = self.unique_local("baPosition".into());
                block(&[
                    format!("let {id} = {}", self.expr(receiver)?),
                    format!("let {size} = {}", self.expr(scale)?),
                    format!("let {position} = {}", self.expr(pos)?),
                    format!(
                        "{ty} {{ id: {id}, scale: BaIntoPxScale.convert({size}), position: {position} }}"
                    ),
                ])
            }
            (None, "px_bounds", [])
                if input.ty_adt_def().is_some_and(|d| {
                    d.did().krate == id.krate && tcx.item_name(d.did()).as_str() == "OutlinedGlyph"
                }) =>
            {
                format!("{}.px_bounds", self.expr(receiver)?)
            }
            _ => return Ok(None),
        };
        Ok(Some(op))
    }
}
