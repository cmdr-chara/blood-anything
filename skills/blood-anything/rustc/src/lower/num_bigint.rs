use super::*;
use crate::types::{NumBigIntKind, num_bigint_kind};

// num-bigint 0.4.8 implements the immutable mathematical integer domain.
// Accept only the pinned release files; a same-named crate or edited registry
// source cannot use this bridge.
fn pinned_num_bigint_file(tcx: TyCtxt<'_>, id: DefId) -> bool {
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    matches!(
        file.src_hash.to_string().as_str(),
        // src/biguint.rs and src/bigint.rs
        "md5=0f470c2d987f743100a79af8cb048a29"
            | "sha256=b2a37538d35c0e7683ce3d311109a7dd59cf498635855598c42b2267c0ce5384"
            | "md5=c648e406b0381d98b6a2e762ea5ad858"
            | "sha256=bbed782925af8f9a3c15a02f94154548df92f37aee6b8593597d192533f25c13"
            // conversion implementations
            | "md5=fed7984781aedf5cf04028fb5ec882bf"
            | "sha256=f4daf2e5e48fc5f9cd91d70f35574aca00ed27ced8e63f56dcc216dc6fb97dbc"
            | "md5=ad703ac2736bf84adc61ae6ea1d3fe50"
            | "sha256=da5ff804ae7be9b88b1f59837d4acad6fda6f39eb97c9fb63c1a7bd35ea2729f"
            // arithmetic implementations
            | "md5=2bb243e26ac074621741d63088d90e81"
            | "sha256=3361e240f8c77eb07ad4674c3f21fecdceeb98cb3ebad94bf02715fcf72f8cf7"
            | "md5=276cb5663bd6c1891be623d23267b625"
            | "sha256=cdc28e59a5dc6fe7dbad2d8d9514b49fe1bea061e82ebefe89c518f448dc8ba9"
            | "md5=cef8642a17d477c606e5da31adae13b9"
            | "sha256=30b244098074b11a43d632894cefec8496866b6d6384bd0852a18bddab4f1d38"
            | "md5=d9d627214d3aeb5a017a2fafac3ae835"
            | "sha256=c2aa7e0fbfc7747099d0eec77efdedaa8d79cff88b1587d640d6b1c3c7dc0e4a"
            | "md5=73c6d9252d8ca830aa542d54343cc351"
            | "sha256=414a7d83d554eb7e48fcc36e8f71870f3cdf6f0718a1ffbd580fe83fe0fc0399"
            | "md5=9bb748ed4f98a42c1512df72da87b499"
            | "sha256=096ef437f5a3ac97320a77b2745cdf313cf908c6f140e893b18bd98aad71e73c"
            | "md5=8d5fa3bb9a4b6879b2dbc3dedecc2f0a"
            | "sha256=ded96527f0c3f3172ddd8dacfb98d27b32545ea4c64fe7a59af2c5c209324f5a"
            | "md5=801bb4159ff0a67bd31763f47021c178"
            | "sha256=dea89b4efb06b77bbbf07036c454d52f4d026658bcbacad1d15302c93d61b3dd"
            | "md5=8a73a25184a8df71b98aef077eb8f1d0"
            | "sha256=e71bde50a73fde40d8a25c68719db4a87e1640ab173171d1a1cbe7f2bcac2017"
            | "md5=ee1df9749a7e8dd4da3e3d7349f50d38"
            | "sha256=a3823654f022014c5ce2dc2fd97afa6696589d32a54cc4ec65e6c113e8613672"
            // shift implementations
            | "md5=67e83bf5830160194b560599b84af500"
            | "sha256=d8b96431e5d463237908ba7c519397698601b2ad55ddbb7f7320dafddeb88567"
            | "md5=7fe04372bfab2157b6c2ca6db62f708c"
            | "sha256=3f28bca2d52621133cdf567290645d30a746e663d8dacea29c172b5ed7ff3538"
            // forwarding operator macros in src/macros.rs; the whole archive
            // is independently pinned by BA_VERIFIED_NUM_BIGINT
            | "md5=59e6e6c9a0e1f45411fc23619157f4b8"
            | "sha256=4b8ae695a29bec4c3796aeb1b903843c4fbf841fe1763e6e2769bbee14588a37"
    )
}

