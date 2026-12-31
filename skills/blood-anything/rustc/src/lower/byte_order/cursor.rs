//! std::io::Cursor over byte slices. A shared source is snapshotted
//! once. Reads use the cursor's actual position, even after a short read.
use super::super::*;
use super::Action;
use rustc_span::Symbol;

impl<'tcx> Lower<'_, 'tcx> {
    fn byte_slice_cursor(&self, ty: Ty<'tcx>, write: bool) -> bool {
        let ty::Adt(def, args) = *ty.kind() else {
            return false;
        };
        let tcx = self.tcx;
        !def.did().is_local()
            && tcx.item_name(def.did()).as_str() == "Cursor"
            && matches!(tcx.crate_name(def.did().krate).as_str(), "core" | "std")
            && matches!(
                tcx.def_path_str(def.did()).as_str(),
                "std::io::Cursor" | "core::io::Cursor"
            )
            && matches!(args.type_at(0).kind(), ty::Ref(_,inner,mode)
                if mode.is_mut()==write && matches!(inner.kind(),ty::Slice(elem) if *elem==tcx.types.u8))
    }

    fn cursor_constructor(&self, e: &Expr<'tcx>, fun: &Expr<'tcx>, write: bool) -> bool {
        let output = self.check.expr_ty(e);
        if !self.byte_slice_cursor(output, write) || !matches!(fun.kind, E::Path(_)) {
            return false;
        }
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        let tcx = self.tcx;
        tcx.item_name(id).as_str() == "new"
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                tcx.type_of(imp).skip_binder().ty_adt_def() == output.ty_adt_def()
            })
    }

    // A mutable cursor owns the reborrow, so keep writes on the original
    // slice. Only an unmodified parameter can serve as its stable place.
    pub(super) fn mutable_cursor_source(
        &self,
        init: &Expr<'tcx>,
        fun: &Expr<'tcx>,
        bytes: &Expr<'tcx>,
    ) -> bool {
        self.cursor_constructor(init, fun, true)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(bytes))
            && self.expr_local(bytes).is_some_and(|key| {
                self.tcx.hir_body_owned_by(self.id.expect_local()).params.iter().any(|p|
                    matches!(p.pat.kind, PatKind::Binding(hir::BindingMode::NONE, k, _, None) if k == key)
                )
            })
    }

    pub(super) fn cursor_write_action(&self, call: &Expr<'tcx>, method: DefId) -> Option<Action> {
        let tcx = self.tcx;
        if tcx.trait_of_assoc(method).is_none() {
            let imp = tcx.impl_of_assoc(method)?;
            let target = tcx.type_of(imp).skip_binder().ty_adt_def()?;
            if !matches!(
                tcx.def_path_str(target.did()).as_str(),
                "std::io::Cursor" | "core::io::Cursor"
            ) {
                return None;
            }
            return match tcx.item_name(method).as_str() {
                "position" => Some(Action::Position),
                "set_position" => Some(Action::SetPosition),
                _ => None,
            };
        }
        self.byteorder_write_width(call).map(Action::Bytes)
    }

    pub(in crate::lower) fn shared_cursor_new(
        &mut self,
        e: &Expr<'tcx>,
        fun: &Expr<'tcx>,
        bytes: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self.cursor_constructor(e, fun, false)
            || self.expr_local(bytes).is_none()
            || !self.check.expr_adjustments(bytes).is_empty()
        {
            return Ok(None);
        }
        let ty = self.ty(self.check.expr_ty(e))?;
        let source = self.expr(bytes)?;
        Ok(Some(format!(
            "{ty} {{ inner: ({source})[..].to_vec(), pos: 0u64 }}"
        )))
    }

    fn read_endian(&mut self, call: &Expr<'tcx>, method: DefId) -> Option<String> {
        let tcx = self.tcx;
        if !self.byteorder_method(method, "ReadBytesExt") {
            return None;
        }
        let args = self.check.node_args(call.hir_id);
        if !self.byte_slice_cursor(args.type_at(0), false) {
            return None;
        }
        let order = args.type_at(1);
        match order.kind() {
            ty::Adt(def, _) if def.did().krate == method.krate => {
                Some(self.byteorder_marker(order)?.to_string())
            }
            ty::Param(_) if self.key.is_original() => {
                let name = "BaByteOrder";
                self.method_witnesses
                    .push((Symbol::intern(name), tcx.mk_args(&[order.into()])));
                self.program.types.witness_declarations.borrow_mut().insert(
                    name.into(),
                    "pub trait BaByteOrder {\n    fn little() -> bool\n}".into(),
                );
                Some(format!("{name}.little<{}>()", self.ty(order).ok()?))
            }
            _ => None,
        }
    }

    pub(in crate::lower) fn shared_cursor_read(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        if !matches!(name, "read_exact" | "read_u16" | "read_u32")
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !self.byte_slice_cursor(self.check.expr_ty(receiver).peel_refs(), false)
            || self.expr_local(receiver).is_none()
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let Some(cursor) = self.exclusive_place(receiver, &mut lines)? else {
            return Ok(None);
        };
        let at = self.unique_local("baReadAt".into());
        let end = self.unique_local("baReadEnd".into());
        let result = self.unique_local("baReadResult".into());
        let (size, value) = match args {
            [arg]
                if name == "read_exact"
                    && self
                        .tcx
                        .trait_of_assoc(id)
                        .is_some_and(|owner| crate::program::is_io_read(self.tcx, owner)) =>
            {
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, array) = arg.kind else {
                    return Ok(None);
                };
                if !matches!(self.check.expr_ty(array).kind(),ty::Array(elem,_) if *elem==self.tcx.types.u8)
                    || self.expr_local(array).is_none()
                {
                    return Ok(None);
                }
                let data = self.expr(array)?;
                let i = self.unique_local("baReadIndex".into());
                (
                    format!("{data}.len()"),
                    format!(
                        "{{ let {i} = 0u64\nwhile {i} < {data}.len() {{ {data}[{i}] = {cursor}.inner[{at} + {i}]\n{i} += 1 }}\n() }}"
                    ),
                )
            }
            [] if matches!(name, "read_u16" | "read_u32") => {
                let Some(little) = self.read_endian(e, id) else {
                    return Ok(None);
                };
                let width = if name == "read_u16" { 2 } else { 4 };
                let ty = if width == 2 { "u16" } else { "u32" };
                let assemble = |le: bool| {
                    (0..width)
                        .map(|i| {
                            let shift = 8 * if le { i } else { width - 1 - i };
                            format!("({cursor}.inner[{at} + {i}u64].to_{ty}() << {shift}{ty})")
                        })
                        .collect::<Vec<_>>()
                        .join(" | ")
                };
                let value = match little.as_str() {
                    "true" => assemble(true),
                    "false" => assemble(false),
                    _ => format!(
                        "if {little} {{ {} }} else {{ {} }}",
                        assemble(true),
                        assemble(false)
                    ),
                };
                (format!("{width}u64"), value)
            }
            _ => return Ok(None),
        };
        let result_ty = self.ty(self.check.expr_ty(e))?;
        lines.push(format!("let {at} = {cursor}.pos"));
        lines.push(format!("let {end} = {cursor}.inner.len()"));
        // An empty read succeeds without moving the cursor, even when it
        // has been positioned past the end. Otherwise a short read leaves
        // the destination untouched and seeks to the end of the slice.
        lines.push(format!(
            "let {result}: {result_ty} = if {size} != 0u64 && ({at} > {end} || {size} > {end} - {at}) {{
    {cursor}.pos = {end}
    .Err(BaIoError {{ kind: .UnexpectedEof, message: \"failed to fill whole buffer\" }})
}} else {{
    {cursor}.pos = {at} + {size}
    .Ok({value})
}}"
        ));
        lines.push(result);
        self.std_results.insert(e.hir_id);
        Ok(Some(block(&lines)))
    }
}
