use super::*;

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // Keep an exact cursor over a fixed exclusive slice as its source and
    // width. Construct it at its let binding so a zero width still traps
    // before intervening statements or the adapter arguments are evaluated.
    pub(super) fn prepare_exact_chunks(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(init) = local.init else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let E::MethodCall(_, base, [width], _) = init.kind else {
            return Ok(false);
        };
        if local.els.is_some()
            || !self
                .check
                .type_dependent_def_id(init.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["chunks_exact_mut"]))
            || !self.fixed_local(base)
            || !matches!(self.check.expr_ty(base).kind(), ty::Ref(_, t, hir::Mutability::Mut) if t.is_slice())
        {
            return Ok(false);
        }
        struct Uses<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            loops: Vec<hir::HirId>,
            lengths: Vec<hir::HirId>,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Uses<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                let local = |v| self.lower.expr_local(v) == Some(self.key);
                let is_iter = |v, name| self.lower.iterator_method(v, name);
                if let E::MethodCall(_, owner, [], _) = e.kind
                    && local(owner)
                    && let Some(id) = self.lower.check.type_dependent_def_id(e.hir_id)
                    && self.lower.tcx.item_name(id).as_str() == "len"
                    && self.lower.tcx.trait_of_assoc(id).is_some_and(|tr| {
                        Some(tr) == crate::types::exact_size_iterator(self.lower.tcx)
                    })
                {
                    self.lengths.push(e.hir_id);
                }
                if let E::Match(head, _, MatchSource::ForLoopDesugar) = e.kind
                    && let E::Call(_, [source]) = head.kind
                {
                    let matched = match source.kind {
                        E::MethodCall(_, _, [cursor], _) if is_iter(source, "zip") => local(cursor),
                        E::MethodCall(_, take, [], _)
                            if is_iter(source, "enumerate")
                                && let E::MethodCall(_, skip, [_], _) = take.kind
                                && is_iter(take, "take")
                                && let E::MethodCall(_, cursor, [_], _) = skip.kind
                                && is_iter(skip, "skip") =>
                        {
                            local(cursor)
                        }
                        _ => false,
                    };
                    if matched {
                        self.loops.push(source.hir_id);
                    }
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut uses = Uses {
            lower: self,
            key,
            loops: Vec::new(),
            lengths: Vec::new(),
        };
        intravisit::walk_block(&mut uses, scope);
        let Uses { loops, lengths, .. } = uses;
        let [source] = loops.as_slice() else {
            return Ok(false);
        };
        if lengths.len() + 1 != self.local_use_count(scope, key) {
            return Ok(false);
        }
        let Some((chunk, total, _)) =
            self.mutable_chunk_setup(base, width, false, key.local_id.as_u32(), setup)?
        else {
            return Ok(false);
        };
        for site in lengths {
            self.expr_substitutions.insert(site, total.clone());
        }
        self.prepared_chunks.insert(*source, (chunk, total));
        Ok(true)
    }

    pub(super) fn prepared_chunk_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
        chunk: MutableSliceChunk,
        total: String,
    ) -> Code {
        let PatKind::Tuple([index, target], dots) = pattern.kind else {
            return Err("exact chunk tuple".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = target.kind else {
            return Err("exact chunk binding".into());
        };
        if dots.as_opt_usize().is_some() {
            return Err("exact chunk tuple".into());
        }
        let suffix = head.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baChunkAt{suffix}"));
        let binder = self.unique_local(format!("baChunkView{suffix}"));
        let mut setup = Vec::new();
        let mut steps = Vec::new();
        let (limit, ordinal, element) = match source.kind {
            E::MethodCall(_, range, [_], _)
                if self.iterator_method(source, "zip")
                    && matches!(self.check.expr_ty(range).kind(), ty::Adt(def, args)
                    if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                        && args.type_at(0) == self.tcx.types.u32)
                    && let Some((lo, hi, false)) = self.range_bounds(range, &mut setup)? =>
            {
                let length = format!("{hi}.saturating_sub({lo}).to_u64()");
                let limit = self.zip_length(source, &length, &total, None, &mut setup)?;
                (limit, at.clone(), format!("({lo} + {at}.to_u32())"))
            }
            E::MethodCall(_, take, [], _)
                if let E::MethodCall(_, skip, [take_count], _) = take.kind
                    && let E::MethodCall(_, _, [skip_count], _) = skip.kind =>
            {
                let skipped = self.unique_local(format!("baChunkSkip{suffix}"));
                let taken = self.unique_local(format!("baChunkTake{suffix}"));
                setup.push(format!("let {skipped}: u64 = {}", self.expr(skip_count)?));
                setup.push(format!("let {taken}: u64 = {}", self.expr(take_count)?));
                let length = format!("{total}.saturating_sub({skipped})");
                let limit = self.zip_length(source, &length, &taken, None, &mut setup)?;
                (limit, format!("{skipped} + {at}"), at.clone())
            }
            _ => return Err("unsupported exact chunk consumer".into()),
        };
        setup.push(format!("let {at}: u64 = 0"));
        steps.push(format!("let {}: u64 = {ordinal}", chunk.at));
        let current = self.unique_local(format!("baChunkOrdinal{suffix}"));
        steps.push(format!("let {current} = {element}"));
        steps.push(format!("{at} += 1"));
        self.bind_pattern(index, &current, &mut steps)?;
        self.mutable_chunk_view(&chunk, &binder, suffix, &mut steps);
        self.bindings.insert(key, binder);
        let result = self.labeled(head.hir_id, false, |this| this.expr(body));
        self.bindings.remove(&key);
        steps.push(result?);
        setup.push(format!("while {at} < {limit} {}", block(&steps)));
        Ok(block(&setup))
    }
}
