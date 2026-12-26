use super::{Lower, block};
use crate::program::strip_trivial_hir;
use hir::{Expr, ExprKind as E, Mutability, UnOp};
use rustc_middle::ty::{self, TyCtxt};
use rustc_span::def_id::DefId;

#[derive(Clone)]
pub(super) struct ByteCursor {
    pub buffer: String,
    pub cursor: String,
}

fn inherent_raw_pointer_method(tcx: TyCtxt<'_>, method: DefId, name: &str) -> bool {
    if tcx.item_name(method).as_str() != name {
        return false;
    }
    let Some(owner) = tcx.impl_of_assoc(method) else {
        return false;
    };
    if tcx.impl_opt_trait_ref(owner).is_some() {
        return false;
    }
    matches!(
        tcx.type_of(owner).skip_binder().kind(),
        ty::RawPtr(..)
    )
}

fn inherent_slice_ptr(tcx: TyCtxt<'_>, method: DefId) -> bool {
    if tcx.item_name(method).as_str() != "as_ptr" {
        return false;
    }
    let Some(owner) = tcx.impl_of_assoc(method) else {
        return false;
    };
    if tcx.impl_opt_trait_ref(owner).is_some() {
        return false;
    }
    tcx.type_of(owner).skip_binder().is_slice()
}

