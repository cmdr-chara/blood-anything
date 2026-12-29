//! A Vec<HashSet<K>> from Rust carries the exact visit sequence of each
//! input set. Only mutations with a known order transition are allowed. Prove
//! every use before lowering, including uses in nested closures.
use super::*;
use hir::intravisit::Visitor;

struct Uses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    params: &'tcx [hir::Param<'tcx>],
    sources: Vec<(&'tcx Expr<'tcx>, Ty<'tcx>)>,
    allowed: HashSet<hir::HirId>,
    reads: HashSet<hir::HirId>,
    valid: bool,
}

impl<'tcx> Uses<'_, '_, 'tcx> {
    // A generic record could store the very same Rust field via an
    // abstract Vec<T>, whose declaration would have a different ABI.
    fn concrete_record(ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(def, args)
            if def.is_struct() && def.did().is_local() && args.types().next().is_none())
    }

    fn source(&mut self, rows: &'tcx Expr<'tcx>) -> Option<Ty<'tcx>> {
        let lower = self.lower;
        let check = &lower.check;
        let ty = check.expr_ty(rows);
        let key = lower.program.types.visit_key(ty.peel_refs())?;
        if check.raw.expr_ty(rows).has_non_region_param() {
            return None;
        }
        let root = match rows.kind {
            E::Path(_) if !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) => rows,
            E::Field(base, _)
                if check.expr_ty_adjusted(base) == check.expr_ty(base).peel_refs()
                    && Self::concrete_record(check.expr_ty_adjusted(base)) =>
            {
                base
            }
            _ => return None,
        };
        let id = lower.expr_local(root)?;
        if !lower.fixed_local(root) || !self.params.iter().any(|param| param.pat.hir_id == id) {
            return None;
        }
        self.allowed.insert(rows.hir_id);
        self.sources.push((rows, key));
        Some(key)
    }

    fn row(&mut self, receiver: &'tcx Expr<'tcx>) -> Option<Ty<'tcx>> {
        let E::Index(rows, index, _) = receiver.kind else {
            return None;
        };
        if !self.lower.builtin_index(rows, index) {
            return None;
        }
        let key = self.source(rows)?;
        self.reads.insert(receiver.hir_id);
        Some(key)
    }

    // In the audited std build (rustc 21b707e3f, hashbrown 0.17.1)
    // Set::remove -> Map::remove_entry -> RawTable::remove marks the
    // selected control byte EMPTY or DELETED. RawTableInner::erase
    // neither relocates buckets nor changes the remaining FULL bits.
    // RawIterRange::next_impl scans those bits in the same order, so
    // filtering this one key from the supplied trace is exact. This
    // is an implementation property, not a Rust API guarantee. The
    // strict crate version includes the transitive dependency hashes.
    fn ordered_remove(
        &mut self,
        call: &Expr<'tcx>,
        row: &'tcx Expr<'tcx>,
        arg: &'tcx Expr<'tcx>,
    ) -> bool {
        let lower = self.lower;
        let check = &lower.check;
        let Some(method) = check.type_dependent_def_id(call.hir_id) else {
            return false;
        };
        let E::Index(rows, index, _) = row.kind else {
            return false;
        };
        let E::Field(base, _) = rows.kind else {
            return false;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, key) = arg.kind else {
            return false;
        };
        const AUDITED_STD: u128 = 0x93b6_6ee4_97ec_de7f_ba7e_1a99_f6bd_49f8;
        if lower.tcx.crate_hash(method.krate).as_u128() != AUDITED_STD
            || !lower.mutable_parameter_root(base)
            || !lower.fixed_local(index)
            || !lower.fixed_local(key)
            || !check.expr_adjustments(key).is_empty()
            || !crate::program::builtin_reborrow(check.expr_adjustments(arg))
        {
            return false;
        }
        self.row(row).is_some_and(|item| {
            check.expr_ty(key) == item && check.node_args(call.hir_id).types().last() == Some(item)
        })
    }

    fn allow_operations(&mut self, e: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        let check = &lower.check;
        match e.kind {
            // A copied integer cannot expose the address or lifetime of
            // the original key. Keep borrowed iteration unsupported.
            E::Match(head, [outer], MatchSource::ForLoopDesugar)
                if let E::Call(_, [iter]) = head.kind
                    && let E::MethodCall(_, receiver, [], _) = iter.kind
                    && lower.inherent_std_call(iter, "iter")
                    && let E::Loop(block, _, hir::LoopSource::ForLoop, _) = outer.body.kind
                    && let Ok((_, some)) = Lower::for_loop_step(block)
                    && let PatKind::Struct(_, [field], _) = some.pat.kind
                    && let PatKind::Ref(binding, ..) = field.pat.kind
                    && matches!(
                        binding.kind,
                        PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                    ) =>
            {
                self.row(receiver);
            }
            E::MethodCall(_, receiver, [arg], _)
                if lower.inherent_std_call(e, "remove")
                    && let E::Index(rows, _, _) = receiver.kind
                    && lower
                        .program
                        .types
                        .visit_key(check.expr_ty(rows).peel_refs())
                        .is_some() =>
            {
                self.valid = self.ordered_remove(e, receiver, arg);
            }
            E::MethodCall(_, receiver, [key], _)
                if lower.inherent_std_call(e, "contains")
                    && let Some(item) = self.row(receiver) =>
            {
                self.valid &= check.expr_ty(key).peel_refs() == item
                    && check.expr_ty_adjusted(key) == check.expr_ty(key)
                    && check.node_args(e.hir_id).types().last() == Some(item);
            }
            E::MethodCall(_, receiver, [], _)
                if check
                    .type_dependent_def_id(e.hir_id)
                    .is_some_and(|id| lower.inherent_vec_method(id, &["len", "is_empty"])) =>
            {
                self.source(receiver);
            }
            E::Call(fun, args)
                if let ty::FnDef(id, _) = *check.expr_ty(fun).kind()
                    && id.is_local()
                    && matches!(
                        lower.tcx.def_kind(id),
                        hir::def::DefKind::Fn | hir::def::DefKind::AssocFn
                    ) =>
            {
                let sig = lower
                    .tcx
                    .fn_sig(id)
                    .instantiate_identity()
                    .skip_normalization()
                    .skip_binder();
                for (arg, input) in args.iter().zip(sig.inputs()) {
                    // Require the declared parameter to use this same
                    // representation even in the unspecialized body.
                    if check.expr_ty(arg).peel_refs() != input.peel_refs()
                        || check.expr_ty_adjusted(arg).peel_refs() != input.peel_refs()
                        || matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                    {
                        continue;
                    }
                    if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, rows) = arg.kind {
                        if self.source(rows).is_some() {
                            self.allowed.insert(arg.hir_id);
                        }
                    } else {
                        self.source(arg);
                    }
                }
            }
            E::Struct(_, fields, hir::StructTailExpr::None)
                if Self::concrete_record(check.expr_ty(e)) =>
            {
                // Move a supplied vector unchanged into its destination.
                for field in fields {
                    if !check.expr_ty(field.expr).is_ref() && matches!(field.expr.kind, E::Path(_))
                    {
                        self.source(field.expr);
                    }
                }
            }
            _ => (),
        }
    }
}

