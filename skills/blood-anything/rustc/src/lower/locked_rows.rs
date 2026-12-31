//! A shared iteration over a static RwLock<Vec<...>>. The provider owns
//! the read guard. Only the data crosses the boundary, in insertion order.
//! The loop, its predicates and each early return remain in Blood.
use super::*;
use crate::program::builtin_reborrow;
use hir::intravisit::Visitor;

impl<'tcx> Lower<'_, 'tcx> {
    // Check the direct static and the immediate RwLock guard. The caller
    // must prove any adjustments on the unwrapped guard.
    pub(super) fn static_lock_payload(
        &self,
        init: &'tcx Expr<'tcx>,
        access: &str,
    ) -> Option<(DefId, Ty<'tcx>)> {
        let tcx = self.tcx;
        let E::MethodCall(_, read, [], _) = init.kind else {
            return None;
        };
        let E::MethodCall(_, lock, [], _) = read.kind else {
            return None;
        };
        let E::Path(ref path) = lock.kind else {
            return None;
        };
        let Res::Def(DefKind::Static { .. }, id) = self.check.qpath_res(path, lock.hir_id) else {
            return None;
        };
        let declared = tcx.type_of(id).instantiate_identity().skip_normalization();
        let ty::Adt(def, args) = *declared.kind() else {
            return None;
        };
        let unwrap = self.check.type_dependent_def_id(init.hir_id)?;
        if !id.is_local()
            || tcx.is_foreign_item(id)
            || tcx.is_mutable_static(id)
            || tcx.is_thread_local_static(id)
            || def.did().is_local()
            || tcx.crate_name(def.did().krate).as_str() != "std"
            || tcx.def_path_str(def.did()) != "std::sync::RwLock"
            || !self.inherent_std_call(read, access)
            || !builtin_reborrow(self.check.expr_adjustments(lock))
            || !self.check.expr_adjustments(read).is_empty()
            || tcx.trait_of_assoc(unwrap).is_some()
            || tcx.item_name(unwrap).as_str() != "unwrap"
            || result_parts(tcx, self.check.expr_ty(read))?.0 != self.check.expr_ty(init)
        {
            return None;
        }
        Some((id, args.type_at(0)))
    }

    fn locked_vec(&self, init: &'tcx Expr<'tcx>) -> Option<(DefId, Ty<'tcx>)> {
        if !self.check.expr_adjustments(init).is_empty() {
            return None;
        }
        let (id, vec) = self.static_lock_payload(init, "read")?;
        let ty::Adt(_, params) = *vec.kind() else {
            return None;
        };
        self.program.types.vec_element(vec)?;
        self.program
            .types
            .global_allocator(params)
            .then_some((id, vec))
    }

    pub(super) fn locked_rows(
        &mut self,
        root: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let [first, second] = root.stmts else {
            return Ok(None);
        };
        let StmtKind::Let(local) = first.kind else {
            return Ok(None);
        };
        let Some(init) = local.init else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(None);
        };
        let Some((id, vec)) = self.locked_vec(init) else {
            return Ok(None);
        };
        let (StmtKind::Expr(stmt) | StmtKind::Semi(stmt)) = second.kind else {
            return Ok(None);
        };
        let Some(tail) = root.expr else {
            return Ok(None);
        };
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) =
            crate::program::strip_trivial_hir(stmt).kind
        else {
            return Ok(None);
        };
        let E::Call(_, [source]) = head.kind else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, target) = source.kind else {
            return Ok(None);
        };
        let E::Unary(UnOp::Deref, guard) = target.kind else {
            return Ok(None);
        };
        let E::Loop(block_, None, LoopSource::ForLoop, _) = outer.body.kind else {
            return Ok(None);
        };
        let (_, some) = Self::for_loop_step(block_)?;
        let PatKind::Struct(_, [field], _) = some.pat.kind else {
            return Ok(None);
        };
        let PatKind::Ref(tuple, ..) = field.pat.kind else {
            return Ok(None);
        };
        let PatKind::Tuple(pats, dots) = tuple.kind else {
            return Ok(None);
        };
        let Some(row) = self.program.types.vec_element(vec) else {
            return Ok(None);
        };
        let ty::Tuple(parts) = *row.kind() else {
            return Ok(None);
        };
        let mut extra = KeyUseScan {
            check: &self.check,
            key,
            found: false,
        };
        extra.visit_expr(some.body);
        extra.visit_expr(tail);
        if !matches!(self.tcx.hir_body_owned_by(self.id.expect_local()).value.kind,
                E::Block(b,None) if b.hir_id == root.hir_id)
            || local.els.is_some()
            || extra.found
            || self.expr_local(guard) != Some(key)
            || self.check.expr_ty(guard) != self.check.expr_ty(init)
            || self
                .tcx
                .erase_and_anonymize_regions(self.check.expr_ty(target))
                != self.tcx.erase_and_anonymize_regions(vec)
            || self
                .tcx
                .erase_and_anonymize_regions(self.check.pat_ty(tuple))
                != self.tcx.erase_and_anonymize_regions(row)
            || !self.check.expr_adjustments(source).is_empty()
            || !self.check.expr_adjustments(target).is_empty()
            || dots.as_opt_usize().is_some()
            || pats.len() < 2
            || pats.len() != parts.len()
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        let os_string = |ty: Ty<'tcx>| {
            ty.ty_adt_def()
                .is_some_and(|def| crate::types::is_encoded_os_string(tcx, def.did()))
        };
        if !self
            .program
            .types
            .option_payload(self.check.expr_ty(tail))
            .is_some_and(os_string)
        {
            return Ok(None);
        }
        let mut columns = Vec::new();
        let mut vars = Vec::new();
        for (pat, ty) in pats.iter().zip(parts.iter()) {
            let PatKind::Binding(mode, binding, _, None) = pat.kind else {
                return Ok(None);
            };
            if mode == hir::BindingMode::NONE
                && matches!(ty.kind(), ty::Ref(region, s, hir::Mutability::Not) if region.is_static()
                    && matches!(s.kind(), ty::Slice(u) if *u == tcx.types.u8))
            {
                columns.push("Vec<u8>".into());
            } else if mode == hir::BindingMode::REF && os_string(ty) {
                columns.push(self.ty(ty)?);
            } else {
                return Ok(None);
            }
            vars.push(binding);
        }
        let service = format!("BaLockedRows{}", id.index.as_u32());
        let ticket = self.unique_local("baGuard".into());
        let rows = self.unique_local("baRows".into());
        let item = self.unique_local("baRecord".into());
        for (index, binding) in vars.into_iter().enumerate() {
            self.bindings.insert(binding, format!("{item}.{index}"));
        }
        let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
        let tail = self.return_value(tail)?;
        let decl = format!(
            "pub service {service} {{
    // Read {}. Keep the guard until release. None means poisoned.
    // Copy bytes verbatim. Release outstanding guards on host unwind.
    fn read() -> Option<(u64, Vec<({})>)>;
    fn release(ticket: u64);
}}",
            tcx.def_path_str(id),
            columns.join(", ")
        );
        if self.unique_local(service.clone()) != service
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| decl.clone())
                != &decl
        {
            return Err("conflicting locked rows service".into());
        }
        self.effects.needs.insert(service.clone());
        Ok(Some(block(&[
            format!(
                "let ({ticket}, {rows}) = match move {service}.read() {{ .Some(pair) => move pair, .None => {{ assert false }} }}"
            ),
            format!("defer {{ {service}.release({ticket}) }}"),
            format!("for {item} in {rows} {body}"),
            tail,
        ])))
    }
}
