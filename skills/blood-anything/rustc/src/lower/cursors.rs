use super::{Lower, block, with_setup};
use hir::{Expr, ExprKind};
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
        if !args.is_empty() || !matches!(name, "next" | "next_back" | "size_hint" | "len") {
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
        let exact_size = self.tcx.crate_name(owner.krate).as_str() == "core"
            && self.tcx.item_name(owner).as_str() == "ExactSizeIterator";
        let expected = match name {
            "next" | "size_hint" => iterator,
            "next_back" => double_ended,
            "len" => exact_size,
            _ => false,
        };
        if !expected {
            return Ok(None);
        }
        let cursor_ty = self.check.expr_ty(receiver).peel_refs();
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
                None if matches!(receiver.kind, ExprKind::Call(..) | ExprKind::MethodCall(..))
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
