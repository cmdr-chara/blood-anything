mod access;
mod deferred;
mod notify;
mod owner;
mod record;
pub(crate) use access::ThreadOnce;
pub(crate) use notify::ThreadNotify;
pub(crate) use owner::{ThreadLoad, ThreadOwner};

use super::*;
use hir::def::DefKind;
use rustc_middle::hir::nested_filter;

// A private key can still be written by an untranslated function or
// escape via an alias. Inspect the expanded crate, including nested items,
// constants and closures, and require every use to be a direct get.
struct ReadOnly<'tcx> {
    tcx: TyCtxt<'tcx>,
    key: DefId,
    get: DefId,
    reads: usize,
    rejected: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for ReadOnly<'tcx> {
    type NestedFilter = nested_filter::All;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.tcx
    }

    fn visit_path(&mut self, path: &hir::Path<'tcx>, id: hir::HirId) {
        if self.rejected {
            return;
        }
        if path.res == Res::Def(DefKind::Const, self.key) {
            if let hir::Node::Expr(parent) = self.tcx.parent_hir_node(id)
                && let E::MethodCall(_, receiver, [], _) = parent.kind
                && receiver.hir_id == id
                && self
                    .tcx
                    .typeck(id.owner.def_id)
                    .type_dependent_def_id(parent.hir_id)
                    == Some(self.get)
            {
                self.reads += 1;
            } else {
                self.rejected = true;
            }
        }
        intravisit::walk_path(self, path);
    }
}

fn scalar(ty: Ty<'_>) -> bool {
    ty.is_bool() || ty.is_char() || (ty.is_integral() && !wide_int(ty))
}

enum CellAccess<'tcx> {
    Read,
    Index(&'tcx Expr<'tcx>),
    UpdateArray(Vec<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>),
    Write(&'tcx Expr<'tcx>),
    // Cell::take on Option replaces the value with None.
    Replace(Option<&'tcx Expr<'tcx>>),
    Present(bool),
}

enum GuardOp<'tcx> {
    Clear,
    Len,
    Empty,
    Reset,
    Some,
    None,
    Push(Ty<'tcx>, &'tcx Expr<'tcx>),
    Take(Ty<'tcx>),
    ContainsText(&'tcx Expr<'tcx>),
    InsertText(&'tcx Expr<'tcx>),
}

fn thread_key<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    method: DefId,
    receiver: &Expr<'tcx>,
    receiver_ty: Ty<'tcx>,
) -> Result<Option<(DefId, ty::GenericArgsRef<'tcx>, &'tcx Expr<'tcx>)>, String> {
    let ty::Adt(def, args) = *receiver_ty.kind() else {
        return Ok(None);
    };
    if method.is_local()
        || method.krate != def.did().krate
        || tcx.crate_name(method.krate).as_str() != "std"
        || tcx.trait_of_assoc(method).is_some()
        || tcx.def_path_str(def.did()) != "std::thread::LocalKey"
    {
        return Ok(None);
    }
    let E::Path(ref path) = receiver.kind else {
        return Err("indirect thread-local key".into());
    };
    let Res::Def(DefKind::Const, key) = check.qpath_res(path, receiver.hir_id) else {
        return Err("indirect thread-local key".into());
    };
    let local = key.as_local().ok_or("external thread-local key")?;
    let body = tcx.hir_body_owned_by(local).value;
    let expansion = body.span.ctxt().outer_expn_data();
    let Some(mac) = expansion.macro_def_id else {
        return Err("unknown thread-local key".into());
    };
    if mac.is_local() || tcx.def_path_str(mac) != "std::thread::local_impl::thread_local_inner" {
        return Err("unproven thread-local initializer".into());
    }
    Ok(Some((key, args, body)))
}

