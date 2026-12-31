//! Hashing an ordered map visits its sorted entries, with a single
//! length prefix. Keep the concrete hasher's three operations distinct.
//! In particular, write_length_prefix may differ from write_usize.
use super::*;
use rustc_span::{Symbol, sym};

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn tree_map_hash(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        state: &'tcx Expr<'tcx>,
        method: DefId,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let map = self.check.expr_ty(receiver);
        let Some((key, value)) = self.program.types.tree_map_parts(map) else {
            return Ok(None);
        };
        let hasher = self.check.expr_ty(state).peel_refs();
        if !self.key.is_original()
            || !matches!(hasher.kind(), ty::Param(_))
            || self.expr_local(state).is_none()
            || !tcx
                .trait_of_assoc(method)
                .is_some_and(|id| tcx.is_diagnostic_item(sym::Hash, id))
            || self.check.node_args(call.hir_id).type_at(0) != map
            || self.check.node_args(call.hir_id).type_at(1) != hasher
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(state))
            || [key, value].iter().any(|&ty| {
                ty.has_non_region_param()
                    || !self.program.types.cloneable_data(ty)
                    || self.program.types.is_partial_view(ty)
            })
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let pairs = self.unique_local("baHashEntries".into());
        let index = self.unique_local("baHashIndex".into());
        let entry = format!("({}, {})", self.ty(key)?, self.ty(value)?);
        lines.push(format!(
            "let {pairs}: Vec<{entry}> = {}",
            self.expr(receiver)?
        ));
        let Some(target) = self.exclusive_place(state, &mut lines)? else {
            return Ok(None);
        };
        let name = "BaTreeHash";
        self.method_witnesses.push((
            Symbol::intern(name),
            tcx.mk_args(&[hasher.into(), key.into(), value.into()]),
        ));
        self.program.types.witness_declarations.borrow_mut().insert(
            name.into(),
            "pub trait BaTreeHash<K, V> {
    fn write_length_prefix(mut state: Self, count: u64)
    fn hash_key(mut state: Self, key: K)
    fn hash_value(mut state: Self, value: V)
}"
            .into(),
        );
        lines.push(format!(
            "{name}.write_length_prefix(mut {target}, {pairs}.len())"
        ));
        lines.push(format!("let {index} = 0u64"));
        lines.push(format!(
            "while {index} < {pairs}.len() {{
    {name}.hash_key(mut {target}, {pairs}[{index}].0)
    {name}.hash_value(mut {target}, {pairs}[{index}].1)
    {index} += 1
}}"
        ));
        Ok(Some(block(&lines)))
    }
}
