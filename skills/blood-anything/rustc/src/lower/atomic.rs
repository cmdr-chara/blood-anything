use super::*;
use rustc_abi::Size;
use rustc_middle::mir::interpret::alloc_range;

// Host-backed atomic cells. The Blood service is the integration boundary:
// one service is issued for one rustc static DefId, so distinct statics never
// share host state. Ordering values use Blood's own std.sync.Ordering enum,
// whose variants and C11-style semantics correspond to Rust's atomic Ordering.
impl<'tcx> Lower<'_, 'tcx> {
    fn direct_atomic_static(&self, receiver: &'tcx Expr<'tcx>) -> Result<DefId, String> {
        let E::Path(ref path) = receiver.kind else {
            return Err("atomic receiver is not a direct static".into());
        };
        let Res::Def(DefKind::Static { .. }, key) = self.check.qpath_res(path, receiver.hir_id)
        else {
            return Err("atomic receiver is not a direct static".into());
        };
        if !key.is_local()
            || self.tcx.is_mutable_static(key)
            || self.tcx.is_thread_local_static(key)
        {
            return Err("atomic static identity".into());
        }
        Ok(key)
    }

    fn atomic_order(&self, arg: &Expr<'tcx>, operation: &str) -> Code {
        let E::Path(ref path) = arg.kind else {
            return Err("dynamic atomic ordering".into());
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, arg.hir_id) else {
            return Err("unknown atomic ordering".into());
        };
        let variant = self.tcx.parent(ctor);
        let name = self.tcx.item_name(variant);
        if !self
            .tcx
            .is_diagnostic_item(sym::Ordering, self.tcx.parent(variant))
            || !matches!(
                name,
                sym::Relaxed | sym::Acquire | sym::Release | sym::AcqRel | sym::SeqCst
            )
            || (operation == "load" && matches!(name, sym::Release | sym::AcqRel))
            || (operation == "store" && matches!(name, sym::Acquire | sym::AcqRel))
        {
            return Err("unsupported atomic ordering".into());
        }
        Ok(format!("std.sync.Ordering.{name}"))
    }

    pub(super) fn atomic_call(
        &mut self,
        call: &Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        operands: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !atomic_usize_method(self.tcx, self.check.expr_ty(receiver), method) {
            return Ok(None);
        }
        let operation = self.tcx.item_name(method);
        let operation = operation.as_str();
        let key = self.direct_atomic_static(receiver)?;
        let service = format!("BaAtomicUsize{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("atomic service name collision".into());
        }
        let initial = self
            .tcx
            .eval_static_initializer(key)
            .map_err(|_| "atomic initializer")?;
        let word = self.tcx.data_layout.pointer_size();
        let env = ty::TypingEnv::fully_monomorphized();
        let layout = self
            .tcx
            .layout_of(env.as_query_input(self.check.expr_ty(receiver)))
            .map_err(|_| "atomic layout")?;
        if initial.inner().size() != word || layout.size != word {
            return Err("atomic layout".into());
        }
        let bits = initial
            .inner()
            .read_scalar(&self.tcx, alloc_range(Size::ZERO, word), false)
            .map_err(|_| "unreadable atomic initializer")?
            .to_target_usize(&self.tcx)
            .discard_err()
            .ok_or("invalid atomic initializer")?;
        self.program.types.witness_declarations.borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| format!(
                "// Host cell for rustc static {path}
pub service {service} {{
    fn load(order: std.sync.Ordering) -> u64;
    fn store(value: u64, order: std.sync.Ordering);
    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool);
}}

pub fn {service}Initial() -> u64 {{ {bits}u64 }}

// Provide one instance for the lifetime of the Rust static.
pub layer {service}Cell: {service} {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({service}Initial())
    fn load(order: std.sync.Ordering) -> u64 {{ state.load(order) }}
    fn store(value: u64, order: std.sync.Ordering) {{ state.store(value, order) }}
    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool) {{
        state.compare_exchange(expected, desired, ok, fail_order)
    }}
}}",
                path = self.tcx.def_path_str(key)
            ));
        self.effects.needs.insert(service.clone());
        let code = match (operation, operands) {
            ("load", [order]) => {
                format!("{service}.load({})", self.atomic_order(order, operation)?)
            }
            ("store", [value, order]) => format!(
                "{service}.store({}, {})",
                self.expr(value)?,
                self.atomic_order(order, operation)?
            ),
            ("compare_exchange", [expected, desired, ok, fail_order]) => {
                self.std_results.insert(call.hir_id);
                let suffix = expected.hir_id.local_id.as_u32();
                let pair = self.unique_local(format!("baAtomicCas{suffix}"));
                block(&[
                    format!(
                        "let {pair}: (u64, bool) = {service}.compare_exchange({}, {}, {}, {})",
                        self.expr(expected)?,
                        self.expr(desired)?,
                        self.atomic_order(ok, operation)?,
                        self.atomic_order(fail_order, "load")?
                    ),
                    format!(
                        "if {pair}.1 {{ std.Result<u64, u64>.Ok({pair}.0) }} else {{ std.Result<u64, u64>.Err({pair}.0) }}"
                    ),
                ])
            }
            _ => return Err("atomic operation operands".into()),
        };
        Ok(Some(code))
    }
}

