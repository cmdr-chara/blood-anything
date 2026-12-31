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
    // A snapshot stores values, so no reference into the host set may
    // escape. Require the very first adapter to copy the integer key.
    pub(super) fn copies_set_item(&self, iter: &Expr<'tcx>) -> bool {
        let hir::Node::Expr(parent) = self.tcx.parent_hir_node(iter.hir_id) else {
            return false;
        };
        let E::MethodCall(_, receiver, args, _) = parent.kind else { return false };
        if receiver.hir_id != iter.hir_id {
            return false;
        }
        if self.iterator_method(parent, "copied") && args.is_empty() {
            return true;
        }
        let [callback] = args else { return false };
        let E::Closure(closure) = callback.kind else { return false };
        let [param] = self.tcx.hir_body(closure.body).params else { return false };
        let PatKind::Ref(binding, ..) = param.pat.kind else { return false };
        self.iterator_method(parent, "map")
            && matches!(binding.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
    }

    pub(super) fn set_order(&mut self, recv: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let set = self.check.expr_ty(recv).peel_refs();
        if !self.program.types.hash_set(set) {
            return Ok(None);
        }
        let ty::Adt(_, args) = *set.kind() else { return Ok(None) };
        let key = args.type_at(0);
        if !key.is_integral() || wide_int(key) {
            return Ok(None);
        }
        self.hash_order(recv, key, "BaSetOrder", "items_view")
    }

    // Rust keys() yields a reference. Only substitute host-owned strings
    // when every use goes through String's own Clone implementation.
    pub(super) fn cloned_key_order(
        &mut self,
        source: &'tcx Expr<'tcx>,
        pat: &Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, recv, [], _) = source.kind else { return Ok(None) };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind else {
            return Ok(None);
        };
        let map = self.check.expr_ty(recv).peel_refs();
        if !self.inherent_std_call(source, "keys") || !self.program.types.hash_map(map) {
            return Ok(None);
        }
        let ty::Adt(_, args) = *map.kind() else { return Ok(None) };
        let text = args.type_at(0);
        if !text.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String)) {
            return Ok(None);
        }
        struct Clones<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            text: Ty<'tcx>,
            valid: bool,
            used: bool,
        }
        impl<'tcx> Visitor<'tcx> for Clones<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if matches!(e.kind, E::Closure(..)) {
                    self.valid = false;
                } else if self.lower.expr_local(e) == Some(self.key) {
                    self.used = true;
                    let tcx = self.lower.tcx;
                    let check = &self.lower.check;
                    self.valid &= matches!(tcx.parent_hir_node(e.hir_id),
                        hir::Node::Expr(parent)
                            if matches!(parent.kind, E::MethodCall(_, receiver, [], _) if receiver.hir_id == e.hir_id)
                            && check.expr_ty(parent) == self.text
                            && check.type_dependent_def_id(parent.hir_id).is_some_and(|id| tcx.lang_items().clone_fn() == Some(id)));
                } else {
                    intravisit::walk_expr(self, e);
                }
            }
        }
        let mut uses = Clones { lower: self, key, text, valid: true, used: false };
        uses.visit_expr(body);
        if !uses.used || !uses.valid {
            return Ok(None);
        }
        self.hash_order(recv, text, "BaMapOrder", "keys_view")
    }

    // A shared map yields references to both fields. Only allow the inverse
    // projection (v.as_str(), *k): the key is copied immediately and Blood
    // owns the immutable text. Repeated values need the exact Rust order,
    // since collect keeps the last entry for a duplicate key.
    fn inverse_text_pair(&self, callback: &Expr<'tcx>) -> bool {
        let E::Closure(closure) = callback.kind else { return false };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return false };
        let PatKind::Tuple([key, value], _) = param.pat.kind else { return false };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = key.kind else { return false };
        let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = value.kind else { return false };
        let E::Tup([text, copy]) = body.value.kind else { return false };
        matches!(copy.kind, E::Unary(UnOp::Deref, arg) if self.expr_local(arg) == Some(key))
            && matches!(text.kind, E::MethodCall(_, arg, [], _) if self.expr_local(arg) == Some(value))
            && self.check.type_dependent_def_id(text.hir_id).is_some_and(|id| {
                self.inherent_string_method(id) && self.tcx.item_name(id).as_str() == "as_str"
            })
    }

    // Visit a fixed parameter in the host's order and retrieve the actual
    // value from the table. An owned map of scalars can use the same path
    // as a shared one: moving the pairs out has no observable drop effects.
    pub(super) fn ordered_map_pairs(
        &mut self,
        iter: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        owned: bool,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let map = self.check.expr_ty(recv);
        let ty::Adt(_, args) = *map.peel_refs().kind() else { return Ok(None) };
        let key = args.type_at(0);
        let value = args.type_at(1);
        let scalar = |ty: Ty<'tcx>| ty.is_char() || ty.is_bool() || ty.is_integral() && !wide_int(ty);
        if !scalar(key) || !self.fixed_local(recv) {
            return Ok(None);
        }
        let hir::Node::Expr(mapped) = self.tcx.parent_hir_node(iter.hir_id) else {
            return Ok(None);
        };
        let E::MethodCall(_, source, [callback], _) = mapped.kind else { return Ok(None) };
        let hir::Node::Expr(collect) = self.tcx.parent_hir_node(mapped.hir_id) else {
            return Ok(None);
        };
        if source.hir_id != iter.hir_id
            || !self.iterator_method(mapped, "map")
            || !self.iterator_method(collect, "collect")
        {
            return Ok(None);
        }
        let out = self.check.expr_ty(collect);
        if owned {
            if !scalar(value) || !self.structural_heap(out)
                || !self.check.expr_adjustments(recv).is_empty()
                || !self.check.type_dependent_def_id(iter.hir_id)
                    .is_some_and(|id| self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter))
            {
                return Ok(None);
            }
        } else if !matches!(map.kind(), ty::Ref(_, _, hir::Mutability::Not))
            || !value.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))
            || !self.program.types.hash_map(out)
            || !self.inverse_text_pair(callback)
        {
            return Ok(None);
        }
        let Some(order) = self.parameter_hash_order(recv, recv, key, "BaMapOrder", "keys_view")?
        else {
            return Ok(None);
        };
        let base = self.expr(recv)?;
        let row = self.unique_local("baVisitPair".into());
        let payload = self.unwrap_option(value, &format!("{base}.lookup({item})"))?;
        steps.push(format!("let {row} = ({item}, {payload})"));
        *item = row;
        Ok(Some(order))
    }

    // At a shared parameter boundary the host can supply the actual Rust
    // iterator for this invocation. The sequence belongs to the argument
    // occurrence, not to the unordered set of keys. In particular two new
    // RandomStates with equal membership can have different visit orders.
    // Reuse it for every read while this invocation holds the shared borrow.
    pub(super) fn hash_order(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        kind: &str,
        view: &str,
    ) -> Result<Option<String>, String> {
        let root = self.shared_map_projection(recv).unwrap_or(recv);
        if !matches!(self.check.expr_ty(recv).kind(), ty::Ref(_, _, hir::Mutability::Not))
            || !self.fixed_local(root)
        {
            return Ok(None);
        }
        self.parameter_hash_order(root, recv, key, kind, view)
    }

    pub(super) fn parameter_hash_order(
        &mut self,
        root: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        kind: &str,
        view: &str,
    ) -> Result<Option<String>, String> {
        let Some(local) = self.expr_local(root) else { return Ok(None) };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let Some(slot) = body.params.iter().position(|p| p.pat.hir_id == local) else {
            return Ok(None);
        };
        if let Some(order) = self.hash_orders.get(&local) {
            return Ok(Some(order.clone()));
        }
        let source = self.expr(recv)?;
        // All snapshots live in the same prologue, including parameters
        // with equal members but independent Rust iteration orders.
        let order = self.unique_local(format!("baVisitOrder{slot}"));
        let item = self.unique_local(format!("baMember{slot}"));
        let seen = self.unique_local(format!("baSeen{slot}"));
        let ty = self.ty(key)?;
        let service = format!("{kind}_{ty}");
        self.program.types.witness_declarations.borrow_mut().insert(
            service.clone(),
            format!("pub service {service} {{\n    fn snapshot(parameter: u64, members: [{ty}]) -> Vec<{ty}>;\n}}"),
        );
        self.effects.needs.insert(service.clone());
        self.prologues.push(format!(
            "let {order} = {service}.snapshot({slot}u64, {source}.{view}())
assert {order}.len() == {source}.len()
let {seen} = Set.new<{ty}>()
for {item} in {order} {{
    assert {source}.contains({item}) && !{seen}.contains({item})
    {seen}.insert({item}.clone())
}}"
        ));
        self.hash_orders.insert(local, order.clone());
        Ok(Some(order))
    }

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

