//! Replay visits by index, keeping generic keys and vector values borrowed
//! from the actual container. Never clone a key to materialize the order.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn shared_generic_table(
        &mut self,
        source: &'tcx Expr<'tcx>,
        head: hir::HirId,
        pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let ty::Ref(_, map, hir::Mutability::Not) = *self.check.expr_ty(source).kind() else {
            return Ok(None);
        };
        let ty::Adt(_, args) = *map.kind() else {
            return Ok(None);
        };
        if !self.program.types.hash_map(map)
            || !self.fixed_local(source)
            || !matches!(args.type_at(0).kind(), ty::Param(_))
            || self.program.types.vec_element(args.type_at(1)) != Some(args.type_at(0))
        {
            return Ok(None);
        }
        let Some(id) = self.expr_local(source) else {
            return Ok(None);
        };
        let function = self.tcx.hir_body_owned_by(self.id.expect_local());
        let PatKind::Tuple([key, value], dots) = pat.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = key.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = value.kind else {
            return Ok(None);
        };
        if dots.as_opt_usize().is_some()
            || !function.params.iter().any(|p| p.pat.hir_id == id)
            || !self.shared_hash_uses(body, args.type_at(0), Some(key), value)
            || !self.check.expr_adjustments(source).is_empty()
        {
            return Ok(None);
        }
        self.require_hash_bounds(args.type_at(0))?;
        let base = self.expr(source)?;
        let order = if let Some(order) = self.hash_orders.get(&id) {
            order.clone()
        } else {
            let mut lines = Vec::new();
            let order = self.hash_visit_order(&base, &mut lines);
            self.prologues.extend(lines);
            self.hash_orders.insert(id, order.clone());
            order
        };
        let at = self.unique_local("baVisit".into());
        self.bindings
            .insert(key, format!("{base}.keys_view()[{at}]"));
        self.bindings
            .insert(value, format!("{base}.values_view()[{at}]"));
        let body = self.loop_body(head, false, body)?;
        Ok(Some(format!("for {at} in {order} {body}")))
    }

    pub(super) fn local_generic_set(&self, receiver: &Expr<'tcx>) -> bool {
        let ty = self.check.expr_ty(receiver);
        self.program.types.hash_set(ty)
            && matches!(ty.kind(), ty::Adt(_, args) if matches!(args.type_at(0).kind(), ty::Param(_)))
            && self
                .expr_local(receiver)
                .is_some_and(|id| self.fresh_hash_set(id))
    }

    pub(super) fn generic_set_visit(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        item: &mut String,
    ) -> Result<(String, bool), String> {
        let base = self.expr(receiver)?;
        let order = self.hash_visit_order(&base, setup);
        *item = format!("{base}.items_view()[{item}]");
        Ok((order, false))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn generic_hash_index(
        &mut self,
        e: &'tcx Expr<'tcx>,
        map: &'tcx Expr<'tcx>,
        key: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let table = self.check.expr_ty(map).peel_refs();
        let ty::Adt(_, args) = *table.kind() else {
            return Ok(None);
        };
        let stored = args.type_at(0);
        if !self.program.types.hash_map(table)
            || !matches!(stored.kind(), ty::Param(_))
            || !matches!(self.check.expr_ty(key).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == stored)
            || self.check.expr_ty_adjusted(key) != self.check.expr_ty(key)
            || !self
                .check
                .type_dependent_def_id(e.hir_id)
                .is_some_and(|id| {
                    self.tcx.trait_of_assoc(id) == self.tcx.lang_items().index_trait()
                })
            || self.expr_local(map).is_none()
            || !self.fixed_local(key)
            || !(args.type_at(1).is_usize() || args.type_at(1).is_floating_point())
        {
            return Ok(None);
        }
        self.require_hash_bounds(stored)?;
        let base = self.expr(map)?;
        let key = self.expr(key)?;
        Ok(Some(self.unwrap_option(
            args.type_at(1),
            &format!("{base}.lookup({key})"),
        )?))
    }

    pub(super) fn generic_hash_bucket(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, map, [key], _) = local.init.kind else {
            return Ok(None);
        };
        let table = self.check.expr_ty(map).peel_refs();
        let ty::Adt(_, args) = *table.kind() else {
            return Ok(None);
        };
        if !self.program.types.hash_map(table)
            || !matches!(args.type_at(0).kind(), ty::Param(_))
            || self.program.types.vec_element(args.type_at(1)) != Some(args.type_at(0))
            || self.check.node_args(local.init.hir_id).types().last() != Some(args.type_at(0))
            || self.check.expr_ty(map).is_ref() && !self.fixed_local(map)
            || self.expr_local(map).is_none()
            || !self.fixed_local(key)
            || !matches!(self.check.expr_ty(key).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == args.type_at(0))
        {
            return Ok(None);
        }
        let Some(binding) = self.some_binding(local.pat) else {
            return Ok(None);
        };
        self.require_hash_bounds(args.type_at(0))?;
        let key = self.expr(key)?;
        let index = self.unique_local("baBucketIndex".into());
        if self.inherent_std_call(local.init, "get") {
            if !self.shared_hash_uses(yes, args.type_at(0), None, binding) {
                return Err("unsupported shared map value".into());
            }
            let base = self.expr(map)?;
            self.bindings
                .insert(binding, format!("{base}.values_view()[{index}]"));
            let body = self.expr(yes)?;
            return Ok(Some(format!(
                "match {base}.index_of_opt({key}) {{ .Some({index}) => {body}, .None => () }}"
            )));
        }
        if !self.inherent_std_call(local.init, "get_mut") {
            return Ok(None);
        }
        let Some(push) = shared_write::single(yes) else {
            return Ok(None);
        };
        let E::MethodCall(_, row, [item], _) = push.kind else {
            return Ok(None);
        };
        if self.expr_local(row) != Some(binding)
            || !self
                .check
                .type_dependent_def_id(push.hir_id)
                .is_some_and(|id| self.inherent_vec_method(id, &["push"]))
            || !self.generic_clone(item, args.type_at(0))
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let Some(base) = self.exclusive_place(map, &mut lines)? else {
            return Ok(None);
        };
        let values = self.unique_local("baBuckets".into());
        let bucket = self.unique_local("baBucket".into());
        // Clone only on a hit, before temporarily moving the row out of
        // its slot. A failure during Clone leaves the original row intact.
        let operand = self.unique_local("baElement".into());
        let body = block(&[
            format!("let {operand} = {}", self.value(item)?),
            format!("let {values} = {base}.values_view_mut()"),
            format!(
                "let {bucket} = std.mem.replace(mut {values}[{index}], Vec.new<{}>())",
                self.ty(args.type_at(0))?
            ),
            format!("{bucket}.push(move {operand})"),
            format!("{values}[{index}] = move {bucket}"),
        ]);
        lines.push(format!(
            "match {base}.index_of_opt({key}) {{ .Some({index}) => {body}, .None => () }}"
        ));
        Ok(Some(block(&lines)))
    }

    // A nonescaping HashSet<&T> used only for the first operation of each
    // iteration can test membership in the visited prefix instead. No extra
    // Clone (or Copy bound) is needed and the row remains shared throughout.
    pub(super) fn borrowed_set_local(
        &mut self,
        body: &'tcx hir::Block<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Result<Option<String>, String> {
        let PatKind::Binding(hir::BindingMode::MUT, id, _, None) = local.pat.kind else {
            return Ok(None);
        };
        let ty = self.check.pat_ty(local.pat);
        let ty::Adt(_, args) = *ty.kind() else {
            return Ok(None);
        };
        if !self.program.types.hash_set(ty) {
            return Ok(None);
        }
        let ty::Ref(_, key, hir::Mutability::Not) = *args.type_at(0).kind() else {
            return Ok(None);
        };
        if !matches!(key.kind(), ty::Param(_))
            || !self.single_local_use(body, id)
            || !self.fresh_hash_set(id)
        {
            return Ok(None);
        }
        for stmt in body.stmts {
            let (StmtKind::Expr(expr) | StmtKind::Semi(expr)) = stmt.kind else {
                continue;
            };
            let E::Match(head, [outer], MatchSource::ForLoopDesugar) =
                crate::program::strip_trivial_hir(expr).kind
            else {
                continue;
            };
            let E::Call(_, [row]) = head.kind else {
                continue;
            };
            let E::Loop(b, None, LoopSource::ForLoop, _) = outer.body.kind else {
                continue;
            };
            let (_, some) = Self::for_loop_step(b)?;
            let PatKind::Struct(_, [pattern], _) = some.pat.kind else {
                continue;
            };
            let PatKind::Binding(hir::BindingMode::NONE, item, _, None) = pattern.pat.kind else {
                continue;
            };
            let E::Block(loop_body, None) = some.body.kind else {
                continue;
            };
            let first = match loop_body.stmts.first().map(|stmt| stmt.kind) {
                Some(StmtKind::Expr(first) | StmtKind::Semi(first)) => first,
                None if let Some(first) = loop_body.expr => first,
                _ => continue,
            };
            let E::If(cond, _, _) = crate::program::strip_trivial_hir(first).kind else {
                continue;
            };
            let E::MethodCall(_, set, [arg], _) = cond.kind else {
                continue;
            };
            if !self.inherent_std_call(cond, "insert")
                || self.expr_local(set) != Some(id)
                || self.expr_local(arg) != Some(item)
                || self.check.expr_ty(arg).peel_refs() != key
                || !self.fixed_local(row)
                || !matches!(self.check.expr_ty(row).kind(), ty::Ref(_, v, hir::Mutability::Not)
                    if self.program.types.vec_element(*v) == Some(key))
            {
                continue;
            }
            self.require_hash_bounds(key)?;
            let source = self.expr(row)?;
            let at = self.unique_local("baVisitCount".into());
            let prior = self.unique_local("baPrior".into());
            let fresh = self.unique_local("baFresh".into());
            let test = block(&[
                format!("let {fresh} = true"),
                format!(
                    "for {prior} in 0u64..{at} {{ if {source}[{prior}] == {source}[{at}] {{ {fresh} = false; break }} }}"
                ),
                format!("{at} += 1"),
                fresh,
            ]);
            self.expr_substitutions.insert(cond.hir_id, test);
            return Ok(Some(format!("let {at}: u64 = 0")));
        }
        Ok(None)
    }

    // Bind the two references of a HashMap iterator separately. Constructing
    // an owned pair just to discard the key in filter would require Copy.
    pub(super) fn filtered_key_collect(
        &mut self,
        mapped: &'tcx Expr<'tcx>,
        out: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, filter, [mapper], _) = mapped.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, iter, [predicate], _) = filter.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, map, [], _) = iter.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(map);
        let ty::Adt(_, args) = *ty.kind() else {
            return Ok(None);
        };
        if !self.program.types.hash_map(ty)
            || !matches!(args.type_at(0).kind(), ty::Param(_))
            || !args.type_at(1).is_usize()
            || self.program.types.vec_element(out) != Some(args.type_at(0))
            || !self.iterator_method(mapped, "map")
            || !self.iterator_method(filter, "filter")
            || !self.inherent_std_call(iter, "iter")
            || !self
                .expr_local(map)
                .is_some_and(|id| matches!(self.tcx.parent_hir_node(id), hir::Node::LetStmt(_)))
        {
            return Ok(None);
        }
        let (E::Closure(pred), E::Closure(project)) = (predicate.kind, mapper.kind) else {
            return Ok(None);
        };
        let [first] = self.tcx.hir_body(pred.body).params else {
            return Ok(None);
        };
        let [last] = self.tcx.hir_body(project.body).params else {
            return Ok(None);
        };
        let PatKind::Tuple([unused_key, value], _) = first.pat.kind else {
            return Ok(None);
        };
        let PatKind::Tuple([key, unused_value], _) = last.pat.kind else {
            return Ok(None);
        };
        if !matches!(unused_key.kind, PatKind::Wild)
            || !matches!(unused_value.kind, PatKind::Wild)
            || !matches!(
                key.kind,
                PatKind::Binding(hir::BindingMode::NONE, _, _, None)
            )
            || !matches!(value.kind, PatKind::Ref(binding, ..) if matches!(binding.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)))
        {
            return Ok(None);
        }
        self.require_hash_bounds(args.type_at(0))?;
        let base = self.expr(map)?;
        let mut lines = Vec::new();
        let order = self.hash_visit_order(&base, &mut lines);
        let at = self.unique_local("baVisitKey".into());
        let keys = self.unique_local("baSelectedKeys".into());
        let valid = self.inline_iterator_closure(
            pred,
            [(value, format!("{base}.values_view()[{at}]").as_str())],
            &mut lines,
        )?;
        let item = self.inline_iterator_closure(
            project,
            [(key, format!("{base}.keys_view()[{at}]").as_str())],
            &mut lines,
        )?;
        lines.push(format!("let {keys}: {} = []", self.ty(out)?));
        lines.push(format!(
            "for {at} in {order} {{ if {valid} {{ {keys}.push({item}) }} }}"
        ));
        lines.push(keys);
        Ok(Some(block(&lines)))
    }

    // HashMap::insert replaces only the value when a key compares equal.
    // Here the old scalar is discarded and has no observable drop.
    pub(super) fn discarded_hash_update(
        &mut self,
        call: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, map, [key, value], _) = call.kind else {
            return Ok(None);
        };
        let table = self.check.expr_ty(map);
        let ty::Adt(_, args) = *table.kind() else {
            return Ok(None);
        };
        if !self.program.types.hash_map(table)
            || !matches!(args.type_at(0).kind(), ty::Param(_))
            || !args.type_at(1).is_usize()
            || !self.inherent_std_call(call, "insert")
            || self.expr_local(map).is_none()
        {
            return Ok(None);
        }
        self.require_hash_bounds(args.type_at(0))?;
        let mut lines = Vec::new();
        let Some(base) = self.exclusive_place(map, &mut lines)? else {
            return Ok(None);
        };
        let k = self.unique_local("baKey".into());
        let v = self.unique_local("baValue".into());
        lines.push(format!(
            "let {k}: {} = {}",
            self.ty(args.type_at(0))?,
            self.direct_value(key)?
        ));
        lines.push(format!("let {v}: u64 = {}", self.direct_value(value)?));
        lines.push(format!("{base}.insert(move {k}, {v})"));
        Ok(Some(block(&lines)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Let Rust determine which Clone method to call. The storage projection
    // stays a borrow, only the return value of Clone becomes owned.
    fn generic_clone(&self, call: &Expr<'tcx>, key: Ty<'tcx>) -> bool {
        matches!(call.kind, E::MethodCall(_, source, [], _) if self.fixed_local(source)
            && matches!(self.check.expr_ty(source).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == key))
            && self.check.type_dependent_def_id(call.hir_id) == self.tcx.lang_items().clone_fn()
            && self.check.expr_ty(call) == key
    }

    fn shared_hash_uses(
        &self,
        body: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        k: Option<hir::HirId>,
        v: hir::HirId,
    ) -> bool {
        use hir::intravisit::Visitor;
        struct Uses<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: Ty<'tcx>,
            k: Option<hir::HirId>,
            v: hir::HirId,
            valid: bool,
        }
        impl<'tcx> Visitor<'tcx> for Uses<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if !self.valid {
                    return;
                }
                if let E::Closure(closure) = e.kind {
                    self.visit_body(self.lower.tcx.hir_body(closure.body));
                } else if let Some(id) = self.lower.expr_local(e)
                    && (Some(id) == self.k || id == self.v)
                {
                    let tcx = self.lower.tcx;
                    self.valid = matches!(tcx.parent_hir_node(e.hir_id), hir::Node::Expr(parent)
                    if if Some(id) == self.k {
                        self.lower.generic_clone(parent, self.key)
                    } else {
                        matches!(parent.kind, E::Call(_, [arg]) if arg.hir_id == e.hir_id)
                            && matches!(tcx.parent_hir_node(parent.hir_id),
                                hir::Node::Expr(m) if matches!(m.kind, E::Match(_, _, MatchSource::ForLoopDesugar)))
                    });
                } else {
                    hir::intravisit::walk_expr(self, e);
                }
            }
        }
        let mut uses = Uses {
            lower: self,
            key,
            k,
            v,
            valid: true,
        };
        uses.visit_expr(body);
        uses.valid
    }

    fn fresh_hash_set(&self, id: hir::HirId) -> bool {
        let hir::Node::LetStmt(binding) = self.tcx.parent_hir_node(id) else {
            return false;
        };
        let Some(init) = binding.init else {
            return false;
        };
        let E::Call(fun, []) = init.kind else {
            return false;
        };
        let ty::FnDef(method, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        binding.els.is_none()
            && matches!(fun.kind, E::Path(_))
            && self.program.types.hash_set(self.check.expr_ty(init))
            && self.tcx.crate_name(method.krate).as_str() == "std"
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.item_name(method).as_str() == "new"
    }

    pub(super) fn generic_hash_pairs(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        value: Ty<'tcx>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, iter, [mapper], _) = recv.kind else {
            return Ok(false);
        };
        let E::MethodCall(_, set, [], _) = iter.kind else {
            return Ok(false);
        };
        if !matches!(key.kind(), ty::Param(_))
            || !(value.is_numeric() && !wide_int(value)
                || self.program.types.vec_element(value) == Some(key))
            || !self.iterator_method(recv, "map")
            || !self.inherent_std_call(iter, "iter")
            || !self.local_generic_set(set)
            || !matches!(mapper.kind, E::Closure(_))
        {
            return Ok(false);
        }
        self.require_hash_bounds(key)?;
        Ok(true)
    }
}