impl<'tcx> Visitor<'tcx> for Uses<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if !self.valid {
            return;
        }
        self.allow_operations(e);
        let ty = self.lower.check.expr_ty(e).peel_refs();
        if self.lower.program.types.visit_key(ty).is_some() && !self.allowed.contains(&e.hir_id) {
            self.valid = false;
        }
        if let E::Closure(c) = e.kind {
            let params = std::mem::take(&mut self.params);
            self.visit_body(self.lower.tcx.hir_body(c.body));
            self.params = params;
        }
        intravisit::walk_expr(self, e)
    }

    fn visit_pat(&mut self, p: &'tcx Pat<'tcx>) {
        let ty = self.lower.check.pat_ty(p).peel_refs();
        if self.lower.program.types.visit_key(ty).is_some() {
            self.valid &= self.params.iter().any(|param| param.pat.hir_id == p.hir_id)
                && matches!(p.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None));
        }
        intravisit::walk_pat(self, p)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn remove_visit_key(
        &mut self,
        row: &'tcx Expr<'tcx>,
        arg: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Index(rows, index, _) = row.kind else {
            return Err("set removal row".into());
        };
        let E::AddrOf(_, _, key) = arg.kind else {
            return Err("set removal key".into());
        };
        let root = self.place_root(rows).ok_or("set removal owner")?;
        let param = *self.origins.get(&root).ok_or("set removal origin")?;
        self.effects.mutable.insert(param);
        let table = self.expr(rows)?;
        let at = self.expr(index)?;
        let target = self.expr(key)?;
        let item = self.unique_local("baVisitItem".into());
        let kept = self.unique_local("baRemaining".into());
        let found = self.unique_local("baRemoved".into());
        let ty = self.ty(self.check.expr_ty(key))?;
        let visit = self
            .program
            .types
            .visit_set
            .as_deref()
            .ok_or("set visit type")?;
        Ok(block(&[
            format!("let {found} = false"),
            format!("let {kept} = Vec.new<{ty}>()"),
            format!(
                "for {item} in {table}[{at}].order {{ if {item} == {target} {{ {found} = true }} else {{ {kept}.push({item}) }} }}"
            ),
            format!("{table}[{at}] = {visit}<{ty}> {{ order: move {kept} }}"),
            found,
        ]))
    }

    pub(crate) fn uses_set_visits(&self) -> bool {
        !self.visit_reads.is_empty()
    }

    pub(crate) fn prepare_set_visits(&mut self, body: &'tcx hir::Body<'tcx>) -> Result<(), String> {
        if self.program.types.visit_set.is_none() {
            return Ok(());
        }
        let mut scan = Uses {
            lower: self,
            params: body.params,
            sources: Vec::new(),
            allowed: HashSet::new(),
            reads: HashSet::new(),
            valid: true,
        };
        scan.visit_body(body);
        if !scan.valid {
            return Err("unproven hash set visit order".into());
        }
        let sources = scan.sources;
        self.visit_reads = scan.reads;
        // Duplicate items cannot occur in a Rust HashSet. Check the domain
        // without using iteration over the scratch membership set.
        let mut validated = HashSet::new();
        for (source, key) in sources {
            let rows = self.expr(source)?;
            if !validated.insert(rows.clone()) {
                continue;
            }
            let row = self.unique_local("baRow".into());
            let seen = self.unique_local("baSeen".into());
            let item = self.unique_local("baKey".into());
            let ty = self.ty(key)?;
            self.prologues.push(format!(
                "for {row} in {rows} {{
    let {seen} = Set.new<{ty}>()
    for {item} in {row}.order {{
        assert !{seen}.contains({item})
        {seen}.insert({item})
    }}
}}"
            ));
        }
        Ok(())
    }
}