impl<'tcx> Lower<'_, 'tcx> {
    // Constant folding requires the eager expansion. For service calls the
    // provider accesses the real key, including any lazy initialization.
    pub(super) fn thread_local_call(
        &mut self,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        operands: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some((key, args, body)) =
            thread_key(tcx, &self.check, method, receiver, self.check.expr_ty(receiver))?
        else {
            return Ok(None);
        };
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some(code) = self.load_owner(key, callback)?
        {
            return Ok(Some(code));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some(code) = self.transfer_owner(key, callback)?
        {
            return Ok(Some(code));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some((operation, field)) = self.guard_operation(args.type_at(0), callback)
        {
            // Providers for sibling fields share their original key's
            // borrow state. Keep the guard alive across reentrant drops.
            let collection = "fn len() -> u64;\n    fn clear();";
            let (kind, methods) = match operation {
                GuardOp::Clear | GuardOp::Len | GuardOp::Empty =>
                    ("Collection", collection.to_owned()),
                GuardOp::Reset | GuardOp::Some | GuardOp::None =>
                    ("Option", "fn present() -> bool;\n    fn reset();".to_owned()),
                GuardOp::ContainsText(_) | GuardOp::InsertText(_) => ("Collection", format!(
                    "{collection}\n    fn contains(value: str) -> bool;\n    fn insert(value: str) -> bool;"
                )),
                GuardOp::Push(element, _) | GuardOp::Take(element) => {
                    let item = self.ty(element)?;
                    ("Collection", format!(
                        "{collection}\n    fn push(value: {item});\n    fn take() -> Vec<{item}>;"
                    ))
                }
            };
            let mut service = format!("BaThread{kind}{}", key.index.as_u32());
            if let Some(index) = field {
                service.push_str(&format!("At{index}"));
            }
            if self.unique_local(service.clone()) != service {
                return Err("thread-local service name collision".into());
            }
            // The same key can be cleared by one function and drained by
            // another. Keep the richer interface regardless of visit order.
            let declaration = format!("pub service {service} {{\n    {methods}\n}}");
            let entry = &self.program.types.witness_declarations;
            if matches!(operation, GuardOp::Push(..) | GuardOp::Take(_)
                | GuardOp::ContainsText(_) | GuardOp::InsertText(_)) {
                entry.borrow_mut().insert(service.clone(), declaration);
            } else {
                entry.borrow_mut().entry(service.clone()).or_insert(declaration);
            }
            self.effects.needs.insert(service.clone());
            return Ok(Some(match operation {
                GuardOp::Clear => format!("{service}.clear()"),
                GuardOp::Len => format!("{service}.len()"),
                GuardOp::Empty => format!("({service}.len() == 0u64)"),
                GuardOp::Reset => format!("{service}.reset()"),
                GuardOp::Some => format!("{service}.present()"),
                GuardOp::None => format!("(!{service}.present())"),
                GuardOp::Push(_, value) => format!("{service}.push({})", self.expr(value)?),
                GuardOp::Take(_) => format!("{service}.take()"),
                GuardOp::ContainsText(value) => format!("{service}.contains({})", self.expr(value)?),
                GuardOp::InsertText(value) => format!("{service}.insert({})", self.expr(value)?),
            }));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some((service, ty, input)) = self.cell_access(args.type_at(0), callback)
                .map(|(ty, input)| (format!("BaThreadCell{}", key.index.as_u32()), ty, input))
                .or_else(|| {
                    let (service, ty, value) = self.borrowed_field(key, args.type_at(0), callback)?;
                    Some((service, ty, value.map_or(CellAccess::Read, CellAccess::Write)))
                })
        {
            if self.unique_local(service.clone()) != service {
                return Err("thread-local service name collision".into());
            }
            let ty = self.ty(ty)?;
            let call = match input {
                CellAccess::Read => format!("{service}.get()"),
                CellAccess::Index(index) => format!("{service}.get()[{}]", self.expr(index)?),
                CellAccess::UpdateArray(writes) => {
                    // Bounds failures must leave the original Cell untouched.
                    let array = self.unique_local("baCellArray".into());
                    let mut lines = vec![format!("let {array}: {ty} = {service}.get()")];
                    for (index, value) in writes {
                        lines.push(format!("{array}[{}] = {}", self.expr(index)?, self.expr(value)?));
                    }
                    lines.push(format!("{service}.set({array})"));
                    block(&lines)
                }
                CellAccess::Write(value) => format!("{service}.set({})", self.expr(value)?),
                CellAccess::Replace(value) => {
                    // The key is thread-local and Copy payloads cannot run
                    // drop glue. No user code may run between get and set.
                    let next = match value {
                        Some(value) => self.expr(value)?,
                        None => ".None".to_owned(),
                    };
                    let old = self.unique_local("baPreviousCell".into());
                    block(&[
                        format!("let {old}: {ty} = {service}.get()"),
                        format!("{service}.set({next})"),
                        old,
                    ])
                }
                CellAccess::Present(some) => format!(
                    "match {service}.get() {{ .Some(_) => {some}, .None => {} }}", !some
                ),
            };
            self.program.types.witness_declarations.borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| format!(
                    "pub service {service} {{\n    fn get() -> {ty};\n    fn set(value: {ty});\n}}"
                ));
            self.effects.needs.insert(service);
            return Ok(Some(call));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some(message) = self.optional_callback(args.type_at(0), callback)
        {
            // The provider owns the real LocalKey, including lazy initialization
            // and the current thread's borrow count. Hold the read guard across
            // the invocation, including any reentrant calls.
            let service = format!("BaThreadCallback{}", key.index.as_u32());
            let value = self.expr(message)?;
            let installed = self.unique_local("baInstalled".into());
            if self.unique_local(service.clone()) != service {
                return Err("thread-local service name collision".into());
            }
            self.program.types.witness_declarations.borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| format!(
                    "pub service {service} {{\n    fn borrow() -> bool;\n    fn invoke(message: str);\n    fn release();\n}}"
                ));
            self.effects.needs.insert(service.clone());
            return Ok(Some(block(&[
                format!("let {installed} = {service}.borrow()"),
                format!("defer {service}.release()"),
                format!("if {installed} {{ {service}.invoke({value}) }}"),
            ])));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some(code) = self.local_record_call(key, args.type_at(0), callback)?
        {
            return Ok(Some(code));
        }
        if tcx.item_name(method).as_str() == "with"
            && let [callback] = operands
            && let Some(code) = self.guarded_call(key, args.type_at(0), callback)?
        {
            return Ok(Some(code));
        }
        if let E::Block(block, _) = body.kind
            && let [stmt] = block.stmts
            && let StmtKind::Item(item) = stmt.kind
            && let init = item.owner_id.to_def_id()
            && tcx.def_kind(init) == DefKind::Const
            && tcx.item_name(init).as_str() == "__RUST_STD_INTERNAL_INIT"
            && tcx.type_of(init).skip_binder() == args.type_at(0)
        {
            return match operands {
                [callback] => self.thread_local_with(init, callback),
                [] => self.thread_local_get(key, init, method, args.type_at(0)),
                _ => Err("unsupported thread-local access".into()),
            }
            .map(Some);
        }
        Err("unproven thread-local initializer".into())
    }

    // A service may pass complete owned copies, never a pointer or a view
    // into the current thread. Keep the aggregate fields scalar as well.
    // A Copy bound alone admits references. Only descend through value
    // containers, leaving pointer-backed payloads with the host.
    fn cell_value(&self, ty: Ty<'tcx>) -> bool {
        match *ty.kind() {
            ty::Tuple(fields) => !fields.is_empty() && fields.iter().all(|t| self.cell_value(t)),
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.cell_value(args.type_at(0))
            }
            ty::Adt(def, args) if def.is_enum() && args.is_empty() => {
                def.variants().iter().all(|v| v.fields.is_empty()) && self.program.types.is_copy(ty)
            }
            _ => scalar(ty) || ty.is_floating_point(),
        }
    }

    fn cell_payload(&self, ty: Ty<'tcx>) -> bool {
        match *ty.kind() {
            ty::Array(element, _) => scalar(element) || element.is_floating_point(),
            ty::Adt(def, args) if def.is_struct() && args.is_empty() => {
                let fields = &def.non_enum_variant().fields;
                !fields.is_empty()
                    && self.program.types.is_copy(ty)
                    && fields.iter().all(|field| self.cell_value(field.ty(self.tcx, args).skip_normalization()))
            }
            _ => self.cell_value(ty),
        }
    }

    // LocalKey::with enters the key before evaluating its callback. Only
    // permit infallible, effect-free arguments outside that boundary.
    fn cell_input(&self, value: &Expr<'tcx>) -> bool {
        match value.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, value.hir_id), Res::Local(_)),
            E::Lit(lit) => crate::types::views::snapshot_literal(
                self.tcx, self.check.expr_ty(value), lit.node,
            ),
            E::Tup(items) => items.iter().all(|item| self.cell_input(item)),
            _ => false,
        }
    }

    // A get copies the entire array. Only accept built-in indexing on
    // that copy and a final set of the same binding on the original key.
    fn cell_array_access(
        &self,
        body: &'tcx Expr<'tcx>,
        handle: hir::HirId,
        array: Ty<'tcx>,
    ) -> Option<CellAccess<'tcx>> {
        let tcx = self.tcx;
        let local = |expr: &Expr<'tcx>, id| {
            matches!(expr.kind, E::Path(ref p) if self.check.qpath_res(p, expr.hir_id) == Res::Local(id))
        };
        let method = |expr: &Expr<'tcx>, name: &str| {
            let E::MethodCall(_, receiver, args, _) = expr.kind else { return None };
            let id = self.check.type_dependent_def_id(expr.hir_id)?;
            let owner = tcx.type_of(tcx.impl_of_assoc(id)?).skip_binder().ty_adt_def()?;
            (local(receiver, handle)
                && tcx.is_diagnostic_item(sym::Cell, owner.did())
                && tcx.trait_of_assoc(id).is_none()
                && tcx.item_name(id).as_str() == name).then_some(args)
        };
        let index_of = |expr: &'tcx Expr<'tcx>| {
            let E::Index(base, index, _) = expr.kind else { return None };
            (self.check.expr_ty(base) == array && self.check.expr_ty(index) == tcx.types.usize
                && self.cell_input(index)).then_some((base, index))
        };
        if let Some((base, index)) = index_of(body)
            && method(base, "get")?.is_empty()
        {
            return Some(CellAccess::Index(index));
        }
        let E::Block(block, _) = body.kind else { return None };
        let (first, rest) = block.stmts.split_first()?;
        let StmtKind::Let(binding) = first.kind else { return None };
        let PatKind::Binding(hir::BindingMode::MUT, copy, _, None) = binding.pat.kind else {
            return None;
        };
        if !method(binding.init?, "get")?.is_empty() {
            return None;
        }
        let (set, updates) = match block.expr {
            Some(tail) => (tail, rest),
            None => {
                let (last, updates) = rest.split_last()?;
                let StmtKind::Semi(set) = last.kind else { return None };
                (set, updates)
            }
        };
        let [value] = method(set, "set")? else { return None };
        if !local(value, copy) {
            return None;
        }
        let mut writes = Vec::new();
        for stmt in updates {
            let StmtKind::Semi(expr) = stmt.kind else { return None };
            let E::Assign(place, rhs, _) = expr.kind else { return None };
            let (base, index) = index_of(place)?;
            if !local(base, copy) || !self.cell_input(rhs) {
                return None;
            }
            writes.push((index, rhs));
        }
        Some(CellAccess::UpdateArray(writes))
    }

    fn cell_access(
        &self,
        cell: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<(Ty<'tcx>, CellAccess<'tcx>)> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *cell.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Cell, def.did()) {
            return None;
        }
        let inner = args.type_at(0);
        if !self.cell_payload(inner) {
            return None;
        }
        let mut read = CellAccess::Read;
        let (method, operands) = match callback.kind {
            E::Closure(closure) => {
                let body = tcx.hir_body(closure.body);
                let [param] = body.params else { return None };
                let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = param.pat.kind
                else {
                    return None;
                };
                let mut operation = body.value;
                if inner.is_array()
                    && let Some(access) = self.cell_array_access(operation, handle, inner)
                {
                    return Some((inner, access));
                }
                if let E::MethodCall(_, get, [], _) = operation.kind
                    && let Some(id) = self.check.type_dependent_def_id(operation.hir_id)
                    && self.program.types.is_option_method(id)
                    && self.check.expr_ty(get) == inner
                {
                    read = match tcx.item_name(id).as_str() {
                        "is_some" => CellAccess::Present(true),
                        "is_none" => CellAccess::Present(false),
                        _ => return None,
                    };
                    operation = get;
                }
                let E::MethodCall(_, receiver, operands, _) = operation.kind else {
                    return None;
                };
                let E::Path(ref path) = receiver.kind else {
                    return None;
                };
                if self.check.qpath_res(path, receiver.hir_id) != Res::Local(handle) {
                    return None;
                }
                (
                    self.check.type_dependent_def_id(operation.hir_id)?,
                    operands,
                )
            }
            E::Path(_) => {
                let ty::FnDef(id, _) = *self.check.expr_ty(callback).kind() else {
                    return None;
                };
                (id, &[][..])
            }
            _ => return None,
        };
        let owner = tcx.impl_of_assoc(method)?;
        if tcx.trait_of_assoc(method).is_some()
            || tcx.type_of(owner).skip_binder().ty_adt_def()? != def
        {
            return None;
        }
        match (tcx.item_name(method).as_str(), operands) {
            ("get", []) => Some((inner, read)),
            ("take", []) if matches!(read, CellAccess::Read)
                && inner.ty_adt_def().is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::Option)) =>
            {
                Some((inner, CellAccess::Replace(None)))
            }
            (name @ ("set" | "replace"), [value])
                if matches!(read, CellAccess::Read)
                    && self.check.expr_ty(value) == inner && self.cell_input(value) =>
            {
                let access = if name == "replace" {
                    CellAccess::Replace(Some(value))
                } else {
                    CellAccess::Write(value)
                };
                Some((inner, access))
            }
            _ => None,
        }
    }

    // Only accept the inherent standard operations on the exact RefCell
    // payload. A wrapper's Deref or a trait of the same name can run code.
    fn guard_operation(
        &self,
        key_ty: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<(GuardOp<'tcx>, Option<usize>)> {
        let tcx = self.tcx;
        let E::Closure(closure) = callback.kind else { return None };
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = param.pat.kind else {
            return None;
        };
        // Either borrow a field of the key (possibly behind Rc), or access
        // a field under the guard. The provider holds the original guard
        // through the operation, including any reentrant element drops.
        let mut cell = key_ty;
        let mut cell_field = None;
        let mut payload_field = None;
        if let E::MethodCall(_, target, [], _) = body.value.kind {
            match target.kind {
                E::MethodCall(_, receiver, [], _) if let E::Field(base, _) = receiver.kind => {
                    let owner = self.program.types.rc_target(key_ty).unwrap_or(key_ty);
                    if self.check.expr_ty_adjusted(base) != owner {
                        return None;
                    }
                    cell = self.check.expr_ty(receiver);
                    cell_field = Some((base, receiver));
                }
                E::Field(base, _) => {
                    payload_field = Some((base, target));
                }
                _ => {}
            }
        }
        let ty::Adt(def, params) = *cell.kind() else { return None };
        if !tcx.is_diagnostic_item(sym::RefCell, def.did()) {
            return None;
        }
        let inner = params.type_at(0);
        let collection = match payload_field {
            Some((guard, target)) if self.check.expr_ty_adjusted(guard) == inner => self.check.expr_ty(target),
            Some(_) => return None,
            None => inner,
        };
        let ty::Adt(payload, args) = *collection.kind() else { return None };
        let vector = tcx.is_diagnostic_item(sym::Vec, payload.did())
            && self.program.types.global_allocator(args)
            && (self.cell_payload(args.type_at(0))
                || args.type_at(0).ty_adt_def().is_some_and(|d|
                    tcx.is_lang_item(d.did(), crate::LangItem::String)));
        let optional = tcx.is_lang_item(payload.did(), crate::LangItem::Option);
        let text_set = tcx.is_diagnostic_item(sym::HashSet, payload.did())
            && args.type_at(0).ty_adt_def().is_some_and(|d|
                tcx.is_lang_item(d.did(), crate::LangItem::String));
        if !optional && ![sym::Vec, sym::HashMap, sym::HashSet, sym::BTreeMap]
            .iter().any(|&item| tcx.is_diagnostic_item(item, payload.did()))
        {
            return None;
        }
        let guard = match body.value.kind {
            E::MethodCall(_, guard, [], _) => payload_field.map_or(guard, |(base, _)| base),
            E::MethodCall(_, guard, [_], _) if text_set => guard,
            E::MethodCall(_, guard, [value], _) if vector
                && self.check.expr_ty(value) == args.type_at(0)
                && self.cell_payload(args.type_at(0))
                && self.cell_input(value) => guard,
            // Erase only a direct function path. Evaluating a block that
            // returns the same function item could have side effects.
            E::Call(function, [place]) if vector
                && let E::Path(ref path) = function.kind
                && let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, function.hir_id)
                && id.krate == def.did().krate
                && matches!(tcx.def_path_str(id).as_str(), "core::mem::take" | "std::mem::take")
                && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, target) = place.kind
                && let E::Unary(UnOp::Deref, guard) = target.kind
                && self.check.expr_ty(target) == params.type_at(0) => guard,
            E::Assign(place, value, _) if optional
                && let E::Unary(UnOp::Deref, guard) = place.kind
                && let E::Path(ref path) = value.kind
                && let Res::Def(DefKind::Ctor(..), id) = self.check.qpath_res(path, value.hir_id)
                && tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionNone) => guard,
            _ => return None,
        };
        let E::MethodCall(_, receiver, [], _) = guard.kind else { return None };
        let receiver = cell_field.map_or(receiver, |(base, _)| base);
        let E::Path(ref path) = receiver.kind else { return None };
        if self.check.qpath_res(path, receiver.hir_id) != Res::Local(handle) {
            return None;
        }
        let inherent = |expr: &Expr<'tcx>, expected| {
            let method = self.check.type_dependent_def_id(expr.hir_id)?;
            let owner = tcx.impl_of_assoc(method)?;
            (tcx.trait_of_assoc(method).is_none()
                && tcx.type_of(owner).skip_binder().ty_adt_def()? == expected)
                .then(|| tcx.item_name(method))
        };
        let access = inherent(guard, def)?;
        if matches!(body.value.kind, E::Call(..)) {
            return (access.as_str() == "borrow_mut").then_some((GuardOp::Take(args.type_at(0)), None));
        }
        if matches!(body.value.kind, E::Assign(..)) {
            return (access.as_str() == "borrow_mut").then_some((GuardOp::Reset, None));
        }
        let method = inherent(body.value, payload)?;
        if let E::MethodCall(_, _, [value], _) = body.value.kind {
            if text_set {
                // The provider borrows the real set before allocating the
                // owned String or invoking its hasher. Only pass a bare &str.
                let text = |expr: &'tcx Expr<'tcx>| {
                    self.cell_input(expr) && matches!(*self.check.expr_ty(expr).kind(),
                        ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str())
                };
                return match (access.as_str(), method.as_str()) {
                    ("borrow", "contains") if text(value) => Some(GuardOp::ContainsText(value)),
                    ("borrow_mut", "insert")
                        if let E::MethodCall(_, input, [], _) = value.kind
                        && text(input)
                        && let Some(id) = self.check.type_dependent_def_id(value.hir_id)
                        && !id.is_local()
                        && matches!(tcx.def_path_str(id).as_str(),
                            "std::string::ToString::to_string" | "alloc::string::ToString::to_string")
                        => Some(GuardOp::InsertText(input)),
                    _ => None,
                }.map(|op| (op, None));
            }
            return (access.as_str() == "borrow_mut" && method.as_str() == "push")
                .then_some((GuardOp::Push(args.type_at(0), value), None));
        }
        let field = cell_field.or(payload_field)
            .map(|(_, expr)| self.check.field_index(expr.hir_id).as_usize());
        match (access.as_str(), method.as_str(), optional) {
            ("borrow_mut", "clear", false) => Some(GuardOp::Clear),
            ("borrow", "len", false) => Some(GuardOp::Len),
            ("borrow", "is_empty", false) => Some(GuardOp::Empty),
            ("borrow", "is_some", true) => Some(GuardOp::Some),
            ("borrow", "is_none", true) => Some(GuardOp::None),
            _ => None,
        }.map(|op| (op, field))
    }

    // The provider accesses the real key with borrow() for get and
    // borrow_mut() for set. Other fields, including non-Copy handles, never
    // leave the cell. All fields of a key share Rust's dynamic borrow state.
    fn borrowed_field(
        &self,
        key: DefId,
        cell: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<(String, Ty<'tcx>, Option<&'tcx Expr<'tcx>>)> {
        let tcx = self.tcx;
        let ty::Adt(def, params) = *cell.kind() else { return None };
        if !tcx.is_diagnostic_item(sym::RefCell, def.did()) {
            return None;
        }
        let inner = params.type_at(0);
        let ty::Adt(record, args) = *inner.kind() else { return None };
        if !record.is_struct() {
            return None;
        }
        let E::Closure(closure) = callback.kind else { return None };
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = param.pat.kind else {
            return None;
        };
        let (place, input, expected) = match body.value.kind {
            E::Assign(place, value, _) if self.cell_input(value) => {
                (place, Some(value), "borrow_mut")
            }
            E::Field(..) | E::Unary(UnOp::Deref, _) => (body.value, None, "borrow"),
            E::MethodCall(_, guard, [], _)
                if self.check.type_dependent_def_id(body.value.hir_id)? == tcx.lang_items().clone_fn()?
                    && self.check.expr_ty(body.value) == inner =>
            {
                (guard, None, "borrow")
            }
            _ => return None,
        };
        let (base, field) = match place.kind {
            E::Field(base, ident) => (base, Some(ident)),
            E::Unary(UnOp::Deref, base) if input.is_some() || self.program.types.is_copy(inner) => {
                (base, None)
            }
            E::MethodCall(..) => (place, None),
            _ => return None,
        };
        let E::MethodCall(_, receiver, [], _) = base.kind else { return None };
        let E::Path(ref path) = receiver.kind else { return None };
        let method = self.check.type_dependent_def_id(base.hir_id)?;
        let owner = tcx.impl_of_assoc(method)?;
        if self.check.qpath_res(path, receiver.hir_id) != Res::Local(handle)
            || tcx.trait_of_assoc(method).is_some()
            || tcx.type_of(owner).skip_binder().ty_adt_def()? != def
            || tcx.item_name(method).as_str() != expected
        {
            return None;
        }
        let Some(ident) = field else {
            // Only copy complete records made of inert values. The provider
            // holds the real RefCell guard during the read or replacement.
            let types = &self.program.types;
            if !record.did().is_local()
                || !args.is_empty()
                || !types.slice_snapshot_element(inner)
                || !record.all_fields().all(|field| {
                    let ty = field.ty(tcx, args).skip_normalization();
                    types.is_copy(ty) && types.inert_snapshot_element(ty)
                })
                || input.is_some_and(|value| self.check.expr_ty(value) != inner)
            {
                return None;
            }
            return Some((format!("BaThreadRecord{}", key.index.as_u32()), inner, input));
        };
        if self.check.expr_ty_adjusted(base) != inner {
            return None;
        }
        let (index, member) = record.non_enum_variant().fields.iter().enumerate()
            .find(|(_, member)| member.name == ident.name)?;
        let ty = member.ty(tcx, args).skip_normalization();
        if !(self.program.types.is_copy(ty) && self.program.types.inert_snapshot_element(ty))
            || input.is_some_and(|value| self.check.expr_ty(value) != ty)
        {
            return None;
        }
        let service = format!("BaThreadField{}At{index}", key.index.as_u32());
        Some((service, ty, input))
    }

    // LocalKey<RefCell<Option<Box<dyn Fn(&str)>>>>. The closure may only
    // borrow that cell, inspect Some and invoke its payload on a local &str.
    fn optional_callback(
        &self,
        cell: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        fn single<'a>(expr: &'a Expr<'a>) -> Option<&'a Expr<'a>> {
            let E::Block(block, None) = expr.kind else {
                return Some(expr);
            };
            match (block.stmts, block.expr) {
                ([], Some(value)) => Some(value),
                ([stmt], None) => match stmt.kind {
                    StmtKind::Semi(value) | StmtKind::Expr(value) => Some(value),
                    _ => None,
                },
                _ => None,
            }
        }
        let tcx = self.tcx;
        let ty::Adt(def, params) = *cell.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::RefCell, def.did()) {
            return None;
        }
        let ty::Adt(option, args) = *params.type_at(0).kind() else {
            return None;
        };
        if !tcx.is_lang_item(option.did(), crate::LangItem::Option) {
            return None;
        }
        let boxed = args.type_at(0);
        if !boxed.is_box()
            || crate::types::dynamic(boxed.boxed_ty()?)? != tcx.lang_items().fn_trait()?
        {
            return None;
        }
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, handle, _, None) = param.pat.kind else {
            return None;
        };
        let E::If(cond, yes, None) = single(body.value)?.kind else {
            return None;
        };
        let E::Let(binding) = cond.kind else {
            return None;
        };
        let PatKind::TupleStruct(ref path, [inner], _) = binding.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, binding.pat.hir_id)
        else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::NONE, f, _, None) = inner.kind else {
            return None;
        };
        let E::MethodCall(_, guard, [], _) = binding.init.kind else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = guard.kind else {
            return None;
        };
        for (expr, owner, name) in [(binding.init, option, "as_ref"), (guard, def, "borrow")] {
            let method = self.check.type_dependent_def_id(expr.hir_id)?;
            let imp = tcx.impl_of_assoc(method)?;
            if tcx.trait_of_assoc(method).is_some()
                || tcx.item_name(method).as_str() != name
                || tcx.type_of(imp).skip_binder().ty_adt_def()? != owner
            {
                return None;
            }
        }
        let call = single(yes)?;
        let E::Call(fun, [message]) = call.kind else {
            return None;
        };
        let local = |expr: &Expr<'tcx>| match expr.kind {
            E::Path(ref path) => self.check.qpath_res(path, expr.hir_id),
            _ => Res::Err,
        };
        (local(base) == Res::Local(handle)
            && local(fun) == Res::Local(f)
            && matches!(local(message), Res::Local(_))
            && crate::types::shared_str(self.check.expr_ty(message))
            && self.check.expr_ty(call).is_unit()
            && self.check.expr_ty_adjusted(message) == self.check.expr_ty(message))
        .then_some(message)
    }

    // Permit only value computations. Even for immutable data the address
    // of the callback argument can distinguish threads or different keys.
    fn tls_value_expr(&self, expr: &Expr<'tcx>) -> bool {
        let value = |e| self.tls_value_expr(e);
        if !scalar(self.check.expr_ty(expr)) {
            return false;
        }
        match expr.kind {
            E::Lit(_) | E::Path(_) => true,
            E::Block(block, _) => block.stmts.is_empty() && block.expr.is_some_and(value),
            E::DropTemps(x) | E::Cast(x, _) => value(x),
            E::Unary(UnOp::Deref, x) => {
                matches!(x.kind, E::Path(_))
                    && matches!(self.check.expr_ty(x).kind(),
                    ty::Ref(_, inner, hir::Mutability::Not) if scalar(*inner))
            }
            E::Unary(_, x) => value(x),
            E::Binary(_, x, y) => value(x) && value(y),
            E::If(test, yes, Some(no)) => value(test) && value(yes) && value(no),
            E::MethodCall(_, x, args, _) => {
                self.check
                    .type_dependent_def_id(expr.hir_id)
                    .is_some_and(|id| {
                        self.tcx.crate_name(id.krate).as_str() == "core"
                            && self.tcx.trait_of_assoc(id).is_none()
                    })
                    && (value(x)
                        || (matches!(x.kind, E::Path(_))
                            && scalar(self.check.expr_ty(x).peel_refs())))
                    && args.iter().all(value)
            }
            _ => false,
        }
    }

    fn thread_local_with(&mut self, init: DefId, callback: &'tcx Expr<'tcx>) -> Code {
        let ty = self.tcx.type_of(init).skip_binder();
        if !scalar(ty)
            || !matches!(callback.kind, E::Closure(c)
                if self.tls_value_expr(self.tcx.hir_body(c.body).value))
        {
            return Err("non-value thread-local callback".into());
        }
        let value = self.constant(init)?;
        let local = self.unique_local(format!(
            "baThreadValue{}",
            callback.hir_id.local_id.as_u32()
        ));
        let mut lines = vec![format!("let {local}: {} = {value}", self.ty(ty)?)];
        let result = self.closure(callback, &[&local], &mut lines)?;
        lines.push(result);
        Ok(block(&lines))
    }

    fn thread_local_get(&self, key: DefId, init: DefId, get: DefId, cell: Ty<'tcx>) -> Code {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *cell.kind() else {
            return Err("expected a thread-local Cell".into());
        };
        if !tcx.is_diagnostic_item(sym::Cell, def.did()) || tcx.visibility(key).is_public() {
            return Err("externally accessible thread-local key".into());
        }
        let inner = args.type_at(0);
        if !scalar(inner) {
            return Err("non-scalar thread-local cell".into());
        }
        let mut scan = ReadOnly {
            tcx,
            key,
            get,
            reads: 0,
            rejected: false,
        };
        tcx.hir_walk_toplevel_module(&mut scan);
        if scan.rejected || scan.reads == 0 {
            return Err("mutable or escaping thread-local key".into());
        }
        // Cell<T> has the same in-memory representation as T.
        let value = tcx
            .const_eval_poly(init)
            .map_err(|_| "unevaluated thread-local cell")?;
        self.render_constant(inner, value)
    }
}
