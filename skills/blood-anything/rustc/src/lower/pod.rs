//! Byte conversions for the verified bytemuck release. Shared views can
//! become owned only at the return boundary or at an explicit copy.
use super::*;
use crate::LangItem;
use crate::program::strip_trivial_hir;
use rustc_span::Symbol;

pub(super) fn verified_bytemuck(tcx: TyCtxt<'_>, id: DefId, path: &str) -> bool {
    !id.is_local()
        && tcx.def_path_str(id) == path
        && verified_definition(
            tcx,
            id,
            "BA_VERIFIED_BYTEMUCK",
            "md5=d94d2a070fc71fa9aaa4de4c7c0b9c36",
            "sha256=d4256f4efdfaf8ef19dbcef82777e740dcb9f3b78d44c3836fec611b26294cce",
        )
}

fn verified_pod_cast(tcx: TyCtxt<'_>, id: DefId) -> bool {
    verified_bytemuck(tcx, id, "bytemuck::cast_slice")
}

// Scalar-to-byte casts preserve every bit and cannot fail due to
// alignment or a remainder. Only replace a direct shared return, where
// the normal slice snapshot contract owns the complete result.
pub(super) fn pod_byte_snapshot<'tcx>(
    check: &Checked<'tcx>,
    tail: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
    let (source, element) = scalar_byte_source(check, tail)?;
    // Preserve the existing live view for a direct identity cast.
    (element != check.tcx.types.u8).then_some((source, element))
}

// A match can leave each arm with an owned snapshot when every branch
// directly returns a verified byte cast. Do not copy an intermediate cast
// whose address, aliasing or lifetime could be observed by a consumer.
pub(super) fn pod_byte_match<'tcx>(check: &Checked<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    let E::Match(_, arms, MatchSource::Normal) = expr.kind else {
        return false;
    };
    let mut wider = false;
    for arm in arms {
        let Some((_, element)) = scalar_byte_source(check, strip_trivial_hir(arm.body)) else {
            return false;
        };
        if arm.guard.is_some()
            || !crate::program::builtin_reborrow(check.expr_adjustments(arm.body))
        {
            return false;
        }
        wider |= element != check.tcx.types.u8;
    }
    wider
}

fn pod_byte_scalar(element: Ty<'_>) -> bool {
    matches!(
        element.kind(),
        ty::Uint(ty::UintTy::U8 | ty::UintTy::U16 | ty::UintTy::U32 | ty::UintTy::U64)
            | ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)
    )
}

fn scalar_byte_source<'tcx>(
    check: &Checked<'tcx>,
    tail: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
    pod_byte_source(check, tail).filter(|(_, ty)| pod_byte_scalar(*ty))
}

fn pod_byte_source<'tcx>(
    check: &Checked<'tcx>,
    tail: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
    let E::Call(fun, [input]) = tail.kind else {
        return None;
    };
    let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    if !matches!(fun.kind, E::Path(_)) || !verified_pod_cast(check.tcx, id) {
        return None;
    }
    let ty::Ref(_, slice, hir::Mutability::Not) = *check.expr_ty(input).kind() else {
        return None;
    };
    let ty::Slice(element) = *slice.kind() else {
        return None;
    };
    let args = args.skip_binder();
    if args.type_at(0) != element
        || args.type_at(1) != check.tcx.types.u8
        || check.expr_ty_adjusted(input).peel_refs() != slice
        || !crate::types::shared_slice(check.expr_ty(tail))
    {
        return None;
    }
    Some((input, element))
}

