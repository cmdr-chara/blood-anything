//! Host-backed access to shared fields of one borrowed record.
//! Keep a ticket to the original holder, never synthesize a new Rc. The
//! provider resolves the declared field on each operation, so cloned
//! holders and even two aliases in the same record see each other's writes.
use super::cell_path::CellPath;
use super::*;
use crate::program::builtin_reborrow;
use crate::types::Types;
use hir::HirId;
use hir::intravisit::Visitor;

mod locked;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Rc,
    Cells,
    Mutex(hir::Mutability),
    Collections(hir::Mutability),
}

pub(crate) struct RcSlots<'tcx> {
    owner: DefId,
    mode: Mode,
    pub(super) operations: HashMap<HirId, Slot<'tcx>>,
    forwards: HashSet<(DefId, HirId)>,
    pure: HashSet<DefId>,
}

pub(super) struct Slot<'tcx> {
    field: Location,
    ty: Ty<'tcx>,
    action: Action<'tcx>,
}

enum Location {
    Direct(usize),
    Path(CellPath),
}

enum Action<'tcx> {
    Locked(Box<locked::Call<'tcx>>),
    Get,
    Set(&'tcx Expr<'tcx>),
    Len,
    Clear,
    Size { empty: bool },
    Presence { inverted: bool },
    Cloned(&'tcx Expr<'tcx>),
    Snapshot,
    Push(&'tcx Expr<'tcx>),
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    binding: HirId,
    body: &'tcx hir::Body<'tcx>,
    slots: RcSlots<'tcx>,
    chain: &'a mut HashSet<hir::BodyId>,
    invalid: bool,
}

fn parent_method<'tcx>(
    tcx: TyCtxt<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx [Expr<'tcx>])> {
    let hir::Node::Expr(call) = tcx.parent_hir_node(expr.hir_id) else {
        return None;
    };
    let E::MethodCall(_, receiver, args, _) = call.kind else {
        return None;
    };
    (receiver.hir_id == expr.hir_id).then_some((call, args))
}

fn scalar(ty: Ty<'_>) -> bool {
    (ty.is_numeric() || ty.is_bool() || ty.is_char()) && !wide_int(ty)
}

fn transferable<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    match *ty.kind() {
        ty::Tuple(fields) => fields.iter().all(|t| transferable(tcx, t)),
        ty::Adt(def, _) => tcx.is_lang_item(def.did(), crate::LangItem::String),
        _ => scalar(ty),
    }
}