fn ptr_copy_name(tcx: TyCtxt<'_>, id: DefId) -> Option<&'static str> {
    let path = tcx.def_path_str(id);
    match path.as_str() {
        "core::ptr::copy" | "std::ptr::copy" => Some("copy"),
        "core::ptr::copy_nonoverlapping" | "std::ptr::copy_nonoverlapping" => {
            Some("copy_nonoverlapping")
        }
        _ => None,
    }
}

fn ptr_read_write_name(tcx: TyCtxt<'_>, id: DefId) -> Option<&'static str> {
    let path = tcx.def_path_str(id);
    match path.as_str() {
        "core::ptr::read" | "std::ptr::read" => Some("read"),
        "core::ptr::write" | "std::ptr::write" => Some("write"),
        _ => None,
    }
}

pub(super) enum ByteSource {
    Destination { cursor: String },
    Constant { source: String, cursor: String },
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    fn raw_u8(&self, expr: &Expr<'tcx>, mutable: Mutability) -> bool {
        matches!(
            self.check.expr_ty(expr).kind(),
            ty::RawPtr(pointee, mutability)
                if *mutability == mutable && matches!(pointee.kind(), ty::Uint(ty::UintTy::U8))
        )
    }

    // A pointer derived from the sole writer input is represented only by a
    // signed cursor. The buffer name travels with it so accidentally mixing
    // two provenance roots is impossible in this restricted ABI.
    pub(super) fn byte_cursor_code(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let expr = strip_trivial_hir(expr);
        if !self.raw_u8(expr, Mutability::Mut) {
            return Ok(None);
        }
        if let E::Path(ref path) = expr.kind
            && let hir::def::Res::Local(local) = self.check.qpath_res(path, expr.hir_id)
            && let Some(cursor) = self.byte_cursors.get(&local)
        {
            return Ok(Some((cursor.buffer.clone(), cursor.cursor.clone())));
        }
        if let E::MethodCall(_, receiver, [amount], _) = expr.kind
            && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
        {
            let operation = if inherent_raw_pointer_method(self.tcx, method, "offset") {
                Some("offset")
            } else if inherent_raw_pointer_method(self.tcx, method, "add") {
                Some("add")
            } else if inherent_raw_pointer_method(self.tcx, method, "sub") {
                Some("sub")
            } else {
                None
            };
            if let Some(operation) = operation {
                let Some((buffer, cursor)) = self.byte_cursor_code(receiver)? else {
                    return Err("byte pointer receiver provenance".into());
                };
                let amount = self.expr(amount)?;
                let amount = if operation == "offset" {
                    amount
                } else {
                    format!("{{ let baCast: u64 = {amount}; baCast.to_i64() }}")
                };
                let sign = if operation == "sub" { "-" } else { "+" };
                return Ok(Some((buffer, format!("({cursor} {sign} {amount})"))));
            }
        }
        if matches!(expr.kind, E::Path(_)) {
            return Err("aliased byte cursor".into());
        }
        Ok(None)
    }

    // Immutable byte sources are statics or byte-string literals viewed through
    // the inherent shared slice/array as_ptr method. A local immutable pointer
    // is admitted only when its single initializer has the same form; this
    // keeps pointer storage explicit instead of inventing raw memory.
    pub(super) fn byte_constant_source(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let expr = strip_trivial_hir(expr);
        if !self.raw_u8(expr, Mutability::Not) {
            return Ok(None);
        }
        if let E::Path(ref path) = expr.kind
            && let hir::def::Res::Local(local) = self.check.qpath_res(path, expr.hir_id)
        {
            let Some(init) = self.byte_const_sources.get(&local).copied() else {
                return Err("unproven immutable byte pointer".into());
            };
            return self.byte_constant_source(init);
        }
        if let E::MethodCall(_, receiver, [amount], _) = expr.kind
            && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
            && inherent_raw_pointer_method(self.tcx, method, "offset")
        {
            let Some((source, cursor)) = self.byte_constant_source(receiver)? else {
                return Err("immutable byte pointer receiver".into());
            };
            if !matches!(self.check.expr_ty(amount).kind(), ty::Int(ty::IntTy::Isize)) {
                return Err("byte source offset type".into());
            }
            let amount = self.expr(amount)?;
            return Ok(Some((source, format!("({cursor} + {amount})"))));
        }
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(expr.hir_id) else {
            return Ok(None);
        };
        if !inherent_slice_ptr(self.tcx, method) {
            return Ok(None);
        }
        let element = match self.check.expr_ty(receiver).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            _ => return Ok(None),
        };
        if !matches!(element.kind(), ty::Uint(ty::UintTy::U8)) {
            return Ok(None);
        }
        let receiver = strip_trivial_hir(receiver);
        let immutable = match receiver.kind {
            E::Lit(lit) => matches!(lit.node, rustc_ast::LitKind::ByteStr(..)),
            E::Path(ref path) => matches!(
                self.check.qpath_res(path, receiver.hir_id),
                hir::def::Res::Def(hir::def::DefKind::Static { mutability: hir::Mutability::Not, .. }, _)
            ),
            _ => false,
        };
        if !immutable {
            return Err("mutable or unproven byte copy source".into());
        }
        let source = self.expr(receiver)?;
        Ok(Some((source, "0".into())))
    }

    fn byte_source(&mut self, expr: &'tcx Expr<'tcx>) -> Result<Option<ByteSource>, String> {
        if let Some((_, cursor)) = self.byte_cursor_code(expr)? {
            return Ok(Some(ByteSource::Destination { cursor }));
        }
        if let Some((source, cursor)) = self.byte_constant_source(expr)? {
            return Ok(Some(ByteSource::Constant { source, cursor }));
        }
        Ok(None)
    }

    fn cursor_lines(&self, prefix: &str, cursor: &str, len: &str) -> Vec<String> {
        let signed = format!("{prefix}Cursor");
        let at = format!("{prefix}At");
        vec![
            format!("let {signed}: i64 = {cursor}"),
            format!("assert 0 <= {signed}"),
            format!("let {at}: u64 = ({signed}).to_u64()"),
            format!("assert {at} <= {len}"),
        ]
    }

    fn cursor_count_check(&self, prefix: &str, len: &str, count: &str) -> String {
        format!("assert {count} <= ({len} - {prefix}At)")
    }

    pub(super) fn byte_memory_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if self.program.functions[&self.key].byte_cursor_input.is_none() {
            return Ok(None);
        }
        if let E::Call(fun, args) = e.kind
            && let E::Path(ref path) = fun.kind
            && let hir::def::Res::Def(_, id) = self.check.qpath_res(path, fun.hir_id)
            && let Some(operation) = ptr_read_write_name(self.tcx, id)
        {
            let (pointer, value) = match (operation, args.len()) {
                ("read", 1) => (&args[0], None),
                ("write", 2) => (&args[0], Some(&args[1])),
                _ => return Ok(None),
            };
            return self.byte_read_write(e, pointer, value, operation);
        }
        if let E::MethodCall(_, receiver, args, _) = e.kind
            && let Some(method) = self.check.type_dependent_def_id(e.hir_id)
        {
            let operation = if inherent_raw_pointer_method(self.tcx, method, "read") {
                Some("read")
            } else if inherent_raw_pointer_method(self.tcx, method, "write") {
                Some("write")
            } else {
                None
            };
            if let Some(operation) = operation {
                let value = match (operation, args.len()) {
                    ("read", 0) => None,
                    ("write", 1) => Some(&args[0]),
                    _ => return Ok(None),
                };
                return self.byte_read_write(e, receiver, value, operation);
            }
        }
        let E::Call(fun, [source_expr, dest_expr, count_expr]) = e.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = fun.kind else {
            return Ok(None);
        };
        let hir::def::Res::Def(_, id) = self.check.qpath_res(path, fun.hir_id) else {
            return Ok(None);
        };
        let Some(kind) = ptr_copy_name(self.tcx, id) else {
            return Ok(None);
        };
        let n = e.hir_id.local_id.as_u32();
        let count = self.unique_local(format!("baByteCount{n}"));
        let mut lines = Vec::new();
        let Some(source) = self.byte_source(source_expr)? else {
            return Err("unproven byte copy source".into());
        };
        let Some((buffer, dest_cursor)) = self.byte_cursor_code(dest_expr)? else {
            return Err("unproven byte copy destination".into());
        };
        let at = self.unique_local(format!("baByteAt{n}"));
        let mut constant_copy = None;
        let mut overlapping_copy = None;
        let mut nonoverlapping_destination_copy = false;
        match (kind, source) {
            ("copy_nonoverlapping", ByteSource::Constant { source, cursor })
            | ("copy", ByteSource::Constant { source, cursor }) => {
                let src = self.unique_local(format!("baByteSource{n}"));
                let prefix = self.unique_local(format!("baByteSrc{n}"));
                let dst = self.unique_local(format!("baByteDst{n}"));
                // Rust evaluates source, destination and count in argument order.
                lines.push(format!("let {src}: [u8] = {source}"));
                lines.extend(self.cursor_lines(&prefix, &cursor, &format!("{src}.len()")));
                lines.extend(self.cursor_lines(&dst, &dest_cursor, &format!("{buffer}.len()")));
                constant_copy = Some((src, prefix, dst));
            }
            ("copy", ByteSource::Destination { cursor: source_cursor }) => {
                let src = self.unique_local(format!("baByteSrc{n}"));
                let dst = self.unique_local(format!("baByteDst{n}"));
                lines.extend(self.cursor_lines(&src, &source_cursor, &format!("{buffer}.len()")));
                lines.extend(self.cursor_lines(&dst, &dest_cursor, &format!("{buffer}.len()")));
                overlapping_copy = Some((src, dst));
            }
            ("copy_nonoverlapping", ByteSource::Destination { cursor: source_cursor }) => {
                let src = self.unique_local(format!("baByteSrc{n}"));
                let dst = self.unique_local(format!("baByteDst{n}"));
                lines.extend(self.cursor_lines(&src, &source_cursor, &format!("{buffer}.len()")));
                lines.extend(self.cursor_lines(&dst, &dest_cursor, &format!("{buffer}.len()")));
                overlapping_copy = Some((src, dst));
                nonoverlapping_destination_copy = true;
            }
            _ => unreachable!(),
        }
        lines.push(format!("let {count}: u64 = {}", self.expr(count_expr)?));
        if let Some((src, prefix, dst)) = &constant_copy {
            lines.push(self.cursor_count_check(prefix, &format!("{src}.len()"), &count));
            lines.push(self.cursor_count_check(dst, &format!("{buffer}.len()"), &count));
        }
        if let Some((src, dst)) = &overlapping_copy {
            lines.push(self.cursor_count_check(src, &format!("{buffer}.len()"), &count));
            lines.push(self.cursor_count_check(dst, &format!("{buffer}.len()"), &count));
            if nonoverlapping_destination_copy {
                lines.push(format!(
                    "assert ({src}At + {count} <= {dst}At) || ({dst}At + {count} <= {src}At)"
                ));
            }
        }
        if let Some((src, prefix, dst)) = constant_copy {
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {count} {{ {buffer}[{dst}At + {at}] = Option<u8>.Some({src}[{prefix}At + {at}]); {at} += 1 }}"
            ));
        }
        if let Some((src, dst)) = overlapping_copy {
            let snapshot = self.unique_local(format!("baByteSnapshot{n}"));
            let byte = self.unique_local(format!("baByteValue{n}"));
            lines.push(format!("let {snapshot}: Vec<u8> = []"));
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {count} {{ let {byte} = (match {buffer}[{src}At + {at}] {{ .Some(baBytePayload) => baBytePayload, .None => {{ assert false }} }}); {snapshot}.push({byte}); {at} += 1 }}"
            ));
            lines.push(format!("{at} = 0"));
            lines.push(format!(
                "while {at} < {count} {{ {buffer}[{dst}At + {at}] = Option<u8>.Some({snapshot}[{at}]); {at} += 1 }}"
            ));
        }
        lines.push("()".into());
        Ok(Some(block(&lines)))
    }

    fn byte_read_write(
        &mut self,
        e: &'tcx Expr<'tcx>,
        pointer: &'tcx Expr<'tcx>,
        value: Option<&'tcx Expr<'tcx>>,
        operation: &str,
    ) -> Result<Option<String>, String> {
        if !matches!(self.check.expr_ty(pointer).kind(), ty::RawPtr(pointee, _) if matches!(pointee.kind(), ty::Uint(ty::UintTy::U8))) {
            return Ok(None);
        }
        let Some((buffer, cursor)) = self.byte_cursor_code(pointer)? else {
            return Err("unproven byte read/write pointer".into());
        };
        let n = e.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baByteIndex{n}"));
        let mut lines = vec![
            format!("let {at}: i64 = {cursor}"),
            format!("assert 0 <= {at}"),
            format!("assert ({at}).to_u64() < {buffer}.len()"),
        ];
        if operation == "write" {
            let Some(value) = value else {
                return Ok(None);
            };
            let first = self.unique_local(format!("baByteWrite{n}"));
            // In a call the destination operand is evaluated before the value.
            lines.push(format!("let {first}: u8 = {}", self.value(value)?));
            lines.push(format!("{buffer}[({at}).to_u64()] = Option<u8>.Some({first})"));
            lines.push("()".into());
        } else {
            lines.push(format!("(match {buffer}[({at}).to_u64()] {{ .Some(baBytePayload) => baBytePayload, .None => {{ assert false }} }})"));
        }
        Ok(Some(block(&lines)))
    }

    pub(super) fn byte_cursor_assignment(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let place = strip_trivial_hir(place);
        let E::Path(ref path) = place.kind else {
            return Ok(None);
        };
        let hir::def::Res::Local(local) = self.check.qpath_res(path, place.hir_id) else {
            return Ok(None);
        };
        let Some(cursor) = self.byte_cursors.get(&local).cloned() else {
            return Ok(None);
        };
        let Some((_, value)) = self.byte_cursor_code(value)? else {
            return Err("byte cursor assignment provenance".into());
        };
        Ok(Some(format!("{} = {value}", cursor.cursor)))
    }

    pub(super) fn byte_write_assignment(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let place = strip_trivial_hir(place);
        let E::Unary(UnOp::Deref, pointer) = place.kind else {
            return Ok(None);
        };
        if !matches!(self.check.expr_ty(place).kind(), ty::Uint(ty::UintTy::U8)) {
            return Ok(None);
        }
        let Some((buffer, cursor)) = self.byte_cursor_code(pointer)? else {
            return Ok(None);
        };
        let n = place.hir_id.local_id.as_u32();
        let first = self.unique_local(format!("baByteWrite{n}"));
        let at = self.unique_local(format!("baByteIndex{n}"));
        // Rust evaluates the right side before the operands of the place.
        Ok(Some(block(&[
            format!("let {first}: u8 = {}", self.value(value)?),
            format!("let {at}: i64 = {cursor}"),
            format!("assert 0 <= {at}"),
            format!("assert ({at}).to_u64() < {buffer}.len()"),
            format!("{buffer}[({at}).to_u64()] = Option<u8>.Some({first})"),
        ])))
    }

    pub(super) fn byte_read(
        &mut self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Unary(UnOp::Deref, pointer) = e.kind else {
            return Ok(None);
        };
        if !matches!(self.check.expr_ty(e).kind(), ty::Uint(ty::UintTy::U8)) {
            return Ok(None);
        }
        let Some((buffer, cursor)) = self.byte_cursor_code(pointer)? else {
            return Ok(None);
        };
        let n = e.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baByteReadIndex{n}"));
        Ok(Some(block(&[
            format!("let {at}: i64 = {cursor}"),
            format!("assert 0 <= {at}"),
            format!("assert ({at}).to_u64() < {buffer}.len()"),
            format!("(match {buffer}[({at}).to_u64()] {{ .Some(baBytePayload) => baBytePayload, .None => {{ assert false }} }})"),
        ])))
    }
}
