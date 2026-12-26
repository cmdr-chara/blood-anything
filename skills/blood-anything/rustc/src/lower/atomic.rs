use super::*;

// Host-backed atomic cells. The Blood service is the integration boundary:
// one service is issued for one rustc static DefId, so distinct statics never
// share host state. Ordering values use Blood's own std.sync.Ordering enum,
// whose variants and C11-style semantics correspond to Rust's atomic Ordering.
impl<'tcx> Lower<'_, 'tcx> {
    fn atomic_adt(&self, ty: Ty<'tcx>) -> Option<(ty::AdtDef<'tcx>, ty::GenericArgsRef<'tcx>)> {
        let ty::Adt(def, args) = *ty.peel_refs().kind() else {
            return None;
        };
        self.tcx
            .is_diagnostic_item(sym::Atomic, def.did())
            .then_some((def, args))
    }

    fn atomic_ordering(&self, ty: Ty<'tcx>) -> bool {
        matches!(
            ty.kind(),
            ty::Adt(def, _) if self.tcx.is_diagnostic_item(sym::Ordering, def.did())
        )
    }

    fn inherent_atomic_method(&self, method: DefId) -> bool {
        let tcx = self.tcx;
        if tcx.trait_of_assoc(method).is_some() {
            return false;
        }
        let Some(owner) = tcx.impl_of_assoc(method) else {
            return false;
        };
        tcx.type_of(owner)
            .skip_binder()
            .ty_adt_def()
            .is_some_and(|def| tcx.is_diagnostic_item(sym::Atomic, def.did()))
    }

    fn direct_atomic_static(&self, receiver: &'tcx Expr<'tcx>) -> Result<DefId, String> {
        let E::Path(ref path) = receiver.kind else {
            return Err("atomic receiver is not a direct static".into());
        };
        let Res::Def(DefKind::Static { .. }, key) = self.check.qpath_res(path, receiver.hir_id)
        else {
            return Err("atomic receiver is not a direct static".into());
        };
        if !key.is_local() || self.tcx.is_mutable_static(key) || self.tcx.is_thread_local_static(key) {
            return Err("atomic static identity".into());
        }
        Ok(key)
    }

    fn atomic_initial_value(&self, key: DefId, ty: Ty<'tcx>) -> Result<u64, String> {
        let env = ty::TypingEnv::fully_monomorphized();
        let layout = self
            .tcx
            .layout_of(env.as_query_input(ty))
            .map_err(|_| "atomic static layout".to_owned())?;
        let word = self.tcx.data_layout.pointer_size();
        if layout.size != word {
            return Err("atomic static layout".into());
        }
        let allocation = self
            .tcx
            .eval_static_initializer(key)
            .map_err(|_| "atomic static initializer".to_owned())?;
        if allocation.inner().size() != word {
            return Err("atomic static initializer width".into());
        }
        allocation
            .inner()
            .read_scalar(
                &self.tcx,
                rustc_middle::mir::interpret::alloc_range(rustc_abi::Size::ZERO, word),
                false,
            )
            .ok()
            .and_then(|scalar| scalar.to_target_usize(&self.tcx).discard_err())
            .map(|value| value as u64)
            .ok_or_else(|| "atomic static initializer value".into())
    }

    // Classify by the resolved inherent method's type signature after proving
    // that the impl belongs to rustc's Atomic type. load/store/compare_exchange
    // are the only operations needed at this boundary. compare_exchange_weak has
    // the same signature; strong CAS is a sound refinement of its permitted
    // spurious failures, so either strong or weak can use this operation.
    fn atomic_operation(&self, method: DefId) -> Option<&'static str> {
        if !self.inherent_atomic_method(method) {
            return None;
        }
        let sig = self.tcx.fn_sig(method).instantiate_identity().skip_binder();
        if sig.c_variadic() || sig.safety().is_unsafe() {
            return None;
        }
        let inputs = sig.inputs();
        let output = sig.output();
        if inputs.len() == 2 && self.atomic_ordering(inputs[1]) && !output.is_unit() {
            return Some("load");
        }
        if inputs.len() == 3
            && inputs[1] != inputs[2]
            && self.atomic_ordering(inputs[2])
            && output.is_unit()
        {
            return Some("store");
        }
        if inputs.len() == 5
            && inputs[1] == inputs[2]
            && self.atomic_ordering(inputs[3])
            && self.atomic_ordering(inputs[4])
            && result_parts(self.tcx, output).is_some_and(|(ok, err)| ok == inputs[1] && err == inputs[1])
        {
            return Some("compare_exchange");
        }
        None
    }

    pub(super) fn atomic_call(
        &mut self,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        operands: &'tcx [Expr<'tcx>],
        site: hir::HirId,
    ) -> Result<Option<String>, String> {
        let atomic_ty = self.check.expr_ty(receiver).peel_refs();
        let Some((_, args)) = self.atomic_adt(self.check.expr_ty(receiver)) else {
            return Ok(None);
        };
        if args.type_at(0) != self.tcx.types.usize {
            return Err("atomic payload width".into());
        }
        let Some(operation) = self.atomic_operation(method) else {
            return Ok(None);
        };
        let key = self.direct_atomic_static(receiver)?;
        let service = format!("BaAtomicUsize{}", key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("atomic service name collision".into());
        }
        let initial = self.atomic_initial_value(key, atomic_ty)?;
        self.program.types.witness_declarations.borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| format!(
                "// Host cell for rustc static {}\npub service {service} default {service}Default {{\n    fn load(order: std.sync.Ordering) -> u64;\n    fn store(value: u64, order: std.sync.Ordering);\n    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool);\n}}\n\n// Exact initializer of the rustc static. Hosts may wrap or replace this\n// layer, but replacing it changes the integration contract.\npub layer {service}Default: {service} {{\n    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({initial})\n    fn load(order: std.sync.Ordering) -> u64 {{ state.load(order) }}\n    fn store(value: u64, order: std.sync.Ordering) {{ state.store(value, order) }}\n    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool) {{\n        state.compare_exchange(expected, desired, ok, fail_order)\n    }}\n}}",
                self.tcx.def_path_str(key)
            ));
        self.effects.needs.insert(service.clone());
        if operation == "compare_exchange" {
            self.std_results.insert(site);
        }
        let code = match (operation, operands) {
            ("load", [order]) => format!("{service}.load({})", self.expr(order)?),
            ("store", [value, order]) => format!(
                "{service}.store({}, {})",
                self.expr(value)?,
                self.expr(order)?
            ),
            ("compare_exchange", [expected, desired, ok, fail_order]) => {
                let suffix = expected.hir_id.local_id.as_u32();
                let pair = self.unique_local(format!("baAtomicCas{suffix}"));
                block(&[
                    format!(
                        "let {pair}: (u64, bool) = {service}.compare_exchange({}, {}, {}, {})",
                        self.expr(expected)?,
                        self.expr(desired)?,
                        self.expr(ok)?,
                        self.expr(fail_order)?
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

fn foreign_spin_hint(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if !tcx.is_foreign_item(id) {
        return false;
    }
    let attrs = tcx.codegen_fn_attrs(id);
    let symbol = attrs.symbol_name.unwrap_or_else(|| tcx.item_name(id));
    if !matches!(
        symbol.as_str(),
        "llvm.x86.sse2.pause" | "llvm.aarch64.isb"
    ) {
        return false;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    sig.abi() == rustc_abi::ExternAbi::LlvmIntrinsic
        && sig.inputs().is_empty()
        && sig.output().is_unit()
        && !sig.c_variadic()
}

fn mir_spin_block<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx rustc_middle::mir::Body<'tcx>,
    at: rustc_middle::mir::BasicBlock,
    depth: usize,
    path: &mut HashSet<rustc_middle::mir::BasicBlock>,
    found: &mut bool,
) -> bool {
    if !path.insert(at) {
        return false;
    }
    let data = &body[at];
    // No assignments, storage annotations, drops or deinitialization may be
    // present: the only admissible effect in the whole chain is the hint.
    if !data.statements.is_empty() {
        path.remove(&at);
        return false;
    }
    let ok = match &data.terminator().kind {
        rustc_middle::mir::TerminatorKind::Return => true,
        rustc_middle::mir::TerminatorKind::Goto { target } => {
            mir_spin_block(tcx, body, *target, depth, path, found)
        }
        rustc_middle::mir::TerminatorKind::Call {
            func,
            args,
            target: Some(target),
            ..
        } if args.is_empty() => {
            let func_ty = func.ty(&body.local_decls, tcx);
            let valid = if let ty::FnDef(callee, _) = *func_ty.kind() {
                if foreign_spin_hint(tcx, callee) {
                    *found = true;
                    true
                } else {
                    depth > 0 && mir_spin_hint_function_seen(tcx, callee, depth - 1, found)
                }
            } else {
                false
            };
            valid && mir_spin_block(tcx, body, *target, depth, path, found)
        }
        _ => false,
    };
    path.remove(&at);
    ok
}

fn mir_spin_hint_function_seen(
    tcx: TyCtxt<'_>,
    id: DefId,
    depth: usize,
    found: &mut bool,
) -> bool {
    if depth == 0 || !tcx.is_mir_available(id) || tcx.is_foreign_item(id) {
        return false;
    }
    if tcx.generics_of(id).count() != 0 {
        return false;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    if sig.safety().is_unsafe()
        || sig.c_variadic()
        || !sig.inputs().is_empty()
        || !sig.output().is_unit()
    {
        return false;
    }
    let body = tcx.optimized_mir(id);
    if body.arg_count != 0 || !body.return_ty().is_unit() {
        return false;
    }
    mir_spin_block(
        tcx,
        body,
        rustc_middle::mir::START_BLOCK,
        depth,
        &mut HashSet::new(),
        found,
    )
}

fn mir_spin_hint_function(tcx: TyCtxt<'_>, id: DefId, depth: usize) -> bool {
    let mut found = false;
    mir_spin_hint_function_seen(tcx, id, depth, &mut found) && found
}


impl<'tcx> Lower<'_, 'tcx> {
    // rustc's own backends classify these LLVM symbols as spin-loop hints
    // (the Cranelift backend emits no instruction). Keep the hint observable
    // to the integration host instead of deleting it, while rejecting every
    // other LLVM intrinsic.
    pub(super) fn spin_hint_call(
        &mut self,
        id: DefId,
        operands: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !operands.is_empty() || !self.tcx.is_foreign_item(id) {
            return Ok(None);
        }
        if !foreign_spin_hint(self.tcx, id) {
            return Ok(None);
        }
        let sig = self.tcx.fn_sig(id).instantiate_identity().skip_binder();
        if sig.abi() != rustc_abi::ExternAbi::LlvmIntrinsic
            || !sig.inputs().is_empty()
            || !sig.output().is_unit()
            || sig.c_variadic()
        {
            return Err("spin hint signature".into());
        }
        let service = "BaAtomicHint";
        self.program.types.witness_declarations.borrow_mut()
            .entry(service.into())
            .or_insert_with(|| {
                "// Host spin-loop or processor-relaxation hint\npub service BaAtomicHint {\n    fn spin_loop();\n}"
                    .into()
            });
        self.effects.needs.insert(service.into());
        Ok(Some("BaAtomicHint.spin_loop()".into()))
    }

    pub(super) fn spin_hint_function(&mut self, id: DefId, operands: &'tcx [Expr<'tcx>]) -> bool {
        if !operands.is_empty() || !mir_spin_hint_function(self.tcx, id, 8) {
            return false;
        }
        let service = "BaAtomicHint";
        self.program.types.witness_declarations.borrow_mut()
            .entry(service.into())
            .or_insert_with(|| {
                "// Host spin-loop or processor-relaxation hint\npub service BaAtomicHint {\n    fn spin_loop();\n}"
                    .into()
            });
        self.effects.needs.insert(service.into());
        true
    }
}
