//! Two exclusive slices regrouped as transparent arrays and zipped for
//! an in-place operation. Keep both loans live and commit both values
//! before polling the next pair, including when lengths differ.
use super::mask_rows::{binding, body, loop_parts, name, pair};
use super::*;
use crate::program::builtin_reborrow;
use hir::HirId;

type Node<'tcx> = &'tcx Expr<'tcx>;

struct Pair<'tcx> {
    bind: [HirId; 2],
    init: [Node<'tcx>; 2],
    iter: [Node<'tcx>; 2],
    item: [HirId; 2],
    call: Node<'tcx>,
}

struct Pack<'tcx> {
    key: Key<'tcx>,
    input: Node<'tcx>,
    element: Ty<'tcx>,
    row: Ty<'tcx>,
}

impl<'tcx> Lower<'_, 'tcx> {
    fn paired_views(&self, b: &'tcx hir::Block<'tcx>) -> Option<Pair<'tcx>> {
        let root = self.tcx.hir_body_owned_by(self.id.expect_local()).value;
        if !matches!(root.kind, E::Block(scope, None) if scope.hir_id == b.hir_id) {
            return None;
        }
        let ([first, second], tail) = body(root)? else {
            return None;
        };
        let (a, x) = binding(first)?;
        let (b, y) = binding(second)?;
        let (zip, pat, inner) = loop_parts(tail)?;
        let E::MethodCall(_, left, [right], _) = zip.kind else {
            return None;
        };
        if !self.iterator_method(zip, "zip") {
            return None;
        }
        let (l, r) = pair(pat)?;
        let ([], call) = body(inner)? else {
            return None;
        };
        Some(Pair {
            bind: [a, b],
            init: [x, y],
            iter: [left, right],
            item: [name(l)?, name(r)?],
            call,
        })
    }

    fn packed_view(&self, p: &Pair<'tcx>, side: usize) -> Option<Pack<'tcx>> {
        let init = p.init[side];
        let E::Call(fun, [input]) = init.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let (id, args) = self.resolved(id, args.skip_binder());
        let key = Key::original(id);
        self.program.functions.get(&key)?.regroup_body.as_ref()?;
        let source = self.check.expr_ty(input);
        let ty::Slice(element) = *source.peel_refs().kind() else {
            return None;
        };
        let ty::Slice(row) = *self.check.expr_ty(init).peel_refs().kind() else {
            return None;
        };
        let iter = p.iter[side];
        let E::MethodCall(_, recv, [], _) = iter.kind else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || !self.fixed_local(input)
            || !crate::types::mutable_slice(source)
            || !crate::types::mutable_slice(self.check.expr_ty(init))
            || self.check.expr_ty_adjusted(input).peel_refs() != source.peel_refs()
            || !builtin_reborrow(self.check.expr_adjustments(input))
            || !self.check.expr_adjustments(init).is_empty()
            || self.expr_local(recv) != Some(p.bind[side])
            || !self.inherent_slice_method(
                self.check.type_dependent_def_id(iter.hir_id)?,
                &["iter_mut"],
            )
            || !builtin_reborrow(self.check.expr_adjustments(recv))
            || args.has_non_region_param()
            || args.len() != 1
            || args[0].as_type() != Some(element)
            || !element.is_numeric()
            || wide_int(element)
        {
            return None;
        }
        transparent::mutable_pack_width(
            self.tcx,
            Key {
                args: Some(args),
                ..key
            },
            element,
            row,
        )?;
        Some(Pack {
            key,
            input,
            element,
            row,
        })
    }

    pub(super) fn packed_zip(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(p) = self.paired_views(b) else {
            return Ok(None);
        };
        let (Some(a), Some(z)) = (self.packed_view(&p, 0), self.packed_view(&p, 1)) else {
            return Ok(None);
        };
        let E::Call(fun, [mode, l, r]) = p.call.kind else {
            return Ok(None);
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let key = Key::original(id);
        let Some(f) = self.program.functions.get(&key) else {
            return Ok(None);
        };
        // No callback, early return, or second operation may intervene
        // between a successful mutation and the two writebacks.
        let mode_type = self.check.expr_ty(mode);
        let matches_item = |i: usize, arg: Node<'tcx>, record| {
            self.expr_local(arg) == Some(p.item[i])
                && builtin_reborrow(self.check.expr_adjustments(arg))
                && matches!(self.check.expr_ty_adjusted(arg).kind(),
                    ty::Ref(_, row, hir::Mutability::Mut) if *row == record)
        };
        if !matches!(fun.kind, E::Path(_))
            || !id.is_local()
            || !args.skip_binder().is_empty()
            || self.tcx.trait_of_assoc(id).is_some()
            || !self.check.expr_ty(p.call).is_unit()
            || !f.effects.needs.is_empty()
            || !f.effects.fails.is_empty()
            || !self.fixed_local(mode)
            || !self.program.types.is_copy(mode_type)
            || !self.check.expr_adjustments(mode).is_empty()
            || self.program.types.borrowed(mode_type)
            || !matches_item(0, l, a.row)
            || !matches_item(1, r, z.row)
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let mut steps = Vec::new();
        let mut commit = Vec::new();
        let at = self.unique_local("baPairIndex".into());
        let mut lengths = Vec::new();
        for (i, pack) in [a, z].into_iter().enumerate() {
            let constructor = &self.program.functions[&pack.key].name;
            let element = self.ty(pack.element)?;
            let source = self.expr(pack.input)?;
            let view = self.unique_local(format!("baPairView{i}"));
            let value = self.unique_local(format!("baPairValue{i}"));
            self.calls.push(Call {
                target: pack.key,
                handles_error: false,
                origins: vec![self.origin(pack.input)],
            });
            lines.push(format!(
                "let {view} = {constructor}<{element}>(mut {source})"
            ));
            lengths.push(format!("{view}.length"));
            steps.push(format!(
                "let {value} = baGet_{constructor}<{element}>({view}, {at})"
            ));
            commit.push(format!(
                "baSet_{constructor}<{element}>(mut {view}, {at}, {value})"
            ));
            self.bindings.insert(p.item[i], value);
        }
        let call = self.expr(p.call);
        for id in p.item {
            self.bindings.remove(&id);
        }
        steps.push(call?);
        steps.extend(commit);
        let total = self.zip_length(p.call, &lengths[0], &lengths[1], None, &mut lines)?;
        lines.push(format!("for {at} in 0u64..{total} {}", block(&steps)));
        Ok(Some(block(&lines)))
    }
}
