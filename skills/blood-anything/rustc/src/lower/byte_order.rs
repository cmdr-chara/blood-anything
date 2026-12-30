//! Local byteorder-lite cursors over fixed byte arrays. The borrowed slice
//! advances independently of its backing array, including on short I/O.
use super::{Code, E, Expr, Lower, MutableRangeAlias, Operation, block, intravisit, verified_definition};
use rustc_middle::ty;

#[derive(Clone, Copy)]
enum Width {
    Byte,
    Little,
    Big,
}

#[derive(Clone)]
pub(super) struct SliceIo {
    range: MutableRangeAlias,
    width: Width,
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    fn byte_width(&self, call: &Expr<'tcx>, write: bool) -> Option<Width> {
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let owner = tcx.trait_of_assoc(method)?;
        let expected = if write {
            "WriteBytesExt"
        } else {
            "ReadBytesExt"
        };
        if method.is_local()
            || tcx.crate_name(method.krate).as_str() != "byteorder_lite"
            || tcx.item_name(owner).as_str() != expected
            || !verified_definition(
                tcx,
                method,
                "BA_VERIFIED_BYTEORDER_LITE",
                "md5=fe0941ae95926f567f7cbb38d910d341",
                "sha256=09963cd6169270907475bb0fe8615718a1287aa3a8c0b653a77ba5b4acae0281",
            )
        {
            return None;
        }
        let args = self.check.node_args(call.hir_id);
        let ty::Ref(_, inner, mode) = *args.type_at(0).kind() else {
            return None;
        };
        if mode.is_mut() != write || !matches!(inner.kind(), ty::Slice(elem) if *elem == tcx.types.u8) {
            return None;
        }
        match (write, tcx.item_name(method).as_str()) {
            (true, "write_u8") | (false, "read_u8") => Some(Width::Byte),
            (true, "write_u16") | (false, "read_u16") => {
                let order = args.type_at(1).ty_adt_def()?.did();
                if order.krate != method.krate {
                    return None;
                }
                match tcx.item_name(order).as_str() {
                    "LittleEndian" => Some(Width::Little),
                    "BigEndian" => Some(Width::Big),
                    _ => None,
                }
            }
            _ => None,
        }
    }


