//! Byte-preserving operations on OS strings, including keys and tuple
//! fields in a static RwLock. The host retains the guards and the values
//! of the map. A query only needs the keys, never a clone of a map value.
use super::*;
use crate::program::builtin_reborrow;
use crate::types::{is_encoded_os_str, is_encoded_os_string};
use hir::Mutability::Not;

type Node<'tcx> = &'tcx Expr<'tcx>;

impl<'tcx> Lower<'_, 'tcx> {
    fn os_owned(&self, ty: Ty<'tcx>) -> bool {
        ty.ty_adt_def()
            .is_some_and(|d| is_encoded_os_string(self.tcx, d.did()))
    }

    fn os_lowercase(
        &mut self,
        call: Node<'tcx>,
        receiver: Node<'tcx>,
        method: DefId,
        mutate: bool,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some(imp) = tcx.inherent_impl_of_assoc(method) else {
            return Ok(None);
        };
        let Some(owner) = tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization()
            .ty_adt_def()
        else {
            return Ok(None);
        };
        if !is_encoded_os_str(tcx, owner.did()) {
            return Ok(None);
        }
        let input = self.check.expr_ty(receiver);
        // Only std's own OsString can dereference to the OsStr place.
        // Never elide a user's Deref or DerefMut impl.
        if !(self.os_owned(input)
            || (!mutate
                && matches!(input.kind(), ty::Ref(_, t, Not) if t.ty_adt_def() == Some(owner))))
            || !matches!(self.check.expr_ty_adjusted(receiver).kind(),
                ty::Ref(_, t, mode) if t.ty_adt_def() == Some(owner) && mode.is_mut() == mutate)
            || self.expr_local(receiver).is_none()
            || if mutate {
                !self.check.expr_ty(call).is_unit()
            } else {
                !self.os_owned(self.check.expr_ty(call))
            }
        {
            return Ok(None);
        }
        let src = self.expr(receiver)?;
        let mut lines = Vec::new();
        let data = if mutate {
            format!("{src}.encoded")
        } else {
            let bytes = self.unique_local("baOsBytes".into());
            lines.push(format!("let {bytes} = {src}.encoded.clone()"));
            bytes
        };
        let index = self.unique_local("baOsAt".into());
        let byte = self.unique_local("baOsByte".into());
        lines.push(format!(
            "for {index} in 0u64..{data}.len() {{
    let {byte} = {data}[{index}]
    if {byte} >= 65u8 && {byte} <= 90u8 {{ {data}[{index}] = {byte} + 32u8 }}
}}"
        ));
        if !mutate {
            lines.push(format!(
                "{} {{ encoded: move {data} }}",
                self.ty(self.check.expr_ty(call))?
            ));
        }
        Ok(Some(block(&lines)))
    }

    // Only an entire statement or the function's tail can end the temporary
    // guard's lifetime here. An enclosing call could still observe the lock.
    fn final_guard_use(&self, e: Node<'tcx>) -> bool {
        match self.tcx.parent_hir_node(e.hir_id) {
            hir::Node::Stmt(stmt) => matches!(stmt.kind, StmtKind::Semi(x) if x.hir_id == e.hir_id),
            hir::Node::Block(b) => {
                b.expr.is_some_and(|x| x.hir_id == e.hir_id)
                    && matches!(self.tcx.hir_body_owned_by(self.id.expect_local()).value.kind,
                    E::Block(root,None) if b.hir_id == root.hir_id)
            }
            _ => false,
        }
    }

    fn guard_projection(&self, guard: Node<'tcx>, access: &str) -> Option<(DefId, Ty<'tcx>)> {
        let (id, data) = self.static_lock_payload(guard, access)?;
        let ty::Ref(_, target, mode) = *self.check.expr_ty_adjusted(guard).kind() else {
            return None;
        };
        // A std guard implements only the standard projection to T.
        (mode.is_mut() == (access == "write")
            && self.tcx.erase_and_anonymize_regions(target)
                == self.tcx.erase_and_anonymize_regions(data))
        .then_some((id, data))
    }

    fn lock_service(&mut self, name: String, declaration: String) -> Result<(), String> {
        if self.unique_local(name.clone()) != name
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(name.clone())
                .or_insert_with(|| declaration.clone())
                != &declaration
        {
            return Err("conflicting static lock service".into());
        }
        self.effects.needs.insert(name);
        Ok(())
    }

    fn option_operation(&self, call: Node<'tcx>, name: &str) -> bool {
        self.check
            .type_dependent_def_id(call.hir_id)
            .is_some_and(|id| self.is_option_method(id) && self.tcx.item_name(id).as_str() == name)
    }

    // Check Option::as_ref().map(|map| map.contains_key(&local)).unwrap_or(bool).
    // Only the standard hasher and the standard OsString Borrow<OsString>
    // path make replacing the hash probe with byte equality effect-free.
    fn locked_membership(
        &self,
        mapped: Node<'tcx>,
        fallback: Node<'tcx>,
    ) -> Option<(DefId, Node<'tcx>)> {
        let E::MethodCall(_, view, [arg], _) = mapped.kind else {
            return None;
        };
        let E::MethodCall(_, guard, [], _) = view.kind else {
            return None;
        };
        let E::Closure(closure) = arg.kind else {
            return None;
        };
        let (id, data) = self.guard_projection(guard, "read")?;
        let map = self.program.types.option_payload(data)?;
        let ty::Adt(def, args) = *map.kind() else {
            return None;
        };
        if !self.program.types.hash_map(map) {
            return None;
        }
        let key = args.type_at(0);
        let tcx = self.tcx;
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
            return None;
        };
        let E::MethodCall(_, input, [query], _) = body.value.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, Not, local) = query.kind else {
            return None;
        };
        let contains = self.check.type_dependent_def_id(body.value.hir_id)?;
        if !matches!(fallback.kind, E::Lit(lit) if matches!(lit.node, LitKind::Bool(_)))
            || !self.option_operation(mapped, "map")
            || !self.option_operation(view, "as_ref")
            || !self.program.types.standard_random_state(args.type_at(2))
            || !self.os_owned(key)
            || !self.inherent_std_call(body.value, "contains_key")
            || tcx
                .type_of(tcx.impl_of_assoc(contains)?)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                != Some(def)
            || self.expr_local(input) != Some(binding)
            || !builtin_reborrow(self.check.expr_adjustments(input))
            || self.check.expr_ty(local) != key
            || self.expr_local(local).is_none()
            || !self.check.expr_adjustments(local).is_empty()
            || !self.check.expr_adjustments(arg).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(query))
            || !matches!(self.check.expr_ty_adjusted(query).kind(), ty::Ref(_, t, Not) if *t == key)
            || tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|capture| !capture.is_by_ref())
        {
            return None;
        }
        Some((id, local))
    }

    fn emit_membership(&mut self, id: DefId, local: Node<'tcx>, fallback: Node<'tcx>) -> Code {
        let service = format!("BaLockedKeys{}", id.index.as_u32());
        let key_ty = self.ty(self.check.expr_ty(local))?;
        let declaration = format!(
            "pub service {service} {{
    // Read {}. Keep the guard until release. None means poisoned.
    // Preserve the inner Option and every encoded key. Keep all values in place.
    // Release outstanding guards on host unwind.
    fn read() -> Option<(u64, Option<Vec<{key_ty}>>)>;
    fn release(ticket: u64);
}}",
            self.tcx.def_path_str(id)
        );
        self.lock_service(service.clone(), declaration)?;
        let [ticket, keys, list, key, found, i] =
            ["Ticket", "Keys", "List", "Key", "Found", "Index"]
                .map(|s| self.unique_local(format!("baLock{s}")));
        let probe = self.expr(local)?;
        let default = self.expr(fallback)?;
        Ok(format!("{{
    let ({ticket}, {keys}) = match move {service}.read() {{ .Some(pair) => move pair, .None => {{ assert false }} }}
    defer {{ {service}.release({ticket}) }}
    match move {keys} {{
        .None => {default},
        .Some({list}) => {{
            let {found} = false
            for {key} in {list} {{
                if {key}.encoded.len() != {probe}.encoded.len() {{ continue }}
                {found} = true
                for {i} in 0u64..{key}.encoded.len() {{
                    if {key}.encoded[{i}] != {probe}.encoded[{i}] {{ {found} = false; break }}
                }}
                if {found} {{ break }}
            }}
            {found}
        }}
    }}
}}"))
    }

    pub(super) fn locked_os_method(
        &mut self,
        e: Node<'tcx>,
        receiver: Node<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        if id.is_local() {
            return Ok(None);
        }
        match (self.tcx.item_name(id).as_str(), args) {
            (name @ ("to_ascii_lowercase" | "make_ascii_lowercase"), []) => {
                self.os_lowercase(e, receiver, id, name == "make_ascii_lowercase")
            }
            ("unwrap_or", [fallback])
                if self.is_option_method(id)
                    && self.final_guard_use(e)
                    && let Some((id, query)) = self.locked_membership(receiver, fallback) =>
            {
                self.emit_membership(id, query, fallback).map(Some)
            }
            ("push", [tuple]) if self.final_guard_use(e) => {
                self.append_locked_row(receiver, id, tuple)
            }
            _ => Ok(None),
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn append_bytes(&mut self, field: Node<'tcx>) -> Code {
        if self.expr_local(field).is_some() {
            return Ok(format!("({})[..].to_vec()", self.expr(field)?));
        }
        let E::MethodCall(_, option, [fallback], _) = field.kind else {
            return Err("unproved locked byte slice".into());
        };
        if !self.option_operation(field, "unwrap_or")
            || self.expr_local(option).is_none()
            || !self.check.expr_adjustments(option).is_empty()
            || self
                .program
                .types
                .option_payload(self.check.expr_ty(option))
                != Some(self.check.expr_ty(field))
            || !matches!(fallback.kind, E::AddrOf(hir::BorrowKind::Ref, Not, array)
                if matches!(array.kind, E::Array([])))
        {
            return Err("unproved optional locked byte slice".into());
        }
        let found = self.unique_local("baColumn".into());
        Ok(format!(
            "match {} {{ .Some({found}) => {found}[..].to_vec(), .None => Vec<u8>.new() }}",
            self.expr(option)?
        ))
    }

    fn append_locked_row(
        &mut self,
        guard: Node<'tcx>,
        push: DefId,
        tuple: Node<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Tup(fields) = tuple.kind else {
            return Ok(None);
        };
        let Some((id, vec)) = self.guard_projection(guard, "write") else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let ty::Adt(def, params) = *vec.kind() else {
            return Ok(None);
        };
        let Some(row) = self.program.types.vec_element(vec) else {
            return Ok(None);
        };
        let ty::Tuple(parts) = *row.kind() else {
            return Ok(None);
        };
        if !self.program.types.global_allocator(params)
            || tcx.crate_name(push.krate).as_str() != "alloc"
            || tcx.inherent_impl_of_assoc(push).is_none_or(|imp| {
                tcx.type_of(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()
                    != Some(def)
            })
            || parts.len() != fields.len()
            || parts.len() < 2
            || !self.check.expr_adjustments(tuple).is_empty()
            || tcx.erase_and_anonymize_regions(self.check.expr_ty(tuple))
                != tcx.erase_and_anonymize_regions(row)
        {
            return Ok(None);
        }
        let mut columns = Vec::new();
        let mut values = Vec::new();
        for (field, ty) in fields.iter().zip(parts.iter()) {
            // The tuple can reborrow its byte slices at the declared static
            // lifetime. Reject user dereferences and actual changes of type.
            if !builtin_reborrow(self.check.expr_adjustments(field))
                || tcx.erase_and_anonymize_regions(self.check.expr_ty(field))
                    != tcx.erase_and_anonymize_regions(ty)
            {
                return Err("coerced locked row field".into());
            }
            if matches!(ty.kind(), ty::Ref(region, s, Not) if region.is_static()
                    && matches!(s.kind(), ty::Slice(u) if *u == tcx.types.u8))
            {
                columns.push("Vec<u8>".into());
                values.push(self.append_bytes(field)?);
            } else if self.os_owned(ty) && self.expr_local(field).is_some() {
                columns.push(self.ty(ty)?);
                values.push(format!("move {}", self.expr(field)?));
            } else {
                return Err("unsupported locked row field".into());
            }
        }
        let service = format!("BaAppendRows{}", id.index.as_u32());
        let ticket = self.unique_local("baWriteGuard".into());
        let declaration = format!(
            "pub service {service} {{
    // Acquire the same static {} as BaLockedRows{}. None means poisoned.
    // Append one row verbatim, retaining the byte buffers for the static lifetime.
    // On host unwind, poison and release outstanding write guards.
    fn write() -> Option<u64>;
    fn push(ticket: u64, move row: ({}));
    fn release(ticket: u64);
}}",
            tcx.def_path_str(id),
            id.index.as_u32(),
            columns.join(", ")
        );
        self.lock_service(service.clone(), declaration)?;
        Ok(Some(block(&[
            format!(
                "let {ticket} = match {service}.write() {{ .Some(key) => key, .None => {{ assert false }} }}"
            ),
            format!("defer {{ {service}.release({ticket}) }}"),
            format!("{service}.push({ticket}, move ({}))", values.join(", ")),
        ])))
    }
}
