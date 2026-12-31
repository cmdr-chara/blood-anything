//! Fallible operations from qoi 0.4.1. The stream type stays generic. Its
//! witness receives the entire decoder, including the reader's current state.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn qoi_result(
        &mut self,
        site: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let (id, inputs, receiver) = match site.kind {
            E::Call(fun, args) if matches!(fun.kind, E::Path(_)) => {
                let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
                    return Ok(None);
                };
                (id, args, None)
            }
            E::MethodCall(_, receiver, args, _) => {
                let Some(id) = self.check.type_dependent_def_id(site.hir_id) else {
                    return Ok(None);
                };
                (id, args, Some(receiver))
            }
            _ => return Ok(None),
        };
        if id.is_local()
            || tcx.crate_name(id.krate).as_str() != "qoi"
            || !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
            || !tcx.visibility(id).is_public()
            || track_caller(tcx, id)
        {
            return Ok(None);
        }
        let output = self.check.expr_ty(site);
        let Some((ok, err)) = result_parts(tcx, output) else {
            return Ok(None);
        };
        if !err.ty_adt_def().is_some_and(|def| {
            def.did().krate == id.krate && tcx.item_name(def.did()).as_str() == "Error"
        }) || self.program.types.is_partial_view(err)
        {
            return Ok(None);
        }
        // Only direct byte slice parameters have the built-in AsRef/AsMut
        // behavior. A generic wrapper could run user code during conversion.
        let bytes = |e: &Expr<'tcx>, mode| {
            self.parameter_index(e).is_some()
                && self.check.expr_adjustments(e).is_empty()
                && matches!(*self.check.expr_ty(e).kind(), ty::Ref(_, t, m) if m == mode
                    && matches!(*t.kind(), ty::Slice(u) if u == tcx.types.u8))
        };
        let name = tcx.item_name(id);
        let (witness, declaration, call) = if let (None, [data, width, height]) = (receiver, inputs)
            && name.as_str() == "encode_to_vec"
            && tcx.def_kind(id) == DefKind::Fn
            && bytes(data, hir::Mutability::Not)
            && [width, height].iter().all(|arg| {
                self.parameter_index(arg).is_some()
                    && self.check.expr_adjustments(arg).is_empty()
                    && self.check.expr_ty(arg) == tcx.types.u32
            })
            && self.program.types.vec_element(ok) == Some(tcx.types.u8)
            && verified_definition(
                tcx, id, "BA_VERIFIED_QOI_ENCODE",
                "md5=2eda678369f19bbd7941af906fde4022",
                "sha256=73a88cc7671c904ce8e299c9cc06c83487060c792dbb90c5fdd5b6c86e5c7780",
            )
        {
            let service = "BaQoiEncode";
            let result = self.ty(output)?;
            let data = self.expr(data)?;
            let width = self.expr(width)?;
            let height = self.expr(height)?;
            self.effects.needs.insert(service.into());
            (
                service,
                format!("pub service {service} {{\n    fn encode_to_vec(data: [u8], width: u32, height: u32) -> {result};\n}}"),
                format!("{service}.encode_to_vec({data}, {width}, {height})"),
            )
        } else {
            if !self.key.is_original()
                || tcx.def_kind(id) != DefKind::AssocFn
                || tcx.trait_of_assoc(id).is_some()
                || !verified_definition(
                    tcx, id, "BA_VERIFIED_QOI",
                    "md5=8be11e3308141f1e9ffdd55919cb982d",
                    "sha256=f23cc1210a4eecb795590d16bf30a8314a7a04b86e4cddf43d72a384b615629b",
                )
            {
                return Ok(None);
            }
            let decoder = receiver.map_or(ok, |recv| self.check.expr_ty(recv));
            let ty::Adt(def, args) = *decoder.kind() else {
                return Ok(None);
            };
            if def.did().krate != id.krate
                || tcx.item_name(def.did()).as_str() != "Decoder"
                || args.len() != 1
                || !matches!(args.type_at(0).kind(), ty::Param(_))
                || self.program.types.is_partial_view(decoder)
            {
                return Ok(None);
            }
            self.ty(decoder)?;
            let record = self.program.types.external_name(def.did());
            let error = self.ty(err)?;
            let (witness, op, call) = match (name.as_str(), receiver, inputs) {
                ("from_stream", None, [reader])
                    if self.parameter_index(reader).is_some()
                        && self.check.expr_ty(reader) == args.type_at(0)
                        && self.check.expr_adjustments(reader).is_empty() =>
                {
                    (
                        "BaQoiOpen",
                        format!("from_stream(move reader: Self) -> std.Result<{record}<Self>, {error}>"),
                        format!("from_stream(move {})", self.expr(reader)?),
                    )
                }
                ("decode_to_buf", Some(place), [dst])
                    if ok.is_usize()
                        && self.local_field_place(place)
                        && self.mutable_parameter_root(place)
                        && matches!(self.check.expr_adjustments(place), [a] if matches!(a.kind, Adjust::Borrow(_))
                            && matches!(*a.target.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == decoder))
                        && bytes(dst, hir::Mutability::Mut) =>
                {
                    (
                        "BaQoiDecode",
                        format!("decode_to_buf(mut decoder: {record}<Self>, mut dst: [u8]) -> std.Result<u64, {error}>"),
                        format!("decode_to_buf(mut {}, mut {})", self.expr(place)?, self.expr(dst)?),
                    )
                }
                _ => return Ok(None),
            };
            self.method_witnesses.push((rustc_span::Symbol::intern(witness), args));
            (
                witness,
                format!("pub trait {witness} {{\n    fn {op}\n}}"),
                format!("{witness}.{call}"),
            )
        };
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations.entry(witness.into()).or_insert_with(|| declaration.clone()) != &declaration {
            return Err("conflicting QOI operation".into());
        }
        self.std_results.insert(site.hir_id);
        Ok(Some(call))
    }
}