impl<'tcx> Proof<'_, 'tcx> {
    // These operands cannot observe a RefMut. A local formatting helper
    // on a frozen value additionally has to remain effect-free after the
    // call graph reaches a fixed point (including transitive services).
    fn push_argument(&mut self, expr: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        let ty = check.expr_ty(expr);
        if !transferable(tcx, ty) || !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        match expr.kind {
            E::Path(ref path) if matches!(check.qpath_res(path, expr.hir_id), Res::Local(_)) => {}
            E::Lit(lit) if crate::types::views::snapshot_literal(tcx, ty, lit.node) => {}
            E::Tup(items) => {
                for item in items {
                    self.push_argument(item)?;
                }
            }
            E::MethodCall(_, receiver, [], _) => {
                let method = check.type_dependent_def_id(expr.hir_id)?;
                let input = check.expr_ty(receiver);
                if matches!(receiver.kind, E::Lit(_))
                    && matches!(*input.kind(), ty::Ref(_, t, _) if t.is_str())
                    && tcx.is_lang_item(ty.ty_adt_def()?.did(), crate::LangItem::String)
                    && tcx.is_diagnostic_item(sym::Into, tcx.trait_of_assoc(method)?)
                    && tcx.item_name(method).as_str() == "into"
                {
                    return Some(());
                }
                let E::Path(ref path) = receiver.kind else {
                    return None;
                };
                if !matches!(check.qpath_res(path, receiver.hir_id), Res::Local(_))
                    || !builtin_reborrow(check.expr_adjustments(receiver))
                {
                    return None;
                }
                if Some(method) == tcx.lang_items().clone_fn() && input == ty {
                    return Some(());
                }
                if !method.is_local()
                    || tcx.trait_of_assoc(method).is_some()
                    || tcx.generics_of(method).count() != 0
                    || track_caller(tcx, method)
                    || self.types.borrowed(input)
                    || !self.types.slice_snapshot_element(input)
                {
                    return None;
                }
                let sig = normalized_signature(tcx, Key::original(method)).ok()?;
                if sig.safety().is_unsafe()
                    || !matches!(sig.inputs(), [r] if matches!(*r.kind(), ty::Ref(_, t, hir::Mutability::Not) if t == input))
                {
                    return None;
                }
                self.slots.pure.insert(method);
            }
            _ => return None,
        }
        Some(())
    }

    // Resolve inherent operations on the original collection. Only clear
    // accepts a mutable field borrow and only under an exclusive root.
    fn collection(&mut self, root: hir::Mutability, field: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        let (site, []) = parent_method(tcx, field)? else {
            return None;
        };
        let method = check.type_dependent_def_id(site.hir_id)?;
        let ty = check.expr_ty(field);
        let def = ty.ty_adt_def()?;
        let ty::Ref(_, target, borrow) = *check.expr_ty_adjusted(field).kind() else {
            return None;
        };
        if target != ty
            || tcx.trait_of_assoc(method).is_some()
            || tcx
                .type_of(tcx.impl_of_assoc(method)?)
                .skip_binder()
                .ty_adt_def()
                != Some(def)
            || !builtin_reborrow(check.expr_adjustments(field))
            || !check.expr_adjustments(site).is_empty()
        {
            return None;
        }
        let name = tcx.item_name(method);
        let (action, output) = if self.types.option_payload(ty).is_some() {
            let inverted = match name.as_str() {
                "is_some" => false,
                "is_none" => true,
                _ => return None,
            };
            (Action::Presence { inverted }, tcx.types.bool)
        } else {
            let kinds = [
                sym::Vec,
                rustc_span::Symbol::intern("VecDeque"),
                sym::HashMap,
                sym::HashSet,
            ];
            if !kinds
                .into_iter()
                .any(|kind| tcx.is_diagnostic_item(kind, def.did()))
            {
                return None;
            }
            match name.as_str() {
                "len" => (Action::Size { empty: false }, tcx.types.usize),
                "is_empty" => (Action::Size { empty: true }, tcx.types.usize),
                "clear" if root.is_mut() && check.expr_ty(site).is_unit() => {
                    (Action::Clear, tcx.types.unit)
                }
                _ => return None,
            }
        };
        if borrow.is_mut() != matches!(action, Action::Clear) {
            return None;
        }
        let path = CellPath::project(self.types, self.body, field, root)?;
        self.slots.operations.insert(
            site.hir_id,
            Slot {
                field: Location::Path(path),
                ty: output,
                action,
            },
        );
        Some(())
    }

    fn operation(&mut self, mut field: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let check = self.check;
        if matches!(self.slots.mode, Mode::Mutex(_)) {
            return self.locked(field);
        }
        let (location, inner) = if self.slots.mode != Mode::Rc {
            while let hir::Node::Expr(next) = tcx.parent_hir_node(field.hir_id)
                && matches!(next.kind, E::Field(..))
            {
                field = next;
            }
            if let Mode::Collections(root) = self.slots.mode {
                return self.collection(root, field);
            }
            let (path, cell) = CellPath::resolve(self.types, self.body, field)?;
            (Location::Path(path), cell)
        } else {
            let index = check.field_index(field.hir_id).as_usize();
            (
                Location::Direct(index),
                self.types.rc_target(check.expr_ty(field))?,
            )
        };
        let ty::Adt(container, args) = *inner.kind() else {
            return None;
        };
        let (call, operands) = parent_method(tcx, field)?;
        let method = check.type_dependent_def_id(call.hir_id)?;
        let inherent = |id: DefId, owner: Ty<'tcx>| {
            tcx.trait_of_assoc(id).is_none()
                && tcx.impl_of_assoc(id).is_some_and(|imp| {
                    tcx.type_of(imp).skip_binder().ty_adt_def() == owner.ty_adt_def()
                })
        };
        let (site, ty, action) = if tcx.is_diagnostic_item(sym::Cell, container.did()) {
            let ty = args.type_at(0);
            if !scalar(ty) || !inherent(method, inner) {
                return None;
            }
            let action = match (tcx.item_name(method).as_str(), operands) {
                ("get", []) => Action::Get,
                ("set", [arg]) if check.expr_ty(arg) == ty => Action::Set(arg),
                _ => return None,
            };
            (call, ty, action)
        } else if self.slots.mode != Mode::Rc {
            return None;
        } else if tcx.is_diagnostic_item(sym::RefCell, container.did()) {
            if !operands.is_empty() {
                return None;
            }
            let (site, args) = parent_method(tcx, call)?;
            // A Ref or RefMut temporary survives the entire statement.
            // Do not shorten that loan across a sibling expression.
            match tcx.parent_hir_node(site.hir_id) {
                hir::Node::Stmt(stmt)
                    if matches!(stmt.kind, StmtKind::Semi(_) | StmtKind::Expr(_)) => {}
                hir::Node::Block(block)
                    if matches!(self.body.value.kind, E::Block(root, _) if root.hir_id == block.hir_id)
                        && block.expr.is_some_and(|e| e.hir_id == site.hir_id) => {}
                _ => return None,
            }
            let id = check.type_dependent_def_id(site.hir_id)?;
            let write = !args.is_empty();
            let borrow = if write { "borrow_mut" } else { "borrow" };
            let vec = self
                .types
                .rc_guard_payload(check, call, check.expr_ty(field), borrow)?;
            let ty::Adt(_, params) = *vec.kind() else {
                return None;
            };
            let item = self.types.vec_element(vec)?;
            if !self.types.global_allocator(params) || !transferable(tcx, item) {
                return None;
            }
            match args {
                [] if Some(id) == tcx.lang_items().clone_fn() && check.expr_ty(site) == vec => {
                    (site, vec, Action::Snapshot)
                }
                [arg]
                    if tcx.item_name(id).as_str() == "push"
                        && inherent(id, vec)
                        && check.expr_ty(arg) == item =>
                {
                    self.push_argument(arg)?;
                    (site, item, Action::Push(arg))
                }
                _ => return None,
            }
        } else {
            let item = self.types.vec_element(inner)?;
            if !self.types.global_allocator(args) || tcx.trait_of_assoc(method).is_some() {
                return None;
            }
            match (tcx.item_name(method).as_str(), operands) {
                ("len", []) if inherent(method, inner) => (call, tcx.types.usize, Action::Len),
                ("get", [index])
                    if check.expr_ty(index) == tcx.types.usize
                        && tcx
                            .type_of(tcx.impl_of_assoc(method)?)
                            .skip_binder()
                            .is_slice()
                        && !self.types.borrowed(item)
                        && (transferable(tcx, item) || self.types.slice_snapshot_element(item)) =>
                {
                    let (site, []) = parent_method(tcx, call)? else {
                        return None;
                    };
                    let id = check.type_dependent_def_id(site.hir_id)?;
                    if tcx.item_name(id).as_str() != "cloned"
                        || !self.types.is_option_method(id)
                        || self.types.option_payload(check.expr_ty(site)) != Some(item)
                    {
                        return None;
                    }
                    (site, check.expr_ty(site), Action::Cloned(index))
                }
                _ => return None,
            }
        };
        let field = location;
        self.slots
            .operations
            .insert(site.hir_id, Slot { field, ty, action });
        Some(())
    }

    fn use_of(&mut self, expr: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        if !builtin_reborrow(self.check.expr_adjustments(expr)) {
            return None;
        }
        let hir::Node::Expr(parent) = tcx.parent_hir_node(expr.hir_id) else {
            return None;
        };
        let callee = match parent.kind {
            E::Field(..) => return self.operation(parent),
            E::MethodCall(_, receiver, [key, callback], _)
                if receiver.hir_id == expr.hir_id
                    && matches!(self.slots.mode, Mode::Mutex(_))
                    && matches!(callback.kind, E::Closure(_)) =>
            {
                return self.locked_adapter(parent, key, callback);
            }
            E::MethodCall(_, receiver, _, _) if receiver.hir_id == expr.hir_id => {
                self.check.type_dependent_def_id(parent.hir_id)?
            }
            E::Call(fun, [first, ..]) if first.hir_id == expr.hir_id => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn | DefKind::AssocFn, id) =
                    self.check.qpath_res(path, fun.hir_id)
                else {
                    return None;
                };
                id
            }
            _ => return None,
        };
        if tcx.trait_of_assoc(callee).is_some() {
            return None;
        }
        if !self
            .slots
            .forwards
            .iter()
            .any(|(method, _)| *method == callee)
        {
            let body = tcx.hir_maybe_body_owned_by(callee.as_local()?)?;
            RcSlots::scan(
                self.types,
                body,
                self.slots.owner,
                self.slots.mode,
                self.chain,
            )?;
        }
        self.slots.forwards.insert((callee, expr.hir_id));
        Some(())
    }
}

