//! Verified image-webp 0.2.5 operations. Keep encoder data and metadata in
//! Blood. The decoder uses the same live token as the HostField operations.
use super::*;
use crate::program::{builtin_reborrow, direct_tail, loan_path_local};
use crate::types::Types;

fn operation(tcx: TyCtxt<'_>, id: DefId, target: DefId, decoder: bool) -> bool {
    if id.is_local()
        || tcx.crate_name(id.krate).as_str() != "image_webp"
        || target.krate != id.krate
        || tcx.def_kind(id) != DefKind::AssocFn
        || tcx.trait_of_assoc(id).is_some()
        || !tcx.visibility(id).is_public()
        || track_caller(tcx, id)
        || !tcx.impl_of_assoc(id).is_some_and(|owner| {
            tcx.type_of(owner)
                .skip_binder()
                .ty_adt_def()
                .is_some_and(|d| d.did() == target)
        })
    {
        return false;
    }
    if decoder {
        tcx.item_name(target).as_str() == "WebPDecoder"
            && verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE_WEBP_DECODER",
                "md5=83e281048d54cefba1b2b7204c6dd7e2",
                "sha256=5d87dafa7ffe175a63c93bf5d170d490472a2540c42e492125834ee38684079c",
            )
    } else {
        tcx.item_name(target).as_str() == "WebPEncoder"
            && verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE_WEBP",
                "md5=fb50ab4642a49bdb2c88648217f67cbb",
                "sha256=e9c0edea35a75f0388465da59f4cf2925a4305a820077cfba09ffce2ba1ca305",
            )
    }
}

fn opening<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
    let E::Match(head, _, MatchSource::TryDesugar(_)) = expr.kind else {
        return None;
    };
    let E::Call(_, [mapped]) = head.kind else {
        return None;
    };
    let E::MethodCall(_, call, [mapper], _) = mapped.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(mapped.hir_id)?;
    let E::Call(fun, [arg]) = call.kind else {
        return None;
    };
    let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let (ok, _) = result_parts(tcx, check.expr_ty(call))?;
    if !matches!(fun.kind, E::Path(_))
        || tcx.item_name(method).as_str() != "map_err"
        || !tcx
            .impl_of_assoc(method)
            .is_some_and(|owner| result_parts(tcx, tcx.type_of(owner).skip_binder()).is_some())
        || !matches!(mapper.kind, E::Path(_))
        || !matches!(check.expr_ty(mapper).kind(), ty::FnDef(f, _) if f.is_local())
        || !operation(tcx, id, ok.ty_adt_def()?.did(), true)
        || tcx.item_name(id).as_str() != "new"
        || check.expr_ty(expr) != ok
        || !check.expr_adjustments(arg).is_empty()
    {
        return None;
    }
    Some(arg)
}

