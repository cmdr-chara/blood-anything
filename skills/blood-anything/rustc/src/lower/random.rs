use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // `rand::rng()` yields a handle to the thread entropy source. Blood has
    // no entropy of its own — the BaRandom service provides it, and every
    // handle is interchangeable because they all share the one generator.
    pub(super) fn rand_constructor(
        &mut self,
        target: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !args.is_empty()
            || target.is_local()
            || tcx.crate_name(target.krate).as_str() != "rand"
            || tcx.item_name(target).as_str() != "rng"
            || tcx.trait_of_assoc(target).is_some()
            || tcx.impl_of_assoc(target).is_some()
        {
            return Ok(None);
        }
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaRandom".into(),
            "pub service BaRandom {\n    fn next_below_u64(bound: u64) -> u64;\n}".to_string(),
        );
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaRngHandle".into(),
            "pub struct BaRngHandle {}".to_string(),
        );
        self.effects.needs.insert("BaRandom".into());
        Ok(Some("BaRngHandle {}".into()))
    }

    // `rng.random_range(a..b)`: uniform integer in the exclusive range.
    // Rust panics on an empty or inverted range; the explicit width guard
    // traps in the same executions. The draw is uniform below the width
    // and the shift by the start is exact in both implementations.
    pub(super) fn rand_method(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if tcx.item_name(method).as_str() == "random_range" {
        }
        if tcx.item_name(method).as_str() != "random_range"
            || tcx.crate_name(method.krate).as_str() != "rand"
        {
            return Ok(None);
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        let is_rand_handle = matches!(receiver_ty.kind(), ty::Adt(def, _) if
            tcx.crate_name(def.did().krate).as_str() == "rand"
                && tcx.item_name(def.did()).as_str().contains("Rng"));
        if tcx.item_name(method).as_str() == "random_range" {
        }
        if !is_rand_handle {
            return Ok(None);
        }
        let [range] = args else {
            return Ok(None);
        };
        let range_ty = self.check.expr_ty(range);
        let ty::Adt(range_def, range_args) = range_ty.kind() else {
            return Ok(None);
        };
        // rustc reports the re-exported path: the crate is core but the
        // def path string is the std-facing name.
        if tcx.crate_name(range_def.did().krate).as_str() != "core"
            || tcx.def_path_str(range_def.did()) != "std::ops::Range"
        {
            return Ok(None);
        }
        let item = range_args.type_at(0);
        // The erased representation is the (start, end) tuple; narrowing
        // back to the item width uses the exact bitwise conversion. Wide
        // integers keep their pair shape and stay out of this slice.
        if wide_int(item) || !matches!(item.kind(), ty::Uint(_) | ty::Int(_)) {
            return Ok(None);
        }
        if self.ty(item)? != "u64" {
            // First slice: the width must convert through u64 exactly.
            return Ok(None);
        }
        let n = expr.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baRandRange{n}"));
        let width = self.unique_local(format!("baRandWidth{n}"));
        Ok(Some(block(&[
            format!("let {value}: (u64, u64) = {}", self.expr(range)?),
            format!("let {width}: u64 = {value}.1 - {value}.0"),
            format!("assert {width} > 0u64"),
            format!("{value}.0 + BaRandom.next_below_u64({width})"),
        ])))
    }
}