impl<'tcx> Lower<'_, 'tcx> {
    // A table built inside the function has no argument slot. Replay one
    // observed Rust traversal at each dynamic visit. Indices into the current
    // dense key view work for abstract keys too and cannot supply new data.
    pub(super) fn local_hash_visit(
        &mut self,
        owner: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<(String, bool), String> {
        let local = self.expr_local(owner).ok_or("hash iteration order")?;
        let hir::Node::LetStmt(binding) = self.tcx.parent_hir_node(local) else {
            return Err("hash iteration order".into());
        };
        let table = self.check.expr_ty(owner);
        let ty::Adt(_, args) = *table.kind() else {
            return Err("hash iteration order".into());
        };
        let key = args.type_at(0);
        let is_map = self.program.types.hash_map(table);
        let init = binding.init.ok_or("hash iteration order")?;
        let constructed = match init.kind {
            E::Call(fun, []) => matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                if self.tcx.trait_of_assoc(id).is_some_and(|tr| self.tcx.is_diagnostic_item(sym::Default, tr))
                    || (self.tcx.crate_name(id.krate).as_str() == "std" && self.tcx.item_name(id).as_str() == "new")),
            E::MethodCall(_, _, [], _) => self.iterator_method(init, "collect"),
            _ => false,
        };
        let text_key = matches!(key.kind(), ty::Ref(_, text, hir::Mutability::Not)
            if text.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String)));
        if !constructed || !is_map || !args.type_at(1).is_usize()
            || !(matches!(key.kind(), ty::Param(_)) && self.program.types.is_copy(key)
                || key.is_integral() && !wide_int(key) || text_key)
        {
            return Err("hash iteration order".into());
        }
        let base = self.expr(owner)?;
        let order = self.hash_visit_order(&base, setup);
        let row = self.unique_local("baVisitRow".into());
        let access = format!("{base}.keys_view()[{item}]");
        let copy = if text_key {
            format!("{access}.clone()")
        } else if matches!(key.kind(), ty::Param(_)) {
            format!("{}.copy_value({access})", self.copy_witness(key)?)
        } else {
            access
        };
        steps.push(format!("let {row} = ({copy}, {base}.values_view()[{item}])"));
        *item = row;
        Ok((order, false))
    }

    // Replay the Rust iteration permutation. The host chooses only the order,
    // never the keys or values of the table.
    pub(super) fn hash_visit_order(&mut self, base: &str, setup: &mut Vec<String>) -> String {
        let order = self.unique_local("baVisitOrder".into());
        let index = self.unique_local("baVisitIndex".into());
        let seen = self.unique_local("baSeen".into());
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaHashVisit".into(),
            "pub service BaHashVisit {\n    fn snapshot(size: u64) -> Vec<u64>;\n}".into(),
        );
        self.effects.needs.insert("BaHashVisit".into());
        setup.push(format!(
            "let {order} = BaHashVisit.snapshot({base}.len())
assert {order}.len() == {base}.len()
let {seen} = Set.new<u64>()
for {index} in {order} {{
    assert {index} < {base}.len() && !{seen}.contains({index})
    {seen}.insert({index})
}}"
        ));
        order
    }

    // A locally owned map cannot lend entries to the caller. A shared
    // pair of a scalar and immutable String has an exact owned snapshot,
    // even when a tuple pattern bound the map returned by another routine.
    pub(super) fn collect_text_pairs(
        &mut self,
        iter: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, owner, [], _) = iter.kind else { return Ok(None) };
        let table = self.check.expr_ty(owner);
        let ty::Adt(_, args) = *table.kind() else { return Ok(None) };
        if !self.program.types.hash_map(table)
            || !self.inherent_std_call(iter, "iter")
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
            || !self.fixed_local(owner)
        {
            return Ok(None);
        }
        let Some(binding) = self.expr_local(owner) else { return Ok(None) };
        let mut parent = self.tcx.parent_hir_node(binding);
        if let hir::Node::Pat(tuple) = parent && matches!(tuple.kind, PatKind::Tuple(..)) {
            parent = self.tcx.parent_hir_node(tuple.hir_id);
        }
        let key = args.type_at(0);
        let text = args.type_at(1);
        let ty::Tuple(pair) = element.kind() else { return Ok(None) };
        let shared = |field: Ty<'tcx>, source| {
            matches!(*field.kind(), ty::Ref(_, t, hir::Mutability::Not) if t == source)
        };
        if !matches!(parent, hir::Node::LetStmt(_))
            || !(key.is_char() || key.is_bool() || key.is_integral() && !wide_int(key))
            || !text.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))
            || pair.len() != 2 || !shared(pair[0], key) || !shared(pair[1], text)
        {
            return Ok(None);
        }
        let base = self.expr(owner)?;
        let mut lines = Vec::new();
        let order = self.hash_visit_order(&base, &mut lines);
        let index = self.unique_local("baSlot".into());
        let rows = self.unique_local("baEntries".into());
        lines.push(format!("let {rows}: Vec<({}, str)> = []", self.ty(key)?));
        lines.push(format!(
            "for {index} in {order} {{ {rows}.push(({base}.keys_view()[{index}], {base}.values_view()[{index}].clone())) }}"
        ));
        lines.push(rows);
        Ok(Some(block(&lines)))
    }
}