fn bigint_self_type(tcx: TyCtxt<'_>, id: DefId) -> Option<NumBigIntKind> {
    let imp = tcx.impl_of_assoc(id)?;
    let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
    num_bigint_kind(tcx, self_ty)
}

pub(crate) fn pinned_bigint_method(tcx: TyCtxt<'_>, id: DefId) -> Option<NumBigIntKind> {
    if id.is_local()
        || tcx.crate_name(id.krate).as_str() != "num_bigint"
        || !pinned_num_bigint_file(tcx, id)
    {
        return None;
    }
    bigint_self_type(tcx, id)
}

fn unsigned_scalar(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Uint(..))
}

fn signed_scalar(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Int(..))
}

fn scalar_literal(ty: Ty<'_>, value: String) -> String {
    if !value.bytes().all(|b| b.is_ascii_digit() || b == b'_') {
        return value;
    }
    let suffix = match ty.kind() {
        ty::Uint(ty::UintTy::U8) => "u8",
        ty::Uint(ty::UintTy::U16) => "u16",
        ty::Uint(ty::UintTy::U32) => "u32",
        ty::Int(ty::IntTy::I8) => "i8",
        ty::Int(ty::IntTy::I16) => "i16",
        ty::Int(ty::IntTy::I32) => "i32",
        _ => return value,
    };
    format!("{value}{suffix}")
}

fn scalar_to_u64(ty: Ty<'_>, value: String) -> Option<String> {
    if !unsigned_scalar(ty) || crate::types::wide_int(ty) {
        return None;
    }
    Some(match ty.kind() {
        ty::Uint(ty::UintTy::U64) | ty::Uint(ty::UintTy::Usize) => value,
        _ => format!("{}.to_u64()", scalar_literal(ty, value)),
    })
}

fn scalar_to_i64(ty: Ty<'_>, value: String) -> Option<String> {
    if !signed_scalar(ty) || crate::types::wide_int(ty) {
        return None;
    }
    Some(match ty.kind() {
        ty::Int(ty::IntTy::I64) | ty::Int(ty::IntTy::Isize) => value,
        _ => format!("{}.to_i64()", scalar_literal(ty, value)),
    })
}

fn bigint_operation(name: &str) -> Option<&'static str> {
    Some(match name {
        "add" | "add_assign" => "add",
        "sub" | "sub_assign" => "sub",
        "mul" | "mul_assign" => "mul",
        "div" | "div_assign" => "div",
        "rem" | "rem_assign" => "rem",
        "bitand" | "bitand_assign" => "bit_and",
        "bitor" | "bitor_assign" => "bit_or",
        "bitxor" | "bitxor_assign" => "bit_xor",
        _ => return None,
    })
}

fn bigint_divrem(operation: &str, left: &str, right: &str) -> String {
    if matches!(operation, "div" | "rem") {
        format!(
            "{{ assert {right} != std.bigint.BigInt.zero()\nmatch (try std.bigint.BigInt.{operation}({left}, {right})) {{ .Ok(baValue) => baValue, .Err(_) => {{ assert false }} }} }}"
        )
    } else {
        format!("std.bigint.BigInt.{operation}({left}, {right})")
    }
}

