use super::{Lower, block, with_setup};
use hir::Expr;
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
        let Some(item) = self.program.types.sequence_cursor_item(cursor_ty) else {
            return Ok(None);
        };
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if let Some((key, value)) = self.program.types.tree_map_parts(receiver_ty) {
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
            return Ok(Some(block(&lines)));
        }

        // Shared slice iteration snapshots immutable elements into a Vec.
        // The snapshot is valid only for structural data: a handwritten Clone
        // would be user code Rust does not run when creating an iterator.
        // Owned vector iteration keeps the backing-Vec representation and is
        // constructed by the identity conversion elsewhere.
        let element = if receiver_ty
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
        {
            let ty::Adt(_, args) = receiver_ty.kind() else {
                return Ok(None);
            };
            args.type_at(0)
        } else if let ty::Slice(element) = receiver_ty.kind() {
            *element
        } else {
            return Ok(None);
        };
        let slice_cursor = self.program.types.slice_iter_item(cursor_ty) == Some(element);
        let shape_ok = matches!(name, "iter" | "into_iter")
            && slice_cursor
            && shared_ref_to(item, element);
        if !shape_ok {
            return Err("sequence cursor item shape".into());
        }
        if self.handwritten_clone(element) {
            return Err("sequence cursor snapshot clone".into());
        }
        let item_ty = self.program.types.blood(item)?;
        let element_ty = self.program.types.blood(element)?;
        let receiver = self.expr(receiver)?;
        let source = self.unique_local(format!("baSeqSource{}", e.hir_id.local_id.as_u32()));
        let input = if matches!(receiver_ty.kind(), ty::Slice(_)) {
            format!("({receiver}).to_vec()")
        } else {
            format!("({receiver}).clone()")
        };
        let lines = vec![
            format!("let {source}: Vec<{element_ty}> = {input}"),
            format!("BaSeqCursor<{item_ty}> {{ items: {source} }}"),
        ];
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
        } else if let Some(item) = self.program.types.vec_into_iter_item(cursor_ty) {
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
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("sequence cursor receiver place".into());
            };
            place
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