// Follow rustc's invalid_atomic_ordering lint. Check the receiver and
// inherent impl independently so neither Deref nor an extension trait
// can stand in for a direct access to the declared static.
fn atomic_usize_method<'tcx>(tcx: TyCtxt<'tcx>, receiver: Ty<'tcx>, method: DefId) -> bool {
    let ty::Adt(def, args) = *receiver.kind() else {
        return false;
    };
    tcx.is_diagnostic_item(sym::Atomic, def.did())
        && args.type_at(0).is_usize()
        && tcx.inherent_impl_of_assoc(method).is_some_and(|owner| {
            tcx.type_of(owner)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                == Some(def)
        })
}

// An unsafe wrapper may do just a single, safe atomic store. Check all
// operands here, before the ordinary method lowering checks the slot and
// ordering. No nested calls, user conversions or extra statements.
pub(crate) fn atomic_store_wrapper(tcx: TyCtxt<'_>, id: DefId) -> bool {
    let Some(local) = id.as_local() else {
        return false;
    };
    let body = tcx.hir_body_owned_by(local);
    let [param] = body.params else { return false };
    let E::Block(block, _) = body.value.kind else {
        return false;
    };
    let expr = match (block.stmts, block.expr) {
        ([stmt], None) => match stmt.kind {
            StmtKind::Semi(expr) => expr,
            _ => return false,
        },
        ([], Some(expr)) => expr,
        _ => return false,
    };
    let E::MethodCall(_, receiver, [value, order], _) = expr.kind else {
        return false;
    };
    let check = tcx.typeck(local);
    let Some(method) = check.type_dependent_def_id(expr.hir_id) else {
        return false;
    };
    let arg = match value.kind {
        E::Cast(arg, _)
            if check
                .expr_ty(arg)
                .ty_adt_def()
                .is_some_and(|def| def.is_enum() && def.all_fields().next().is_none()) =>
        {
            arg
        }
        _ => value,
    };
    tcx.item_name(method) == sym::store
        && atomic_usize_method(tcx, check.expr_ty(receiver), method)
        && matches!(receiver.kind, E::Path(_))
        && matches!(order.kind, E::Path(_))
        && matches!(arg.kind, E::Path(ref path) if check.qpath_res(path, arg.hir_id) == Res::Local(param.pat.hir_id))
}

fn foreign_spin_hint(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if !tcx.is_foreign_item(id) {
        return false;
    }
    let attrs = tcx.codegen_fn_attrs(id);
    let symbol = attrs.symbol_name.unwrap_or_else(|| tcx.item_name(id));
    if !matches!(symbol.as_str(), "llvm.x86.sse2.pause" | "llvm.aarch64.isb") {
        return false;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    sig.abi() == rustc_abi::ExternAbi::LlvmIntrinsic
        && sig.inputs().is_empty()
        && sig.output().is_unit()
        && !sig.c_variadic()
}

// Follow effect-free calls and control-flow edges to a compiler intrinsic.
// Reject recursion, loops, branches and all other observable operations.
pub(super) fn spin_hint(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if id.is_local() || tcx.def_kind(id) != DefKind::Fn {
        return false;
    }
    // core::hint::spin_loop is an optional processor hint, not a Rust
    // memory fence. Match the actual core item, not a user lookalike. On
    // AArch64 its implementation calls __isb with a const argument, which
    // deliberately does not satisfy the generic effect-free chain below.
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    if tcx.lang_items().sized_trait().is_some_and(|core| core.krate == id.krate)
        && matches!(tcx.def_path_str(id).as_str(), "core::hint::spin_loop" | "std::hint::spin_loop")
        && tcx.generics_of(id).count() == 0
        && sig.inputs().is_empty() && sig.output().is_unit()
        && !sig.safety().is_unsafe() && !sig.c_variadic()
    {
        return true;
    }
    let mut current = id;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        if foreign_spin_hint(tcx, current) {
            return true;
        }
        if tcx.is_foreign_item(current)
            || !tcx.is_mir_available(current)
            || tcx.generics_of(current).count() != 0
        {
            return false;
        }
        let sig = tcx.fn_sig(current).instantiate_identity().skip_binder();
        if !sig.inputs().is_empty()
            || !sig.output().is_unit()
            || sig.c_variadic()
            || sig.safety().is_unsafe()
        {
            return false;
        }
        let body = tcx.optimized_mir(current);
        let mut at = rustc_middle::mir::START_BLOCK;
        let mut next = None;
        let mut visited = HashSet::new();
        loop {
            use rustc_middle::mir::TerminatorKind;
            if !visited.insert(at) || !body[at].statements.is_empty() {
                return false;
            }
            match &body[at].terminator().kind {
                TerminatorKind::Goto { target } => at = *target,
                TerminatorKind::Return => break,
                TerminatorKind::Call {
                    func,
                    args,
                    target: Some(target),
                    ..
                } if next.is_none() && args.is_empty() => {
                    let ty::FnDef(callee, _) = *func.ty(&body.local_decls, tcx).kind() else {
                        return false;
                    };
                    next = Some(callee);
                    at = *target;
                }
                _ => return false,
            }
        }
        let Some(callee) = next else { return false };
        current = callee;
    }
    false
}
