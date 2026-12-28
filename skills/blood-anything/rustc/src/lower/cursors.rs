use super::{Code, Lower, block, literal_condition, with_setup};
use crate::program::{local_path_binding, strip_trivial_hir};
use hir::{BinOpKind, Expr, ExprKind as E, PatKind, StmtKind};
use rustc_ast::LitKind;
use rustc_middle::ty::{self, Ty};

fn shared_ref_to<'tcx>(part: Ty<'tcx>, target: Ty<'tcx>) -> bool {
    matches!(part.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == target)
}

fn pair_shape<'tcx>(item: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
    let ty::Tuple(fields) = item.kind() else {
        return None;
    };
    (fields.len() == 2).then(|| (fields[0], fields[1]))
}

fn cursor_binding(body: &hir::Body<'_>) -> Option<hir::HirId> {
    let [param] = body.params else {
        return None;
    };
    match param.pat.kind {
        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => Some(key),
        _ => None,
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // `Peekable` over an owned Vec cursor uses the same remaining-vector
    // representation. The standard constructor is the identity in that
    // representation; `peek` snapshots the first remaining element without
    // consuming it. This is exact for vec::IntoIter because the underlying
    // source is finite and inert, so whether the first item rests in the
    // lookahead slot or in the vector is unobservable.
    pub(super) fn vec_peekable_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        if !args.is_empty() || !matches!(name, "peekable" | "peek") {
            return Ok(None);
        }
        if name == "peekable" {
            if !self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            {
                return Ok(None);
            }
            let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
            if target != id {
                return Err("peekable iterator".into());
            }
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let Some(item) = self.program.types.vec_into_iter_item(receiver_ty) else {
                return Ok(None);
            };
            if self.program.types.vec_peekable_item(self.check.expr_ty(e)) != Some(item) {
                return Err("peekable iterator item".into());
            }
            return Ok(Some(self.expr(receiver)?));
        }
        let Some(imp) = self.tcx.impl_of_assoc(id) else {
            return Ok(None);
        };
        let owner = self.tcx.type_of(imp).instantiate_identity().skip_normalization();
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        let Some(item) = self.program.types.vec_peekable_item(receiver_ty) else {
            return Ok(None);
        };
        let same_owner = matches!(
            (owner.kind(), receiver_ty.kind()),
            (ty::Adt(owner_def, _), ty::Adt(receiver_def, _))
                if owner_def.did() == receiver_def.did()
        );
        if !same_owner {
            return Ok(None);
        }
        let ty::Adt(option, option_args) = self.check.expr_ty(e).kind() else {
            return Err("peek output".into());
        };
        if !self.tcx.is_lang_item(option.did(), crate::LangItem::Option) {
            return Err("peek output".into());
        }
        let payload = option_args.type_at(0);
        if !matches!(payload.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == item) {
            return Err("peek output".into());
        }
        if !matches!(item.kind(), ty::Param(_))
            && !self.program.types.snapshot_cloneable_data(item)
        {
            return Err("peek of a mutable element".into());
        }
        // The read is inlined at both the emptiness check and the payload
        // projection. Restrict it to a local place so the receiver cannot be
        // evaluated or consumed twice; other cursor expressions remain a
        // conservative unsupported case.
        if self.expr_local(receiver).is_none() {
            return Err("peek receiver".into());
        }
        let source = self.expr(receiver)?;
        let item_ty = self.program.types.blood(item)?;
        let result = format!(
            "if {source}.len() > 0 {{ Option<{item_ty}>.Some(({source}[0]).clone()) }} else {{ Option<{item_ty}>.None }}"
        );
        Ok(Some(result))
    }
    // Keep both kinds of short-lived slice loans at the original index.
    // The closure cannot stash the reference or redirect it to another slot.
    pub(super) fn indexed_cursor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        arg: &'tcx Expr<'tcx>,
        default: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let (E::MethodCall(_, target, [index], _), E::Closure(closure)) = (receiver.kind, arg.kind)
        else {
            return Ok(None);
        };
        let Some(get) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        let element = match self.check.expr_ty(target).peel_refs().kind() {
            ty::Array(t, _) => *t,
            // Blood treats the result of removal through a slice view as
            // borrowed from that view. Only observe such cursors in place.
            ty::Slice(t) if name == "map_or" => *t,
            ty::Adt(def, args)
                if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && self.program.types.global_allocator(args) =>
            {
                args.type_at(0)
            }
            _ => return Ok(None),
        };
        if !self.program.types.vec_into_iter(element)
            || self.program.types.borrowed(element)
            || !self.check.expr_ty(index).is_usize()
            || !self.local_field_place(target)
            || !self.tcx.closure_captures(closure.def_id).is_empty()
        {
            return Ok(None);
        }
        let body = self.tcx.hir_body(closure.body);
        let Some(key) = cursor_binding(body) else {
            return Ok(None);
        };
        let operation = strip_trivial_hir(body.value);
        let mut lines = Vec::new();
        let source = match name {
            "and_then"
                if self.inherent_slice_method(get, &["get_mut"])
                    && let E::MethodCall(_, cursor, [], _) = operation.kind
                    && local_path_binding(&self.check, cursor) == Some(key)
                    && self
                        .check
                        .type_dependent_def_id(operation.hir_id)
                        .is_some_and(|id| {
                            self.tcx.is_lang_item(id, crate::LangItem::IteratorNext)
                        }) =>
            {
                self.exclusive_place(target, &mut lines)?
                    .ok_or("cursor loan")?
            }
            "map_or"
                if self.inherent_slice_method(get, &["get"])
                    && self.cursor_observation(operation, key) =>
            {
                self.collection(target, true, &mut lines)?
            }
            _ => return Ok(None),
        };
        let n = e.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baAt{n}"));
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        let ty = self.ty(self.check.expr_ty(e))?;
        let missing = if let Some(value) = default {
            let fallback = self.unique_local(format!("baDefault{n}"));
            lines.push(format!("let {fallback}: {ty} = {}", self.expr(value)?));
            fallback
        } else {
            format!("{ty}.None")
        };
        let present = self.closure(arg, &[&format!("{source}[{at}]")], &mut lines)?;
        lines.push(format!(
            "if {at} < {source}.len() {{ {present} }} else {{ {missing} }}"
        ));
        Ok(Some(block(&lines)))
    }

    fn cursor_len(&self, e: &Expr<'tcx>, key: hir::HirId) -> bool {
        let E::MethodCall(_, cursor, [], _) = e.kind else {
            return false;
        };
        local_path_binding(&self.check, cursor) == Some(key)
            && self
                .check
                .type_dependent_def_id(e.hir_id)
                .is_some_and(|id| {
                    self.tcx.item_name(id).as_str() == "len"
                        && self
                            .tcx
                            .trait_of_assoc(id)
                            .is_some_and(|owner| self.exact_size_trait(owner))
                })
    }

    fn exact_size_trait(&self, owner: hir::def_id::DefId) -> bool {
        self.tcx
            .lang_items()
            .get(crate::LangItem::Iterator)
            .is_some_and(|iterator| iterator.krate == owner.krate)
            && self.tcx.item_name(owner).as_str() == "ExactSizeIterator"
    }

    fn cursor_observation(&self, e: &Expr<'tcx>, key: hir::HirId) -> bool {
        match e.kind {
            E::Binary(op, lhs, rhs) if op.node.is_comparison() => {
                self.cursor_len(lhs, key) && matches!(rhs.kind, E::Lit(_))
            }
            _ => self.cursor_len(e, key),
        }
    }

    // Rejected cursors must be empty, even for an opaque associated item
    // with drop glue. A check of "empty || keep" immediately before returning
    // the same primitive comparison proves this on every normal path.
    fn keeps_live_cursors(&self, body: &hir::Body<'tcx>, key: hir::HirId) -> bool {
        let E::Block(block, None) = body.value.kind else {
            return false;
        };
        let (Some(keep), [effects @ .., last]) = (block.expr, block.stmts) else {
            return false;
        };
        for stmt in effects {
            let StmtKind::Semi(effect) = stmt.kind else {
                return false;
            };
            if !matches!(effect.kind, E::AssignOp(op, x, y)
                if op.node.as_str() == "+=" && self.check.expr_ty(x).is_integral()
                && self.check.type_dependent_def_id(effect.hir_id).is_none()
                && matches!(x.kind, E::Path(_)) && matches!(y.kind, E::Lit(_)))
            {
                return false;
            }
        }
        let StmtKind::Semi(mut assertion) = last.kind else {
            return false;
        };
        // An inactive cfg!(debug_assertions) does not establish a fact.
        while let E::If(enabled, then, None) = assertion.kind
            && literal_condition(enabled) == Some(true)
            && let E::Block(block, None) = then.kind
            && let [stmt] = block.stmts
            && block.expr.is_none()
            && let StmtKind::Semi(inner) = stmt.kind
        {
            assertion = inner;
        }
        let E::If(condition, panic, None) = assertion.kind else {
            return false;
        };
        let E::Unary(hir::UnOp::Not, check) = strip_trivial_hir(condition).kind else {
            return false;
        };
        let E::Binary(or, empty, predicate) = check.kind else {
            return false;
        };
        let Some(comparison) = self.integer_comparison(keep) else {
            return false;
        };
        if or.node != BinOpKind::Or || self.integer_comparison(predicate) != Some(comparison) {
            return false;
        }
        let E::Call(fun, [message]) = strip_trivial_hir(panic).kind else {
            return false;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        if !self.tcx.is_lang_item(id, crate::LangItem::Panic) || !matches!(message.kind, E::Lit(_))
        {
            return false;
        }
        let E::Binary(eq, len, zero) = empty.kind else {
            return false;
        };
        eq.node == BinOpKind::Eq
            && self.cursor_len(len, key)
            && matches!(zero.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == 0))
    }

    fn integer_comparison(&self, e: &Expr<'tcx>) -> Option<(BinOpKind, hir::HirId, hir::HirId)> {
        let E::Binary(op, a, b) = e.kind else {
            return None;
        };
        if !op.node.is_comparison()
            || !self.check.expr_ty(a).is_integral()
            || self.check.expr_ty(a) != self.check.expr_ty(b)
        {
            return None;
        }
        Some((
            op.node,
            local_path_binding(&self.check, a)?,
            local_path_binding(&self.check, b)?,
        ))
    }

    pub(super) fn retain_cursors(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        closure: &'tcx hir::Closure<'tcx>,
    ) -> Code {
        let body = self.tcx.hir_body(closure.body);
        if !self.local_field_place(receiver)
            || !cursor_binding(body).is_some_and(|key| self.keeps_live_cursors(body, key))
        {
            return Err("unproven cursor removal".into());
        }
        let mut lines = Vec::new();
        let place = self
            .exclusive_place(receiver, &mut lines)?
            .ok_or("cursor receiver")?;
        let n = callback.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baAt{n}"));
        let gone = self.unique_local(format!("baGone{n}"));
        let predicate = self.closure(callback, &[&format!("{place}[{at}]")], &mut lines)?;
        // Commit each removal before the next check can panic. This leaves
        // both the retained prefix and the untouched suffix in Rust order.
        lines.push(format!("let {at}: u64 = 0"));
        let step = block(&[format!(
            "if {predicate} {{ {at} += 1 }} else {{ let {gone}: bool = (try {place}.remove({at})).is_ok() }}"
        )]);
        lines.push(format!("while {at} < {place}.len() {step}"));
        Ok(block(&lines))
    }
    // Construct the finite remaining-sequence representation of an ordered
    // B-tree cursor. Shared iteration snapshots immutable data; owning
    // iteration moves the backing sequence. Extraction consumes the temporary
    // vector so owned keys/values are moved rather than cloned element-wise.
    pub(super) fn sequence_cursor_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        // Local character iterators can have a double-ended snapshot
        // representation. Only construct the escaping cursor for a direct return.
        if args.is_empty()
            && matches!(name, "chars" | "char_indices")
            && self.str_method(id, name)
            && self.check.expr_ty(receiver).peel_refs().is_str()
            && let Some(local) = self.id.as_local()
            && strip_trivial_hir(self.tcx.hir_body_owned_by(local).value).hir_id == e.hir_id
        {
            let text = self.expr(receiver)?;
            let chars = format!("(({text})[0..].clone(), 0u64)");
            if name == "chars" {
                return Ok(Some(chars));
            }
            let cursor = self.ty(self.check.expr_ty(e))?;
            return Ok(Some(format!("{cursor} {{ front_offset: 0u64, iter: {chars} }}")));
        }
        if let [width] = args
            && name == "chunks_exact"
            && self.inherent_slice_method(id, &[name])
            && self.fixed_local(receiver)
            && let ty::Ref(_, inner, hir::Mutability::Not) = self.check.expr_ty(receiver).kind()
            && inner.is_slice()
        {
            let serial = e.hir_id.local_id.as_u32();
            let size = self.unique_local(format!("baChunkSize{serial}"));
            let end = self.unique_local(format!("baChunkEnd{serial}"));
            let data = self.expr(receiver)?;
            let cursor = self.ty(self.check.expr_ty(e))?;
            let setup = vec![
                format!("let {size}: u64 = {}", self.expr(width)?),
                format!("assert {size} != 0"),
                format!("let {end} = {data}.len() - {data}.len() % {size}"),
            ];
            let result = format!(
                "{cursor} {{ v: {data}[..{end}], rem: {data}[{end}..], chunk_size: {size}, front: 0u64, back: {end} }}"
            );
            return Ok(Some(with_setup(setup, result)));
        }
        if !args.is_empty()
            || !matches!(
                name,
                "iter" | "keys" | "values" | "into_iter" | "into_values"
            )
        {
            return Ok(None);
        }
        let owner = self.tcx.trait_of_assoc(id);
        if name == "into_iter" {
            if !owner.is_some_and(|tr| {
                self.tcx
                    .is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
            }) {
                return Ok(None);
            }
        } else if owner.is_some() {
            return Ok(None);
        }
        let cursor_ty = self.check.expr_ty(e);
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if name == "into_iter"
            && let Some(element) = self.program.types.tree_set_parts(receiver_ty)
            && self
                .program
                .types
                .tree_set_into_iter_item(cursor_ty)
                .is_some_and(|item| item == element)
        {
            // The consuming set cursor owns the same remaining sorted Vec as
            // the set representation. Moving it cannot alias the source.
            return Ok(Some(format!("move {}", self.expr(receiver)?)));
        }
        let Some(item) = self.program.types.sequence_cursor_item(cursor_ty) else {
            return Ok(None);
        };
        let Some((key, value)) = self.program.types.tree_map_parts(receiver_ty) else {
            return Ok(None);
        };
        let shape_ok = match name {
            "iter" => pair_shape(item)
                .is_some_and(|(k, v)| shared_ref_to(k, key) && shared_ref_to(v, value)),
            "keys" => shared_ref_to(item, key),
            "values" => shared_ref_to(item, value),
            "into_iter" => pair_shape(item).is_some_and(|(k, v)| k == key && v == value),
            "into_values" => item == value,
            _ => false,
        };
        if !shape_ok {
            return Err("ordered cursor item shape".into());
        }
        let ordered_key = key.is_integral()
            || key.is_bool()
            || key.is_char()
            || key.is_str()
            || key
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            || matches!(key.kind(), ty::Param(param)
                if self.program.functions[&self.key].ordered.contains(&param.index));
        if !ordered_key {
            return Err("ordered cursor key ordering".into());
        }
        let owned = matches!(name, "into_iter" | "into_values");
        if !owned && (self.handwritten_clone(key) || self.handwritten_clone(value)) {
            return Err("ordered cursor snapshot clone".into());
        }

        let item_ty = self.program.types.blood(item)?;
        let key_ty = self.program.types.blood(key)?;
        let value_ty = self.program.types.blood(value)?;
        let pair_ty = format!("({key_ty}, {value_ty})");
        let receiver = self.expr(receiver)?;
        let source = self.unique_local(format!("baSeqSource{}", e.hir_id.local_id.as_u32()));
        let input = if owned {
            format!("move {receiver}")
        } else {
            format!("({receiver}).clone()")
        };
        let mut lines = vec![format!("let {source}: Vec<{pair_ty}> = {input}")];
        let items = if matches!(name, "iter" | "into_iter") {
            source.clone()
        } else {
            let out = self.unique_local(format!("baSeqItems{}", e.hir_id.local_id.as_u32()));
            let pair = self.unique_local(format!("baSeqPair{}", e.hir_id.local_id.as_u32()));
            let (element_ty, field) = if name == "keys" {
                (key_ty, "0")
            } else {
                (value_ty, "1")
            };
            lines.push(format!("let {out}: Vec<{element_ty}> = []"));
            lines.push(format!(
                "while {source}.len() != 0 {}",
                block(&[
                    format!(
                        "let {pair}: {pair_ty} = match (try {source}.remove(0)) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}"
                    ),
                    format!("{out}.push({pair}.{field})"),
                ])
            ));
            out
        };
        lines.push(format!("BaSeqCursor<{item_ty}> {{ items: {items} }}"));
        Ok(Some(block(&lines)))
    }

    // Cursor movement consumes the remaining sequence in place. This preserves
    // fused ordered iteration exactly and never fabricates a reference into
    // the original map.
    pub(super) fn sequence_cursor_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        if !args.is_empty() {
            return Ok(None);
        }
        let cursor_ty = self.check.expr_ty(receiver).peel_refs();
        // IntoIter stores only the unconsumed elements. Its inherent as_slice
        // borrows exactly that range, even after alternating next/next_back.
        if name == "as_slice"
            && let Some(item) = self.program.types.vec_into_iter_item(cursor_ty)
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.crate_name(id.krate).as_str() == "alloc"
            && shared_ref_to(self.check.expr_ty(e), Ty::new_slice(self.tcx, item))
            && self.expr_local(receiver).is_some()
        {
            return Ok(Some(format!("{}[..]", self.expr(receiver)?)));
        }
        if !matches!(name, "next" | "next_back" | "size_hint" | "len") {
            return Ok(None);
        }
        let Some(owner) = self.tcx.trait_of_assoc(id) else {
            return Ok(None);
        };
        let iterator = self
            .tcx
            .lang_items()
            .get(crate::LangItem::Iterator)
            .is_some_and(|iterator| owner == iterator);
        let double_ended = self.tcx.crate_name(owner.krate).as_str() == "core"
            && self.tcx.item_name(owner).as_str() == "DoubleEndedIterator";
        let expected = match name {
            "next" | "size_hint" => iterator,
            "next_back" => double_ended,
            "len" => self.exact_size_trait(owner),
            _ => false,
        };
        if !expected {
            return Ok(None);
        }
        if name == "next"
            && let ty::Adt(def, _) = cursor_ty.kind()
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
            && let Some(key) = self.expr_local(receiver)
            && !self.chars_snapshots.contains(&key)
        {
            let indexed = crate::types::is_char_indices(self.tcx, def.did());
            if indexed || Some(def.did()) == crate::types::str_chars_def(self.tcx) {
                let place = self.direct_value(receiver)?;
                let chars = if indexed { format!("{place}.iter") } else { place.clone() };
                let offset = self.unique_local(format!("baCharOffset{}", e.hir_id.local_id.as_u32()));
                let scalar = self.unique_local(format!("baScalar{}", e.hir_id.local_id.as_u32()));
                let output = self.ty(self.check.expr_ty(e))?;
                self.helper("baCharWidth");
                let mut lines = vec![
                    format!("let {offset}: u64 = {chars}.1"),
                    format!("if {offset} >= {chars}.0.len() {{ {output}.None }} else {{"),
                    format!("    let {scalar}: u32 = std.text.scalar_at({chars}.0, {offset})"),
                    format!("    {chars}.1 += baCharWidth({scalar})"),
                ];
                if indexed {
                    lines.push(format!("    {place}.front_offset = {chars}.1"));
                    lines.push(format!("    {output}.Some(({offset}, {scalar}))"));
                } else {
                    lines.push(format!("    {output}.Some({scalar})"));
                }
                lines.push("}".into());
                return Ok(Some(block(&lines)));
            }
        }
        // The remaining whole chunks occupy v[front..back]. The incomplete
        // tail stays in rem even when the cursor is exhausted.
        if let ty::Adt(def, _) = cursor_ty.kind()
            && crate::types::is_chunks_exact(self.tcx, def.did())
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
        {
            let serial = e.hir_id.local_id.as_u32();
            if matches!(name, "next" | "next_back") {
                let mut lines = Vec::new();
                let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                    return Ok(None);
                };
                let result = self.ty(self.check.expr_ty(e))?;
                let start = self.unique_local(format!("baChunkFront{serial}"));
                let end = self.unique_local(format!("baChunkBack{serial}"));
                lines.push(format!("let {start} = {place}.front"));
                lines.push(format!("let {end} = {place}.back"));
                let (advance, range) = if name == "next" {
                    (
                        format!("{place}.front = {start} + {place}.chunk_size"),
                        format!("{start}..{place}.front"),
                    )
                } else {
                    (
                        format!("{place}.back = {end} - {place}.chunk_size"),
                        format!("{place}.back..{end}"),
                    )
                };
                let value = format!(
                    "if {start} == {end} {{ {result}.None }} else {{\n    {advance}\n    {result}.Some({place}.v[{range}])\n}}"
                );
                return Ok(Some(with_setup(lines, value)));
            }
            let chunks = self.unique_local(format!("baChunks{serial}"));
            let mut lines = vec![format!("let {chunks} = {}", self.expr(receiver)?)];
            let len = format!("(({chunks}.back - {chunks}.front) / {chunks}.chunk_size)");
            if name == "len" {
                return Ok(Some(with_setup(lines, len)));
            }
            let count = self.unique_local(format!("baChunkCount{serial}"));
            lines.push(format!("let {count}: u64 = {len}"));
            let hint = format!("({count}, Option<u64>.Some({count}))");
            return Ok(Some(with_setup(lines, hint)));
        }
        let (item, direct_vec) = if let Some(item) = self.program.types.sequence_cursor_item(cursor_ty) {
            (item, false)
        } else if let Some(item) = self.program.types.vec_into_iter_item(cursor_ty)
            .or_else(|| self.program.types.tree_set_into_iter_item(cursor_ty))
            .or_else(|| self.program.types.vec_peekable_item(cursor_ty))
        {
            // The owned vector cursor is already represented by its remaining
            // Vec, so removal mutates that vector directly rather than going
            // through BaSeqCursor's `items` field.
            (item, true)
        } else {
            return Ok(None);
        };
        let item_ty = self.program.types.blood(item)?;
        let mut lines = Vec::new();
        let place = if matches!(name, "next" | "next_back") {
            match self.exclusive_place(receiver, &mut lines)? {
                Some(place) => place,
                // A cursor created only for this call is a temporary value in
                // Rust, so mutable `next` may consume it in place. Materialize
                // that temporary once; places behind references still require
                // write-through and are rejected above.
                None if matches!(receiver.kind, E::Call(..) | E::MethodCall(..))
                    && !self.check.expr_ty(receiver).is_ref() =>
                {
                    let temporary = self.unique_local(format!(
                        "baSeqTemporary{}",
                        e.hir_id.local_id.as_u32()
                    ));
                    lines.push(format!(
                        "let {temporary}: {} = {}",
                        self.ty(cursor_ty)?,
                        self.expr(receiver)?
                    ));
                    temporary
                }
                None => return Err("ordered cursor receiver place".into()),
            }
        } else {
            self.expr(receiver)?
        };
        let items = if direct_vec {
            place.clone()
        } else {
            format!("{place}.items")
        };
        let result = match name {
            "next" | "next_back" => {
                let out = self.unique_local(format!("baSeqOut{}", e.hir_id.local_id.as_u32()));
                let value = self.unique_local(format!("baSeqValue{}", e.hir_id.local_id.as_u32()));
                let index = if name == "next" {
                    "0".into()
                } else {
                    format!("{items}.len() - 1")
                };
                lines.push(format!(
                    "let {out}: Option<{item_ty}> = Option<{item_ty}>.None"
                ));
                lines.push(format!(
                    "if {items}.len() != 0 {}",
                    block(&[
                        format!(
                            "let {value}: {item_ty} = match (try {items}.remove({index})) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}"
                        ),
                        format!("{out} = Option<{item_ty}>.Some({value})"),
                    ])
                ));
                out
            }
            "size_hint" => {
                let len = self.unique_local(format!("baSeqLen{}", e.hir_id.local_id.as_u32()));
                lines.push(format!("let {len}: u64 = {items}.len()"));
                format!("({len}, Option<u64>.Some({len}))")
            }
            "len" => format!("{items}.len()"),
            _ => unreachable!(),
        };
        Ok(Some(with_setup(lines, result)))
    }
}