impl<'tcx> Visitor<'tcx> for Proof<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if self.invalid {
            return;
        }
        if let E::Closure(closure) = expr.kind
            && self
                .types
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|capture| capture.get_root_variable() == self.binding)
        {
            self.invalid = true;
            return;
        }
        if matches!(expr.kind, E::Path(ref path)
            if self.check.qpath_res(path, expr.hir_id) == Res::Local(self.binding))
        {
            self.invalid = self.use_of(expr).is_none();
        } else {
            intravisit::walk_expr(self, expr);
        }
    }
}

impl<'tcx> RcSlots<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, owner, _) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(types.tcx)
            || !args.is_empty()
            || def.non_enum_variant().fields.len() < 2
            || !def.all_fields().all(|f| {
                types
                    .rc_target(f.ty(types.tcx, args).skip_normalization())
                    .is_some()
            })
        {
            return None;
        }
        Self::scan(types, body, def.did(), Mode::Rc, &mut HashSet::new())
    }

    // Partial views can omit live Cell and collection fields. Require
    // every receiver use to follow the same protocol, including callees.
    pub(crate) fn prove_fields(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, owner, root) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.did().is_local() || !def.is_struct() || !args.is_empty() {
            return None;
        }
        let scan = |mode| Self::scan(types, body, def.did(), mode, &mut HashSet::new());
        if !root.is_mut()
            && let Some(slots) = scan(Mode::Cells)
        {
            return Some(slots);
        }
        scan(Mode::Collections(root)).or_else(|| scan(Mode::Mutex(root)))
    }

    fn scan(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: DefId,
        mode: Mode,
        chain: &mut HashSet<hir::BodyId>,
    ) -> Option<Self> {
        let first = body.params.first()?;
        let check = types.tcx.typeck_body(body.id());
        let receiver = check.pat_ty(first.pat);
        let ty::Ref(_, original, mutability) = *receiver.kind() else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = first.pat.kind else {
            return None;
        };
        if let Mode::Collections(root) | Mode::Mutex(root) = mode
            && (mutability != root
                || track_caller(types.tcx, first.hir_id.owner.def_id.to_def_id()))
        {
            return None;
        }
        if original.ty_adt_def()?.did() != owner || !chain.insert(body.id()) {
            return None;
        }
        let mut proof = Proof {
            types,
            check,
            binding,
            body,
            chain,
            invalid: false,
            slots: Self {
                owner,
                mode,
                operations: HashMap::new(),
                forwards: HashSet::new(),
                pure: HashSet::new(),
            },
        };
        proof.visit_expr(body.value);
        proof.chain.remove(&body.id());
        let slots = proof.slots;
        if proof.invalid
            || (slots.forwards.is_empty()
                && slots
                    .operations
                    .values()
                    .all(|op| matches!(op.action, Action::Len | Action::Cloned(_))))
        {
            return None;
        }
        // Existing snapshots and field summaries take priority. Forwarders
        // only reach this point when each callee needed a live projection.
        if let Mode::Collections(root) = mode
            && slots.forwards.is_empty()
            && (types.input_type(body, 0, receiver, None).is_ok()
                || root.is_mut()
                    && !slots
                        .operations
                        .values()
                        .any(|op| matches!(op.action, Action::Clear)))
        {
            return None;
        }
        Some(slots)
    }

    pub(crate) fn requires_pure(&self, method: DefId) -> bool {
        self.pure.contains(&method)
    }

    pub(super) fn forwards(&self, next: &Self, method: DefId, args: &[&Expr<'_>]) -> bool {
        self.owner == next.owner
            && self.mode == next.mode
            && args
                .first()
                .is_some_and(|arg| self.forwards.contains(&(method, arg.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> String {
        let prefix = match self.mode {
            Mode::Rc => "BaRcSlots",
            Mode::Cells => "BaCellSlots",
            Mode::Mutex(hir::Mutability::Not) => "BaMutexSlots",
            Mode::Mutex(hir::Mutability::Mut) => "BaMutexMut",
            Mode::Collections(hir::Mutability::Not) => "BaCollectionSlots",
            Mode::Collections(hir::Mutability::Mut) => "BaCollectionMut",
        };
        let name = format!("{prefix}{}", self.owner.index.as_u32());
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("@derive(Copy)\npub struct {name} {{ token: u64 }}"));
        name
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn rc_slot(&mut self, slot: &Slot<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        let token = format!("{}.token", function.params[0].0);
        let ty = self.ty(slot.ty)?;
        let (tag, params, output) = match slot.action {
            Action::Locked(ref op) => {
                let mut params = String::new();
                for (i, arg) in op.args.iter().enumerate() {
                    let input = self.ty(self.check.expr_ty(arg))?;
                    params.push_str(&format!(", arg{i}: {input}"));
                }
                ("Locked", params, " -> bool".into())
            }
            Action::Get => ("Get", String::new(), format!(" -> {ty}")),
            Action::Set(_) => ("Set", format!(", value: {ty}"), String::new()),
            Action::Clear => ("Clear", String::new(), " -> bool".into()),
            Action::Presence { .. } => ("Present", String::new(), format!(" -> {ty}")),
            Action::Size { .. } | Action::Len => ("Len", String::new(), format!(" -> {ty}")),
            Action::Cloned(_) => ("Cloned", ", index: u64".into(), format!(" -> {ty}")),
            Action::Snapshot => ("Snapshot", String::new(), format!(" -> Option<{ty}>")),
            Action::Push(_) => ("Push", format!(", value: {ty}"), " -> bool".into()),
        };
        let (suffix, mut description) = match &slot.field {
            Location::Direct(index) => (index.to_string(), String::new()),
            Location::Path(path) => (path.name(), format!("    // {}\n", path.describe(self.tcx))),
        };
        let mut service = format!("{}At{suffix}{tag}", function.params[0].1);
        if let Action::Locked(ref op) = slot.action {
            description = op.describe(self.tcx, &mut service);
        }
        if self.unique_local(service.clone()) != service {
            return Err("shadowed Rc field service".into());
        }
        let operations = if matches!(slot.action, Action::Push(_)) {
            format!(
                "    fn available(token: u64) -> bool;\n    fn run(token: u64{params}){output};"
            )
        } else {
            format!("    fn run(token: u64{params}){output};")
        };
        let decl = format!("pub service {service} {{\n{description}{operations}\n}}");
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert(decl);
        self.effects.needs.insert(service.clone());
        let call = format!("{service}.run({token}");
        Ok(match slot.action {
            Action::Locked(ref op) => op.invoke(self, call)?,
            // The provider catches unwind around the real clear (including
            // element destructors). Abort the caller before its next operation.
            Action::Clear => format!("{{ assert {call}) }}"),
            Action::Size { empty: true } => format!("({call}) == 0u64)"),
            Action::Presence { inverted: true } => format!("(!{call}))"),
            Action::Get | Action::Len | Action::Size { .. } | Action::Presence { .. } => {
                format!("{call})")
            }
            Action::Set(arg) | Action::Cloned(arg) => format!("{call}, {})", self.expr(arg)?),
            Action::Snapshot => {
                format!("match {call}) {{ .Some(values) => values, .None => {{ assert false }} }}")
            }
            // A native trap in a nested argument can bypass Blood defer.
            // Probe the real RefCell first, before any possible panic. Rc is
            // thread-local and the proven operand cannot touch the provider,
            // so a second try_borrow_mut inside run sees the same loan state.
            // Both host operations release their RefMut before returning.
            Action::Push(arg) => block(&[
                format!("assert {service}.available({token})"),
                format!("assert {call}, {})", self.expr(arg)?),
            ]),
        })
    }
}