impl<'tcx> Lower<'_, 'tcx> {
    // pod_read_unaligned accepts precisely one value's worth of bytes.
    // Assemble scalar bits instead of dereferencing the unaligned address.
    pub(super) fn pod_read_unaligned(
        &mut self,
        call: &'tcx Expr<'tcx>,
        id: DefId,
        input: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !verified_bytemuck(self.tcx, id, "bytemuck::pod_read_unaligned") {
            return Ok(None);
        }
        let output = self.check.expr_ty(call);
        let (element, len) = match *output.kind() {
            ty::Array(element, size) => (
                element,
                Some(
                    size.try_to_target_usize(self.tcx)
                        .ok_or("symbolic POD length")?,
                ),
            ),
            _ => (output, None),
        };
        if !pod_byte_scalar(element)
            || !crate::types::shared_slice(self.check.expr_ty(input))
            || self.check.expr_ty(input).peel_refs()
                != self.check.expr_ty_adjusted(input).peel_refs()
        {
            return Err("unsupported unaligned POD read".into());
        }
        let bytes = self.scalar_width(element).ok_or("unsupported POD width")? / 8;
        let size = bytes
            .checked_mul(len.unwrap_or(1))
            .ok_or("POD byte count")?;
        let source = self.unique_local("baPodSource".into());
        let mut lines = vec![
            format!("let {source}: [u8] = {}", self.expr(input)?),
            format!("assert {source}.len() == {size}u64"),
        ];
        let big = self.big_endian_bytes("from_ne_bytes");
        if let Some(len) = len {
            let result = self.unique_local("baPodValues".into());
            let index = self.unique_local("baPodIndex".into());
            let at = self.unique_local("baPodOffset".into());
            let value = self.scalar_from_bytes(element, &source, Some(&at), big)?;
            let zero = scalar_default(element).ok_or("POD scalar initial value")?;
            lines.push(format!(
                "let {result}: {} = [{zero}{}; {len}]",
                self.ty(output)?,
                self.ty(element)?
            ));
            lines.push(format!(
                "for {index} in 0u64..{len}u64 {}",
                block(&[
                    format!("let {at} = {index} * {bytes}u64"),
                    format!("{result}[{index}] = {value}"),
                ])
            ));
            lines.push(result);
        } else {
            lines.push(self.scalar_from_bytes(element, &source, None, big)?);
        }
        Ok(Some(block(&lines)))
    }

    // Both slice::to_vec and ToOwned on [u8] consume the cast immediately.
    // The verified cast fixes the destination alignment to one, so even
    // zero-sized source elements have an exact byte representation.
    pub(super) fn owned_pod_copy(
        &mut self,
        cast: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((source, element)) = pod_byte_source(&self.check, cast) else {
            return Ok(None);
        };
        if !matches!(element.kind(), ty::Param(_)) {
            if pod_byte_scalar(element) && element != self.tcx.types.u8 {
                let code = self.expr(source)?;
                return self.pod_bytes(code, element).map(Some);
            }
            return Ok(None);
        }
        let tcx = self.tcx;
        if !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), element) {
            return Err("non-copy byte source".into());
        }
        let name = "BaPodBytes";
        let args = tcx.mk_args(&[element.into()]);
        self.method_witnesses.push((Symbol::intern(name), args));
        self.method_witnesses.push((Symbol::intern("Copy"), args));
        let mut declaration = format!(
            "pub trait {name} {{ fn append_bytes(value: Self, mut output: Vec<u8>) -> () }}"
        );
        for width in [8, 16, 32, 64] {
            for kind in ["u", "i", "f"] {
                if kind == "f" && width < 32 {
                    continue;
                }
                let convert = match kind {
                    "f" => "value.to_bits()".to_owned(),
                    "i" => format!("value.to_u{width}()"),
                    _ => "value".to_owned(),
                };
                let mut lines = vec![format!("let bits: u{width} = {convert}")];
                for byte in
                    Self::byte_expressions("bits", width, self.big_endian_bytes("to_ne_bytes"))
                {
                    lines.push(format!("output.push({byte})"));
                }
                declaration.push_str(&format!(
                    "\nimpl {name} for {kind}{width} {{\n    fn append_bytes(value: Self, mut output: Vec<u8>) -> () {}\n}}",
                    block(&lines),
                ));
            }
        }
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(name.into(), declaration);
        let values = self.unique_local("baPodSource".into());
        let result = self.unique_local("baPodBytes".into());
        let at = self.unique_local("baPodIndex".into());
        let ty = self.ty(element)?;
        Ok(Some(block(&[
            format!("let {values}: [{ty}] = {}", self.expr(source)?),
            format!("let {result}: Vec<u8> = []"),
            format!(
                "for {at} in 0u64..{values}.len() {{ {name}.append_bytes<{ty}>({values}[{at}], mut {result}) }}"
            ),
            result,
        ])))
    }

    // A byte cast consumed by the copy cannot escape. Bind the
    // scalar array first so a computed receiver runs exactly once.
    pub(super) fn pod_array_copy_source(
        &mut self,
        source: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if let E::Call(fun, [arg]) = source.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(id, params) = *self.check.expr_ty(fun).kind()
            && verified_pod_cast(self.tcx, id)
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, array) = arg.kind
            && let ty::Array(element, _) = *self.check.expr_ty(array).kind()
            && pod_byte_scalar(element)
            && params.skip_binder().type_at(0) == element
            && params.skip_binder().type_at(1) == self.tcx.types.u8
        {
            let input = self.unique_local("baCopyArray".into());
            let ty = self.ty(self.check.expr_ty(array))?;
            return Ok(Some(block(&[
                format!("let {input}: {ty} = {}", self.expr(array)?),
                self.pod_bytes(format!("{input}[..]"), element)?,
            ])));
        }
        Ok(None)
    }

    // Both arms must return exactly the bytes of the input vector. The
    // caller may truncate the vector first, so keep its original binding.
    // Never elide observable error handling or a custom conversion.
    pub(super) fn pod_vec_match(
        &self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        use crate::program::entry_fold::by_value;
        let tcx = self.tcx;
        let E::Call(fun, [input]) = head.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let [ok, err] = arms else { return None };
        if !matches!(fun.kind, E::Path(_))
            || id.is_local()
            || tcx.def_path_str(id) != "bytemuck::try_cast_vec"
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_BYTEMUCK_ALLOCATION",
                "md5=4dbb21c2ec1f0968aeedcbe111dc4caa",
                "sha256=423fbf8315392e5cd98eefb3102ad762723bcbe0c6109ee34eb3da0b2d2bb025",
            )
            || ok.guard.is_some()
            || err.guard.is_some()
        {
            return None;
        }
        self.expr_local(input)?;
        let element = self.program.types.vec_element(self.check.expr_ty(input))?;
        let args = args.skip_binder();
        let success = by_value(self.variant_field(ok.pat, LangItem::ResultOk)?)?;
        if !pod_byte_scalar(element)
            || args.type_at(0) != element
            || args.type_at(1) != tcx.types.u8
            || self.expr_local(strip_trivial_hir(ok.body))? != success
        {
            return None;
        }
        let failure = self.variant_field(err.pat, LangItem::ResultErr)?;
        let PatKind::Tuple([ignored, returned], dots) = failure.kind else {
            return None;
        };
        let fallback = strip_trivial_hir(err.body);
        let E::MethodCall(_, cast, [], _) = fallback.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(fallback.hir_id)?;
        let E::Call(callee, [borrow]) = cast.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, raw) = borrow.kind else {
            return None;
        };
        let ty::FnDef(cast_id, params) = *self.check.expr_ty(callee).kind() else {
            return None;
        };
        let params = params.skip_binder();
        (dots.as_opt_usize().is_none()
            && matches!(ignored.kind, PatKind::Wild)
            && self.expr_local(raw)? == by_value(returned)?
            && matches!(callee.kind, E::Path(_))
            && verified_pod_cast(tcx, cast_id)
            && params.type_at(0) == element
            && params.type_at(1) == tcx.types.u8
            && !method.is_local()
            && matches!(
                tcx.def_path_str(method).as_str(),
                "std::borrow::ToOwned::to_owned" | "alloc::borrow::ToOwned::to_owned"
            ))
        .then_some((input, element))
    }

    pub(super) fn pod_snapshot_return(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((input, element)) = pod_byte_snapshot(&self.check, strip_trivial_hir(expr)) else {
            return Ok(None);
        };
        let code = self.expr(input)?;
        self.pod_bytes(code, element).map(Some)
    }

    // Materialize each scalar once, in target byte order. Converting floats
    // via to_bits preserves signed zero and the full NaN payload.
    pub(super) fn pod_bytes(&mut self, code: String, element: Ty<'tcx>) -> Code {
        let width = self.scalar_width(element).ok_or("unsupported byte width")?;
        let source = self.unique_local("baPodSource".into());
        let result = self.unique_local("baPodBytes".into());
        let at = self.unique_local("baPodIndex".into());
        let bits = self.unique_local("baPodBits".into());
        let cast = if element.is_floating_point() {
            ".to_bits()".to_owned()
        } else if element.is_signed() {
            format!(".to_u{width}()")
        } else {
            String::new()
        };
        let mut body = vec![format!("let {bits}: u{width} = {source}[{at}]{cast}")];
        let big = self.tcx.data_layout.endian == rustc_abi::Endian::Big;
        for byte in Self::byte_expressions(&bits, width, big) {
            body.push(format!("{result}.push({byte})"));
        }
        Ok(block(&[
            format!("let {source}: [{}] = {code}", self.ty(element)?),
            format!("let {result}: Vec<u8> = []"),
            format!("for {at} in 0u64..{source}.len() {}", block(&body)),
            result,
        ]))
    }

    // Only the identity cast can keep the original storage as a live view.
    pub(super) fn pod_slice_byte_cast(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        fn_args: ty::GenericArgsRef<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !verified_pod_cast(tcx, id) {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(id)
            .instantiate(tcx, fn_args)
            .skip_normalization()
            .skip_binder();
        let [input] = sig.inputs() else {
            return Err("pod byte cast input".into());
        };
        let ty::Ref(_, input_slice, hir::Mutability::Not) = *input.kind() else {
            return Err("pod byte cast input".into());
        };
        let ty::Ref(_, output_slice, hir::Mutability::Not) = *sig.output().kind() else {
            return Err("pod byte cast output".into());
        };
        let ty::Slice(element) = *input_slice.kind() else {
            return Err("pod byte cast input".into());
        };
        let ty::Slice(output_element) = *output_slice.kind() else {
            return Err("pod byte cast output".into());
        };
        let byte = |ty: Ty<'tcx>| matches!(ty.kind(), ty::Uint(ty::UintTy::U8));
        if !byte(element)
            || !byte(output_element)
            || self.check.expr_ty(e).peel_refs() != output_slice
        {
            return Err("unsupported pod byte cast".into());
        }
        let source = self.unique_local(format!("baPodBytesSrc{}", e.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!(
                "let {source}: {} = {}",
                self.ty(input_slice)?,
                self.expr(value)?
            ),
            source,
        ])))
    }
}