    fn byteorder_write_width(&self, call: &Expr<'tcx>) -> Option<Width> {
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let owner = tcx.trait_of_assoc(method)?;
        if method.is_local()
            || tcx.crate_name(method.krate).as_str() != "byteorder_lite"
            || tcx.item_name(owner).as_str() != "WriteBytesExt"
            || !verified_definition(
                tcx,
                method,
                "BA_VERIFIED_BYTEORDER_LITE",
                "md5=fe0941ae95926f567f7cbb38d910d341",
                "sha256=09963cd6169270907475bb0fe8615718a1287aa3a8c0b653a77ba5b4acae0281",
            )
        {
            return None;
        }
        let args = self.check.node_args(call.hir_id);
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
        if instance.def_id() != method {
            return None;
        }
        match tcx.item_name(method).as_str() {
            "write_u8" => Some(Width::Byte),
            "write_u16" => {
                let order = args.type_at(1).ty_adt_def()?.did();
                if order.krate != method.krate {
                    return None;
                }
                match tcx.item_name(order).as_str() {
                    "LittleEndian" => Some(Width::Little),
                    "BigEndian" => Some(Width::Big),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // The verified byteorder-lite writer defaults serialize into a complete
    // fixed buffer and then make exactly one write_all call. Only apply this
    // to a mutable object witness represented by the enclosing function; a
    // concrete writer can have different ownership/view requirements and is
    // left to ordinary dispatch.
    pub(super) fn byte_order_object_write(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(width) = self.byteorder_write_width(e) else {
            return Ok(None);
        };
        let [value_arg] = args else {
            return Ok(None);
        };
        if !matches!(receiver.kind, E::Path(_))
            || !crate::program::object_reborrow(self.check.expr_adjustments(receiver))
        {
            return Ok(None);
        }
        let ty::Ref(_, object, crate::hir::Mutability::Mut) =
            *self.check.expr_ty_adjusted(receiver).kind()
        else {
            return Ok(None);
        };
        let Some(principal) = crate::types::dynamic(object) else {
            return Ok(None);
        };
        if !self.program.functions[&self.key]
            .object_names
            .contains_key(&principal)
        {
            return Err("byte order writer witness".into());
        }
        let writer = self.expr(receiver)?;
        let n = e.hir_id.local_id.as_u32();
        let input = self.unique_local(format!("baByteOrderValue{n}"));
        let bytes = self.unique_local(format!("baByteOrderBytes{n}"));
        let input_ty = self.ty(self.check.expr_ty(value_arg))?;
        let value = self.expr(value_arg)?;
        let mut lines = vec![format!("let {input}: {input_ty} = {value}")];
        let list = match width {
            Width::Byte => format!("[{input}]"),
            Width::Little => format!(
                "[({input} & 255u16).to_u8(), ({input} >> 8u16).to_u8()]"
            ),
            Width::Big => format!(
                "[({input} >> 8u16).to_u8(), ({input} & 255u16).to_u8()]"
            ),
        };
        lines.push(format!("let {bytes}: [u8] = {list}"));
        for (method_name, declaration, result) in [
            (
                "write",
                "fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError>",
                "std.Result<u64, BaIoError>",
            ),
            (
                "write_all",
                "fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError>",
                "std.Result<(), BaIoError>",
            ),
        ] {
            if let Some(dependency) = self
                .tcx
                .associated_items(principal)
                .in_definition_order()
                .find(|item| item.name().as_str() == method_name)
                && !self.operations.iter().any(|operation| operation.method == dependency.def_id)
            {
                self.operations.push(Operation {
                    owner: principal,
                    method: dependency.def_id,
                    name: method_name.into(),
                    declaration: declaration.into(),
                    result: result.into(),
                    arg_count: 2,
                    fallible: true,
                    error_value: false,
                    constant: false,
                    projection: None,
                    method_types: Vec::new(),
                    nested_witness: None,
                    witness: None,
                    byte_buffer_args: Vec::new(),
                });
            }
        }
        lines.push(format!(
            "BaTrait_std_io_Write.write_all(mut {writer}, {bytes})"
        ));
        self.std_results.insert(e.hir_id);
        Ok(Some(block(&lines)))
    }

    pub(super) fn bind_byte_order_slice(
        &mut self,
        body: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, array, [], _) = init.kind else {
            return Ok(false);
        };
        let Some(method) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        let write = match self.tcx.item_name(method).as_str() {
            "as_slice" => false,
            "as_mut_slice" => true,
            _ => return Ok(false),
        };
        if self.tcx.crate_name(method.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(method).is_some()
            || !matches!(self.check.expr_ty(array).kind(), ty::Array(elem, _) if *elem == self.tcx.types.u8)
            || self.expr_local(array).is_none()
            || !self.check.expr_adjustments(init).is_empty()
        {
            return Ok(false);
        }

        // Count direct calls only. A path used by a closure, rebinding, UFCS
        // or a second borrow cannot be represented by this private offset.
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            write: bool,
            calls: Vec<(hir::HirId, Width)>,
            queries: usize,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::MethodCall(_, receiver, args, _) = e.kind
                    && self.lower.expr_local(receiver) == Some(self.key)
                    && let Some(method) = self.lower.check.type_dependent_def_id(e.hir_id)
                {
                    if args.is_empty()
                        && self
                            .lower
                            .inherent_slice_method(method, &["is_empty", "len"])
                    {
                        self.queries += 1;
                    } else if let Some(width) = self.lower.byte_width(e, self.write) {
                        self.calls.push((e.hir_id, width));
                    }
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            lower: self,
            key,
            write,
            calls: Vec::new(),
            queries: 0,
        };
        intravisit::walk_block(&mut scan, body);
        if scan.calls.is_empty()
            || scan.calls.len() + scan.queries != self.local_use_count(body, key)
        {
            return Ok(false);
        }
        let calls = scan.calls;
        let base = self.expr(array)?;
        let start = self.unique_local("baByteOffset".into());
        let end = format!("{base}.len()");
        lines.push(format!("let {start} = 0u64"));
        self.bindings.insert(key, format!("{base}[{start}..{end}]"));
        let range = MutableRangeAlias { base, start, end };
        for (id, width) in calls {
            self.byte_order_calls.insert(
                id,
                SliceIo {
                    range: range.clone(),
                    width,
                },
            );
        }
        Ok(true)
    }

    pub(super) fn byte_order_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        io: SliceIo,
    ) -> Code {
        let MutableRangeAlias { base, start, end } = io.range;
        let mut lines = Vec::new();
        let result = self.unique_local("baIoResult".into());
        let result_ty = self.ty(self.check.expr_ty(e))?;
        let count = match io.width {
            Width::Byte => 1,
            _ => 2,
        };
        let (value, kind, message) = match args {
            [] => {
                let at = self.unique_local("baReadAt".into());
                lines.push(format!("let {at} = {start}"));
                lines.push(format!("{start} = if {end} - {at} < {count}u64 {{ {end} }} else {{ {at} + {count}u64 }}"));
                let first = format!("{base}[{at}]");
                let second = format!("{base}[{at} + 1u64]");
                let value = match io.width {
                    Width::Byte => first,
                    Width::Little => format!("{first}.to_u16() | ({second}.to_u16() << 8u16)"),
                    Width::Big => format!("({first}.to_u16() << 8u16) | {second}.to_u16()"),
                };
                (
                    format!("if {start} - {at} == {count}u64 {{ .Ok({value}) }}"),
                    "UnexpectedEof",
                    "failed to fill whole buffer",
                )
            }
            [arg] => {
                let input = self.unique_local("baWriteValue".into());
                let ty = self.ty(self.check.expr_ty(arg))?;
                let value = self.expr(arg)?;
                lines.push(format!("let {input}: {ty} = {value}"));
                let lo = format!("({input} & 255u16).to_u8()");
                let hi = format!("({input} >> 8u16).to_u8()");
                let bytes = match io.width {
                    Width::Byte => vec![input],
                    Width::Little => vec![lo, hi],
                    Width::Big => vec![hi, lo],
                };
                let available = self.unique_local("baRemaining".into());
                lines.push(format!("let {available} = {end} - {start}"));
                for byte in bytes {
                    lines.push(format!("if {start} < {end} {{ {base}[{start}] = {byte}; {start} = {start} + 1u64 }}"));
                }
                (
                    format!("if {available} >= {count}u64 {{ .Ok(()) }}"),
                    "WriteZero",
                    "failed to write whole buffer",
                )
            }
            _ => return Err("byte order arguments".into()),
        };
        lines.push(format!("let {result}: {result_ty} = {value} else {{ .Err(BaIoError {{ kind: .{kind}, message: \"{message}\" }}) }}"));
        lines.push(result);
        self.std_results.insert(e.hir_id);
        Ok(block(&lines))
    }
}