fn pinned_bigint_trait_impl(tcx: TyCtxt<'_>, tr: DefId, kind: NumBigIntKind) -> bool {
    tcx.all_impls(tr).any(|imp| {
        tcx.impl_polarity(imp) == ty::ImplPolarity::Positive
            && tcx.defaultness(imp).is_final()
            && pinned_num_bigint_file(tcx, imp)
            && num_bigint_kind(
                tcx,
                tcx.type_of(imp).instantiate_identity().skip_normalization(),
            ) == Some(kind)
    })
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn num_bigint_wrap(&mut self, ty: Ty<'tcx>, raw: String) -> Result<String, String> {
        if num_bigint_kind(self.tcx, ty) != Some(NumBigIntKind::Uint) {
            return Ok(raw);
        }
        let wrapper = self.ty(ty.peel_refs())?;
        Ok(format!("{wrapper} {{ raw: {raw} }}"))
    }

    pub(crate) fn num_bigint_unwrap(&self, ty: Ty<'tcx>, value: String) -> String {
        if num_bigint_kind(self.tcx, ty) == Some(NumBigIntKind::Uint) {
            format!("({value}).raw")
        } else {
            value
        }
    }

    fn num_bigint_unwrap_clone(&self, ty: Ty<'tcx>, value: String) -> String {
        format!("({}).clone()", self.num_bigint_unwrap(ty, value))
    }

    pub(crate) fn num_bigint_binary(
        &mut self,
        _e: &'tcx Expr<'tcx>,
        op: &str,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let left_input_ty = self.check.expr_ty(left);
        let right_input_ty = self.check.expr_ty(right);
        let left_ty = left_input_ty.peel_refs();
        let right_ty = right_input_ty.peel_refs();
        let Some(kind) = num_bigint_kind(self.tcx, left_ty) else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(_e.hir_id) else {
            return Ok(None);
        };
        let site = self.check.node_args(_e.hir_id);
        let (target, _) = self.resolved(id, site);
        let comparison = matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=");
        let verified = pinned_bigint_method(self.tcx, target) == Some(kind)
            || (comparison
                && target == id
                && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                    matches!(
                        self.tcx.def_path_str(tr).as_str(),
                        "core::cmp::PartialOrd"
                            | "std::cmp::PartialOrd"
                            | "core::cmp::PartialEq"
                            | "std::cmp::PartialEq"
                    ) && pinned_bigint_trait_impl(self.tcx, tr, kind)
                }));
        if !verified {
            return Ok(None);
        }
        if matches!(op, "<<" | ">>") {
            if kind != NumBigIntKind::Uint || !unsigned_scalar(right_ty) {
                return Ok(None);
            }
            let lhs = self.expr(left)?;
            let rhs = self.expr(right)?;
            let suffix = _e.hir_id.local_id.as_u32();
            let l = self.unique_local(format!("baBigL{suffix}"));
            let r = self.unique_local(format!("baBigR{suffix}"));
            let Some(bits) = scalar_to_u64(right_ty, r.clone()) else {
                return Ok(None);
            };
            let lv = self.num_bigint_unwrap(left_ty, l.clone());
            let operation = if op == "<<" { "shl" } else { "shr" };
            let raw = format!("std.bigint.BigInt.{operation}({lv}, {bits})");
            let value = self.num_bigint_wrap(left_ty, raw)?;
            let operand = self.ty(left_ty)?;
            let bits_ty = self.ty(right_ty)?;
            let lhs_init = if matches!(left_input_ty.kind(), ty::Ref(..)) {
                format!("({lhs}).clone()")
            } else {
                lhs
            };
            return Ok(Some(block(&[
                format!("let {l}: {operand} = {lhs_init}"),
                format!("let {r}: {bits_ty} = {rhs}"),
                value,
            ])));
        }
        if num_bigint_kind(self.tcx, right_ty) != Some(kind) {
            return Ok(None);
        }
        let operation = match op {
            "+" => "add",
            "-" => "sub",
            "*" => "mul",
            "/" => "div",
            "%" => "rem",
            "==" | "!=" => {
                let lhs = self.expr(left)?;
                let rhs = self.expr(right)?;
                let lhs = self.num_bigint_unwrap(left_ty, lhs);
                let rhs = self.num_bigint_unwrap(right_ty, rhs);
                return Ok(Some(format!("({lhs} {op} {rhs})")));
            }
            "<" | "<=" | ">" | ">=" => {
                let lhs = self.expr(left)?;
                let rhs = self.expr(right)?;
                let lhs = self.num_bigint_unwrap(left_ty, lhs);
                let rhs = self.num_bigint_unwrap(right_ty, rhs);
                return Ok(Some(format!("({lhs} {op} {rhs})")));
            }
            _ => return Ok(None),
        };
        if operation.starts_with("bit_") && kind != NumBigIntKind::Uint {
            return Ok(None);
        }
        let lhs = self.expr(left)?;
        let rhs = self.expr(right)?;
        let suffix = _e.hir_id.local_id.as_u32();
        let l = self.unique_local(format!("baBigL{suffix}"));
        let r = self.unique_local(format!("baBigR{suffix}"));
        let lv = self.num_bigint_unwrap(left_ty, l.clone());
        let rv = self.num_bigint_unwrap(right_ty, r.clone());
        let raw = if kind == NumBigIntKind::Uint && operation == "sub" {
            format!("{{ assert {lv} >= {rv}\nstd.bigint.BigInt.sub({lv}, {rv}) }}")
        } else {
            bigint_divrem(operation, &lv, &rv)
        };
        let value = self.num_bigint_wrap(left_ty, raw)?;
        let operand = self.ty(left_ty)?;
        let lhs_init = if matches!(left_input_ty.kind(), ty::Ref(..)) {
            format!("({lhs}).clone()")
        } else {
            lhs
        };
        let rhs_init = if matches!(right_input_ty.kind(), ty::Ref(..)) {
            format!("({rhs}).clone()")
        } else {
            rhs
        };
        Ok(Some(block(&[
            format!("let {l}: {operand} = {lhs_init}"),
            format!("let {r}: {operand} = {rhs_init}"),
            value,
        ])))
    }

    pub(crate) fn num_bigint_compound(
        &mut self,
        e: &'tcx Expr<'tcx>,
        place: &'tcx Expr<'tcx>,
        operand: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Result<Option<String>, String> {
        let place_ty = self.check.expr_ty(place).peel_refs();
        let operand_ty = self.check.expr_ty(operand).peel_refs();
        let Some(kind) = num_bigint_kind(self.tcx, place_ty) else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
        if pinned_bigint_method(self.tcx, target) != Some(kind) {
            return Ok(None);
        }
        let operation = bigint_operation(match op {
            "+=" => "add_assign",
            "-=" => "sub_assign",
            "*=" => "mul_assign",
            "/=" => "div_assign",
            "%=" => "rem_assign",
            "&=" => "bitand_assign",
            "|=" => "bitor_assign",
            "^=" => "bitxor_assign",
            _ => return Ok(None),
        })
        .expect("compound operation");
        if operation.starts_with("bit_") && kind != NumBigIntKind::Uint {
            return Ok(None);
        }
        let rhs_bigint = num_bigint_kind(self.tcx, operand_ty) == Some(kind);
        let scalar_unsigned = unsigned_scalar(operand_ty);
        let scalar_signed = signed_scalar(operand_ty) && kind == NumBigIntKind::Int;
        if !rhs_bigint && !scalar_unsigned && !scalar_signed {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let lhs = self
            .stable_compound_place(place, &mut lines, true)
            .map_err(|_| "big integer compound place".to_owned())?;
        let suffix = e.hir_id.local_id.as_u32();
        let raw = self.unique_local(format!("baBigOperand{suffix}"));
        let operand_blood = self.ty(operand_ty)?;
        lines.push(format!(
            "let {raw}: {operand_blood} = {}",
            self.expr(operand)?
        ));
        let rhs = if rhs_bigint {
            self.num_bigint_unwrap(operand_ty, raw.clone())
        } else if scalar_unsigned {
            let converted = scalar_to_u64(operand_ty, raw.clone())
                .ok_or("big integer unsigned operand".to_owned())?;
            format!("std.bigint.BigInt.from_u64({converted})")
        } else {
            let converted = scalar_to_i64(operand_ty, raw.clone())
                .ok_or("big integer signed operand".to_owned())?;
            format!("std.bigint.BigInt.from_i64({converted})")
        };
        let lhs_value = self.num_bigint_unwrap(place_ty, lhs.clone());
        let raw_value = if kind == NumBigIntKind::Uint && operation == "sub" {
            format!("{{ assert {lhs_value} >= {rhs}\nstd.bigint.BigInt.sub({lhs_value}, {rhs}) }}")
        } else {
            bigint_divrem(operation, &lhs_value, &rhs)
        };
        let value = self.num_bigint_wrap(place_ty, raw_value)?;
        lines.push(format!("{lhs} = {value}"));
        lines.extend(self.assignment_writebacks(place));
        Ok(Some(block(&lines)))
    }

    pub(super) fn num_bigint_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        target: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(kind) = pinned_bigint_method(self.tcx, target) else {
            return Ok(None);
        };
        let item_name = self.tcx.item_name(target);
        let name = item_name.as_str();
        let output = self.check.expr_ty(e);
        if args.is_empty()
            && matches!(name, "one" | "zero")
            && num_bigint_kind(self.tcx, output) == Some(kind)
        {
            let value = self.num_bigint_wrap(output, format!("std.bigint.BigInt.{name}()"))?;
            return Ok(Some(value));
        }
        if let [value] = args
            && matches!(name, "from" | "from_u64" | "from_i64")
        {
            let input_ty = self.check.expr_ty(value);
            let input = self.expr(value)?;
            let direct = num_bigint_kind(self.tcx, output) == Some(kind);
            let optional_payload = self
                .program
                .types
                .option_payload(output)
                .filter(|payload| num_bigint_kind(self.tcx, *payload) == Some(kind));
            if !direct && optional_payload.is_none() {
                return Ok(None);
            }
            let unsigned = scalar_to_u64(input_ty, input.clone())
                .map(|v| format!("std.bigint.BigInt.from_u64({v})"));
            let signed = scalar_to_i64(input_ty, input.clone())
                .map(|v| format!("std.bigint.BigInt.from_i64({v})"));
            let converted = if unsigned_scalar(input_ty) {
                unsigned
            } else if signed_scalar(input_ty) {
                signed
            } else {
                None
            };
            let Some(converted) = converted else {
                return Ok(None);
            };
            if direct {
                if kind == NumBigIntKind::Uint && signed_scalar(input_ty) {
                    return Err("negative-capable direct BigUint conversion".into());
                }
                let wrapped = self.num_bigint_wrap(output, converted)?;
                return Ok(Some(wrapped));
            }
            let payload = optional_payload.expect("optional bigint payload");
            let result = self.ty(output)?;
            if kind == NumBigIntKind::Uint && signed_scalar(input_ty) {
                let local = self.unique_local(format!("baBigInput{}", e.hir_id.local_id.as_u32()));
                let widened = scalar_to_i64(input_ty, local.clone())
                    .ok_or("big integer signed conversion".to_owned())?;
                let wrapped = self
                    .num_bigint_wrap(payload, format!("std.bigint.BigInt.from_i64({widened})"))?;
                return Ok(Some(block(&[
                    format!("let {local}: {} = {input}", self.ty(input_ty)?),
                    format!(
                        "if {local} >= 0 {{ {result}.Some({wrapped}) }} else {{ {result}.None }}"
                    ),
                ])));
            }
            let wrapped = self.num_bigint_wrap(payload, converted)?;
            return Ok(Some(format!("{result}.Some({wrapped})")));
        }
        if let [bytes] = args
            && name == "from_bytes_le"
            && kind == NumBigIntKind::Uint
            && num_bigint_kind(self.tcx, output) == Some(kind)
        {
            let input_ty = self.check.expr_ty(bytes).peel_refs();
            let vec_u8 = matches!(input_ty.kind(), ty::Adt(def, params)
                if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && params.type_at(0) == self.tcx.types.u8
                    && self.program.types.global_allocator(params));
            if !vec_u8
                && !matches!(input_ty.kind(), ty::Slice(element) | ty::Array(element, _) if *element == self.tcx.types.u8)
            {
                return Ok(None);
            }
            let mut input = self.expr(bytes)?;
            if matches!(input_ty.kind(), ty::Adt(def, _) if self.tcx.is_diagnostic_item(sym::Vec, def.did()))
            {
                input = format!("({input})[..]");
            }
            self.helper("baBigFromBytesLe");
            let raw = format!("baBigFromBytesLe({input})");
            return Ok(Some(self.num_bigint_wrap(output, raw)?));
        }
        if let [text, radix] = args
            && matches!(name, "from_str_radix" | "parse_bytes")
            && kind == NumBigIntKind::Uint
        {
            let payload = if num_bigint_kind(self.tcx, output) == Some(kind) {
                output
            } else if let Some(payload) = self
                .program
                .types
                .option_payload(output)
                .filter(|payload| num_bigint_kind(self.tcx, *payload) == Some(kind))
            {
                payload
            } else if name == "from_str_radix"
                && let Some((payload, _)) = result_parts(self.tcx, output)
                && num_bigint_kind(self.tcx, payload) == Some(kind)
            {
                // Parse errors do not expose a representable payload in Blood.
                // Like the primitive integer parser bridge, keep only the
                // success half; consumers that expose error details remain
                // unsupported separately.
                payload
            } else {
                return Ok(None);
            };
            let radix_ty = self.check.expr_ty(radix);
            if !matches!(radix_ty.kind(), ty::Uint(ty::UintTy::U32)) {
                return Ok(None);
            }
            let text_ty = self.check.expr_ty(text).peel_refs();
            let vec_u8 = matches!(text_ty.kind(), ty::Adt(def, params)
                if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && params.type_at(0) == self.tcx.types.u8
                    && self.program.types.global_allocator(params));
            if !(text_ty.is_str()
                || vec_u8
                || matches!(text_ty.kind(), ty::Slice(element) | ty::Array(element, _) if *element == self.tcx.types.u8))
            {
                return Ok(None);
            }
            let mut text_input = self.expr(text)?;
            if vec_u8 {
                text_input = format!("({text_input})[..]");
            }
            let radix_input = self.expr(radix)?;
            let suffix = e.hir_id.local_id.as_u32();
            let bytes_local = self.unique_local(format!("baBigParseBytes{suffix}"));
            let radix_local = self.unique_local(format!("baBigParseRadix{suffix}"));
            let parse_helper = if name == "parse_bytes" {
                self.helper("baBigParseBytesRadix");
                "baBigParseBytesRadix"
            } else {
                self.helper("baBigParseRadix");
                "baBigParseRadix"
            };
            let wrapped_payload_type = self.ty(payload)?;
            let wrap_one = self.num_bigint_wrap(payload, "baBigDigits".into())?;
            let (success, failure) = if name == "from_str_radix" {
                (
                    format!("Result<{wrapped_payload_type}, ()>.Ok({wrap_one})"),
                    format!("Result<{wrapped_payload_type}, ()>.Err(())"),
                )
            } else {
                (
                    format!("Option<{wrapped_payload_type}>.Some({wrap_one})"),
                    format!("Option<{wrapped_payload_type}>.None"),
                )
            };
            return Ok(Some(block(&[
                format!("let {bytes_local}: [u8] = {text_input}"),
                format!("let {radix_local}: u32 = {radix_input}"),
                format!(
                    "match {parse_helper}({bytes_local}, ({radix_local}).to_u64()) {{ .Some(baBigDigits) => {success}, .None => {failure} }}"
                ),
            ])));
        }
        let _ = e;
        Ok(None)
    }

    pub(super) fn num_bigint_method_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        target: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(kind) = pinned_bigint_method(self.tcx, target) else {
            return Ok(None);
        };
        let item_name = self.tcx.item_name(target);
        let name = item_name.as_str();
        if matches!(name, "cmp" | "eq")
            && let [other] = args
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let other_ty = self.check.expr_ty(other).peel_refs();
            if num_bigint_kind(self.tcx, receiver_ty) != Some(kind)
                || num_bigint_kind(self.tcx, other_ty) != Some(kind)
            {
                return Ok(None);
            }
            let left = self.expr(receiver)?;
            let right = self.expr(other)?;
            let suffix = e.hir_id.local_id.as_u32();
            let l = self.unique_local(format!("baBigCmpL{suffix}"));
            let r = self.unique_local(format!("baBigCmpR{suffix}"));
            let lv = self.num_bigint_unwrap(receiver_ty, l.clone());
            let rv = self.num_bigint_unwrap(other_ty, r.clone());
            let value = if name == "cmp" {
                let order = self.ty(self.check.expr_ty(e))?;
                crate::program::ordering_expression(&lv, &rv, &order)
            } else {
                format!("({lv} == {rv})")
            };
            let operand = self.ty(receiver_ty)?;
            return Ok(Some(block(&[
                format!("let {l}: {operand} = ({left}).clone()"),
                format!("let {r}: {operand} = ({right}).clone()"),
                value,
            ])));
        }
        if name == "to_u64" && args.is_empty() {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let input = self.expr(receiver)?;
            let suffix = e.hir_id.local_id.as_u32();
            let local = self.unique_local(format!("baBigToU64{suffix}"));
            let raw = self.num_bigint_unwrap_clone(receiver_ty, local.clone());
            let result = self.ty(self.check.expr_ty(e))?;
            let operand = self.ty(receiver_ty)?;
            let max = "std.bigint.BigInt.from_u64(18446744073709551615u64)";
            return Ok(Some(block(&[
                format!("let {local}: {operand} = ({input}).clone()"),
                format!(
                    "if {raw} >= std.bigint.BigInt.zero() && {raw} <= {max} {{ {result}.Some(match (try std.bigint.BigInt.to_u64_checked({raw})) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}) }} else {{ {result}.None }}"
                ),
            ])));
        }
        if name == "is_zero" && args.is_empty() {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let input = self.expr(receiver)?;
            let raw = self.num_bigint_unwrap_clone(receiver_ty, input);
            return Ok(Some(format!("({raw} == std.bigint.BigInt.zero())")));
        }
        if name == "trailing_zeros" && args.is_empty() && kind == NumBigIntKind::Uint {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let input = self.expr(receiver)?;
            let raw = self.num_bigint_unwrap_clone(receiver_ty, input);
            self.helper("baBigTrailingZeros");
            return Ok(Some(format!("baBigTrailingZeros({raw})")));
        }
        if name == "to_str_radix"
            && let [radix] = args
            && kind == NumBigIntKind::Uint
            && matches!(self.check.expr_ty(radix).kind(), ty::Uint(ty::UintTy::U32))
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let input = self.expr(receiver)?;
            let radix_input = self.expr(radix)?;
            let suffix = e.hir_id.local_id.as_u32();
            let local = self.unique_local(format!("baBigRadixValue{suffix}"));
            let radix_local = self.unique_local(format!("baBigRadixBase{suffix}"));
            let operand = self.ty(receiver_ty)?;
            let raw = self.num_bigint_unwrap_clone(receiver_ty, local.clone());
            return Ok(Some(block(&[
                format!("let {local}: {operand} = ({input}).clone()"),
                format!("let {radix_local}: u32 = {radix_input}"),
                format!("std.bigint.BigInt.to_str_radix({raw}, {radix_local})"),
            ])));
        }
        if name == "to_bytes_le" && args.is_empty() && kind == NumBigIntKind::Uint {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let input = self.expr(receiver)?;
            let raw = self.num_bigint_unwrap_clone(receiver_ty, input);
            self.helper("baBigToBytesLe");
            return Ok(Some(format!("baBigToBytesLe({raw})")));
        }
        if name == "set_bit"
            && let [bit, set] = args
            && kind == NumBigIntKind::Uint
        {
            let place_ty = self.check.expr_ty(receiver).peel_refs();
            if num_bigint_kind(self.tcx, place_ty) != Some(kind)
                || !matches!(self.check.expr_ty(bit).kind(), ty::Uint(ty::UintTy::U64))
                || !self.check.expr_ty(set).is_bool()
            {
                return Ok(None);
            }
            let mut lines = Vec::new();
            let stable = self
                .stable_compound_place(receiver, &mut lines, true)
                .map_err(|_| "big integer set_bit place".to_owned())?;
            let suffix = e.hir_id.local_id.as_u32();
            let bit_local = self.unique_local(format!("baBigSetBitAt{suffix}"));
            let set_local = self.unique_local(format!("baBigSetBitValue{suffix}"));
            lines.push(format!("let {bit_local}: u64 = {}", self.expr(bit)?));
            lines.push(format!("let {set_local}: bool = {}", self.expr(set)?));
            self.helper("baBigSetBit");
            let updated = self.num_bigint_wrap(
                place_ty,
                format!("baBigSetBit((({stable}).raw).clone(), {bit_local}, {set_local})"),
            )?;
            lines.push(format!("{stable} = {updated}"));
            lines.extend(self.assignment_writebacks(receiver));
            return Ok(Some(block(&lines)));
        }
        if name == "modpow"
            && let [exponent, modulus] = args
            && kind == NumBigIntKind::Uint
            && num_bigint_kind(self.tcx, self.check.expr_ty(e)) == Some(kind)
            && num_bigint_kind(self.tcx, self.check.expr_ty(exponent).peel_refs()) == Some(kind)
            && num_bigint_kind(self.tcx, self.check.expr_ty(modulus).peel_refs()) == Some(kind)
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let exponent_ty = self.check.expr_ty(exponent).peel_refs();
            let modulus_ty = self.check.expr_ty(modulus).peel_refs();
            let base_input = self.expr(receiver)?;
            let exponent_input = self.expr(exponent)?;
            let modulus_input = self.expr(modulus)?;
            let suffix = e.hir_id.local_id.as_u32();
            let base = self.unique_local(format!("baBigModBase{suffix}"));
            let exp = self.unique_local(format!("baBigModExp{suffix}"));
            let modulu = self.unique_local(format!("baBigModMod{suffix}"));
            let operand = self.ty(receiver_ty)?;
            let base_raw = self.num_bigint_unwrap(receiver_ty, base.clone());
            let exp_raw = self.num_bigint_unwrap(exponent_ty, exp.clone());
            let mod_raw = self.num_bigint_unwrap(modulus_ty, modulu.clone());
            self.helper("baBigModpow");
            let raw = format!("baBigModpow({base_raw}, {exp_raw}, {mod_raw})");
            let value = self.num_bigint_wrap(self.check.expr_ty(e), raw)?;
            return Ok(Some(block(&[
                format!("let {base}: {operand} = ({base_input}).clone()"),
                format!("let {exp}: {operand} = ({exponent_input}).clone()"),
                format!("let {modulu}: {operand} = ({modulus_input}).clone()"),
                value,
            ])));
        }
        if name == "pow"
            && let [exponent] = args
            && num_bigint_kind(self.tcx, self.check.expr_ty(e)) == Some(kind)
            && matches!(
                self.check.expr_ty(exponent).kind(),
                ty::Uint(ty::UintTy::U32)
            )
        {
            let base = self.expr(receiver)?;
            let exp = self.expr(exponent)?;
            let receiver_ty = self.check.expr_ty(receiver);
            let base = self.num_bigint_unwrap(receiver_ty, base);
            let raw = format!("std.bigint.BigInt.pow(({base}).clone(), {exp})");
            return Ok(Some(self.num_bigint_wrap(self.check.expr_ty(e), raw)?));
        }
        Ok(None)
    }
}