impl HostField {
    // Only the directly returned owner can carry a token. Literal siblings
    // cannot fail or divert control after a successful open. Output-only
    // constructors cannot be used as ordinary partial views by local callers.
    pub(crate) fn webp_opening<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<(hir::HirId, String)> {
        let tcx = types.tcx;
        let (owner, _) = result_parts(tcx, sig.output())?;
        let (target, name, declaration) = Self::layout(types, owner)?;
        let [source] = sig.inputs() else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, raw, _, None) = body.params[0].pat.kind else {
            return None;
        };
        let E::Call(ok, [record]) = direct_tail(body.value)?.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let E::Struct(_, fields, hir::StructTailExpr::None) = record.kind else {
            return None;
        };
        if !matches!(ok.kind, E::Path(_))
            || !matches!(check.expr_ty(ok).kind(), ty::FnDef(id, _) if matches!(tcx.def_kind(*id), DefKind::Ctor(..))
                && tcx.is_lang_item(tcx.parent(*id), crate::LangItem::ResultOk))
            || !check.expr_adjustments(record).is_empty()
            || check.expr_ty(record) != owner
            || !source.is_param(0)
            || !matches!(owner.kind(), ty::Adt(_, args) if args.type_at(0) == *source)
        {
            return None;
        }
        let mut found = false;
        for field in fields {
            let input = check.expr_ty(field.expr);
            if input.ty_adt_def().is_some_and(|d| d.did() == target) && !found {
                let reader = opening(tcx, check, field.expr)?;
                if loan_path_local(check, reader)? != raw || check.expr_ty(reader) != *source {
                    return None;
                }
                found = true;
            } else if !input.is_primitive() || !matches!(field.expr.kind, E::Lit(_)) {
                return None;
            }
        }
        if !found {
            return None;
        }
        let mut declarations = types.witness_declarations.borrow_mut();
        if declarations
            .entry(name.clone())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return None;
        }
        Some((record.hir_id, name))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn webp_opened_field(&self, field: &'tcx Expr<'tcx>) -> bool {
        opening(self.tcx, self.check.raw, field).is_some()
    }

    pub(super) fn webp_constructor(
        &mut self,
        site: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [writer] = args else { return Ok(None) };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let encoder = self.check.expr_ty(site);
        let ty::Adt(def, params) = *encoder.kind() else {
            return Ok(None);
        };
        let tcx = self.tcx;
        if !matches!(fun.kind, E::Path(_))
            || !operation(tcx, id, def.did(), false)
            || tcx.item_name(id).as_str() != "new"
            || self.parameter_index(writer).is_none()
            || !self.check.expr_adjustments(writer).is_empty()
            || !matches!(params.type_at(0).kind(), ty::Param(_))
            || self.check.expr_ty(writer) != params.type_at(0)
            || self.program.types.is_partial_view(encoder)
        {
            return Ok(None);
        }
        let Some(settings) = def.all_fields().find(|f| f.name.as_str() == "params") else {
            return Ok(None);
        };
        let settings = settings.ty(tcx, params).skip_normalization();
        if !settings.ty_adt_def().is_some_and(|d| {
            d.did().krate == id.krate
                && verified_definition(
                    tcx,
                    d.did(),
                    "BA_VERIFIED_IMAGE_WEBP_PARAMS",
                    "md5=1b317abd5b2ba7766807a1566ca87a1e",
                    "sha256=c03039845e3185c471792e3f214dc4022420ec09c7603632071cf604b034e5fe",
                )
        }) {
            return Ok(None);
        }
        let owner = self.ty(encoder)?;
        let params = self.ty(settings)?;
        let output = self.expr(writer)?;
        Ok(Some(format!(
            "{owner} {{ writer: move {output}, icc_profile: [], exif_metadata: [], \
            xmp_metadata: [], params: {params} {{ use_predictor_transform: true, \
            use_lossy: false, lossy_quality: 95u8 }} }}"
        )))
    }

    pub(super) fn webp_result(&mut self, site: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !self.key.is_original() {
            return Ok(None);
        }
        let Some((ok, error)) = result_parts(tcx, self.check.expr_ty(site)) else {
            return Ok(None);
        };
        let (name, stream, args, signature, call) = match site.kind {
            E::Call(fun, [reader])
                if self.program.functions[&self.key]
                    .output_constructor
                    .is_some() =>
            {
                let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
                    return Ok(None);
                };
                let ty::Adt(def, args) = *ok.kind() else {
                    return Ok(None);
                };
                if !operation(tcx, id, def.did(), true)
                    || tcx.item_name(id).as_str() != "new"
                    || self.parameter_index(reader) != Some(0)
                    || !self.check.expr_adjustments(reader).is_empty()
                    || !args.type_at(0).is_param(0)
                    || self.check.expr_ty(reader) != args.type_at(0)
                {
                    return Ok(None);
                }
                (
                    "BaWebPOpen",
                    "BaWebPReader",
                    args,
                    format!("open(reader: u64) -> std.Result<u64, {}>", self.ty(error)?),
                    format!("open(BaWebPReader.into_host(move {}))", self.expr(reader)?),
                )
            }
            E::MethodCall(_, receiver, [data, width, height, color], _) if ok.is_unit() => {
                let Some(id) = self.check.type_dependent_def_id(site.hir_id) else {
                    return Ok(None);
                };
                let encoder = self.check.expr_ty(receiver);
                let ty::Adt(def, args) = *encoder.kind() else {
                    return Ok(None);
                };
                let input = self.check.expr_ty(data);
                let model = self.check.expr_ty(color);
                if !operation(tcx, id, def.did(), false)
                    || tcx.item_name(id).as_str() != "encode"
                    || !matches!(args.type_at(0).kind(), ty::Param(_))
                    || self.program.types.is_partial_view(encoder)
                    || !self.local_field_place(receiver)
                    || !self.check.expr_adjustments(receiver).is_empty()
                    || !matches!(*input.kind(), ty::Ref(_, t, hir::Mutability::Not)
                        if matches!(*t.kind(), ty::Slice(u) if u == tcx.types.u8))
                    || self.parameter_index(data).is_none()
                    || !builtin_reborrow(self.check.expr_adjustments(data))
                    || ![width, height].iter().all(|arg| {
                        self.parameter_index(arg).is_some()
                            && self.check.expr_ty(arg) == tcx.types.u32
                            && self.check.expr_adjustments(arg).is_empty()
                    })
                    || !self.fixed_local(color)
                    || !self.check.expr_adjustments(color).is_empty()
                    || !model.ty_adt_def().is_some_and(|d| {
                        d.did().krate == id.krate && tcx.item_name(d.did()).as_str() == "ColorType"
                    })
                {
                    return Ok(None);
                }
                self.ty(encoder)?;
                let record = self.program.types.external_name(def.did());
                let color_ty = self.ty(model)?;
                let result = self.ty(self.check.expr_ty(site))?;
                let source = self.expr(receiver)?;
                let data = self.expr(data)?;
                let w = self.expr(width)?;
                let h = self.expr(height)?;
                let color = self.expr(color)?;
                // Transfer just the writer into the host. Metadata and settings
                // come directly from the consumed Blood record, in field order.
                let state = format!(
                    "{record}<u64> {{ writer: BaWebPWriter.into_host(move {source}.writer), \
                     icc_profile: move {source}.icc_profile, exif_metadata: move {source}.exif_metadata, \
                     xmp_metadata: move {source}.xmp_metadata, params: {source}.params }}"
                );
                (
                    "BaWebPEncode",
                    "BaWebPWriter",
                    args,
                    format!(
                        "encode(move encoder: {record}<u64>, data: [u8], width: u32, height: u32, color: {color_ty}) -> {result}"
                    ),
                    format!("encode(move {state}, {data}, {w}, {h}, {color})"),
                )
            }
            _ => return Ok(None),
        };
        // A trait can identify a stream but cannot bind a host service. Keep
        // the actual I/O effect explicit and propagate it to forwarding callers.
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        for (symbol, declaration) in [
            (
                stream,
                format!("pub trait {stream} {{\n    fn into_host(move stream: Self) -> u64\n}}"),
            ),
            (
                name,
                format!("pub service {name} {{\n    fn {signature};\n}}"),
            ),
        ] {
            if declarations
                .entry(symbol.into())
                .or_insert_with(|| declaration.clone())
                != &declaration
            {
                return Err("conflicting WebP operation".into());
            }
        }
        self.method_witnesses
            .push((rustc_span::Symbol::intern(stream), args));
        self.effects.needs.insert(name.into());
        self.std_results.insert(site.hir_id);
        Ok(Some(format!("{name}.{call}")))
    }
}
