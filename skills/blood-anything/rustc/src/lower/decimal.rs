use super::*;

// The same entry file defines Buffer and its two inherent methods. The
// driver checks Cargo identity and the entire release tree. Also bind each
// DefId to the exact file rustc compiled, including in renamed imports.
fn verified(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if id.is_local() {
        return false;
    }
    let (variable, md5, sha256) = match tcx.crate_name(id.krate).as_str() {
        "itoa" => (
            "BA_VERIFIED_ITOA",
            "md5=f38e64e5db7b494492e5b36df10dd0f8",
            "sha256=4289a1fc5c20e8927f4ce27d1d0f085ae0f9fe7b666462dce92bd36466e89829",
        ),
        "zmij" => (
            "BA_VERIFIED_ZMIJ",
            "md5=5bdc875323537c0481e43996bc998c1c",
            "sha256=0bdb8cd6a8835af08b5ca60956df283732f1b5aa940c750b1ec5dc78bf245b61",
        ),
        _ => return false,
    };
    let Some(path) = std::env::var_os(variable) else {
        return false;
    };
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    file.name.clone().into_local_path().as_deref() == Some(std::path::Path::new(&path))
        && [md5, sha256].contains(&file.src_hash.to_string().as_str())
}

fn buffer_method<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, buffer: Ty<'tcx>, name: &str) -> bool {
    let ty::Adt(def, _) = buffer.kind() else {
        return false;
    };
    tcx.def_kind(id) == DefKind::AssocFn
        && tcx.item_name(id).as_str() == name
        && id.krate == def.did().krate
        && verified(tcx, id)
        && verified(tcx, def.did())
        && tcx.item_name(def.did()).as_str() == "Buffer"
        && tcx.trait_of_assoc(id).is_none()
        && tcx.impl_of_assoc(id).is_some_and(|imp| {
            tcx.type_of(imp).instantiate_identity().skip_normalization() == buffer
        })
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn decimal_new(&self, e: &Expr<'tcx>) -> bool {
        let E::Call(fun, []) = e.kind else {
            return false;
        };
        matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
            if matches!(fun.kind, E::Path(_))
                && buffer_method(self.tcx, id, self.check.expr_ty(e), "new"))
    }

    // The boolean result records whether the verified entry point is the
    // finite-only method. zmij's checked `format` prepends its exact
    // nonfinite spellings before delegating to the same finite writer.
    pub(super) fn decimal_format_kind(&self, e: &Expr<'tcx>, receiver: &Expr<'tcx>) -> Option<bool> {
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        let ty = self.check.expr_ty(receiver);
        let crate_name = self.tcx.crate_name(id.krate);
        let finite = match crate_name.as_str() {
            "itoa" if buffer_method(self.tcx, id, ty, "format") => true,
            "zmij" if buffer_method(self.tcx, id, ty, "format_finite") => true,
            "zmij" if buffer_method(self.tcx, id, ty, "format") => false,
            _ => return None,
        };
        (matches!(self.check.expr_ty_adjusted(receiver).kind(),
            ty::Ref(_, inner, hir::Mutability::Mut) if *inner == ty)
            && matches!(self.check.expr_ty(e).kind(),
                ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str()))
        .then_some(finite)
    }

    pub(super) fn decimal_format(&self, e: &Expr<'tcx>, receiver: &Expr<'tcx>) -> bool {
        self.decimal_format_kind(e, receiver).is_some()
    }

    // Both buffers contain only MaybeUninit storage without Drop. Each
    // formatting method writes all returned bytes independently.
    // Reject any escape, replacement or other observation of the storage.
    pub(super) fn decimal_scratch_only(&self, b: &'tcx hir::Block<'tcx>, key: hir::HirId) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            invalid: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::MethodCall(_, recv, [arg], _) = e.kind
                    && self.lower.expr_local(recv) == Some(self.key)
                    && self.lower.decimal_format(e, recv)
                {
                    self.visit_expr(arg);
                    return;
                }
                if matches!(e.kind, E::Closure(_)) || self.lower.expr_local(e) == Some(self.key) {
                    self.invalid = true;
                    return;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            lower: self,
            key,
            invalid: false,
        };
        intravisit::walk_block(&mut scan, b);
        !scan.invalid
    }

    // Method identity used by MIR evaluation, where the receiver has already
    // been reborrowed. The formatting result is owned text in Blood: Rust's
    // shared result cannot coexist with another mutable use of the scratch
    // buffer, and each verified method writes all returned bytes independently.
    pub(super) fn decimal_method_kind(&self, id: DefId, receiver: Ty<'tcx>) -> Option<bool> {
        let buffer = receiver.peel_refs();
        let crate_name = self.tcx.crate_name(id.krate);
        let finite = match crate_name.as_str() {
            "itoa" if buffer_method(self.tcx, id, buffer, "format") => true,
            "zmij" if buffer_method(self.tcx, id, buffer, "format_finite") => true,
            "zmij" if buffer_method(self.tcx, id, buffer, "format") => false,
            _ => return None,
        };
        let sig = self.tcx.instantiate_bound_regions_with_erased(
            self.tcx.fn_sig(id).instantiate_identity().skip_normalization(),
        );
        (sig.inputs().len() == 2
            && matches!(sig.inputs()[0].kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == buffer)
            && matches!(sig.output().kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str()))
        .then_some(finite)
    }

    pub(super) fn decimal_scalar_text(&mut self, ty: Ty<'tcx>, value: String, finite: bool) -> Code {
        if let ty::Float(width) = ty.kind() {
            let helper = if finite { "baFloatDecimal" } else { "baFloatFormat" };
            self.helper(helper);
            return match width {
                ty::FloatTy::F32 => Ok(format!(
                    "{helper}(({value}).to_bits().to_u64(), true)"
                )),
                ty::FloatTy::F64 => Ok(format!("{helper}(({value}).to_bits(), false)")),
                _ => Err("unsupported decimal float width".into()),
            };
        }
        if !ty.is_integral() || wide_int(ty) {
            return Err("unproven decimal argument".into());
        }
        let conv = self.fmt_int_conv(ty, value)?;
        let push = if ty.is_signed() {
            "push_i64"
        } else {
            "push_u64"
        };
        let buf = self.unique_local("baDecimal".into());
        Ok(block(&[
            format!("let {buf} = \"\".clone()"),
            format!("std.text.{push}(mut {buf}, {conv})"),
            buf,
        ]))
    }

    pub(super) fn decimal_text(&mut self, arg: &'tcx Expr<'tcx>, finite: bool) -> Code {
        let ty = self.check.expr_ty(arg);
        if !self.check.expr_adjustments(arg).is_empty() {
            return Err("adjusted decimal argument".into());
        }
        if wide_int(ty) {
            if !ty.is_integral() {
                return Err("unproven decimal argument".into());
            }
            self.helper("baDecimal128");
            return Ok(format!(
                "baDecimal128({}, {})",
                self.wide_value(arg)?,
                ty.is_signed()
            ));
        }
        let value = self.expr(arg)?;
        self.decimal_scalar_text(ty, value, finite)
    }
}
