use super::*;

// Cargo verifies the release and its extracted tree. Bind rustc's actual
// definition to that source, including the hash recorded at compile time.
fn verified(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if id.is_local() || tcx.crate_name(id.krate).as_str() != "memchr" {
        return false;
    }
    let Some(path) = std::env::var_os("BA_VERIFIED_MEMCHR") else {
        return false;
    };
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    file.name.clone().into_local_path().as_deref() == Some(std::path::Path::new(&path))
        && matches!(
            file.src_hash.to_string().as_str(),
            "md5=e9fc167866a6fa629d9ff559c404edd3"
                | "sha256=6ae779ec5d00f443075316e0105edf30b489a38e2e96325bec14ccecd014145b"
        )
}

impl<'tcx> Lower<'_, 'tcx> {
    // Fuse only an immediate Iterator::count on this release's constructor.
    // No positions are allocated or exposed as a substitute iterator.
    pub(super) fn byte_search_count(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::Call(fun, args) = receiver.kind else {
            return Ok(None);
        };
        let Some(mid) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        let Some(iterator) = tcx.lang_items().iterator_trait() else {
            return Ok(None);
        };
        if tcx.item_name(mid).as_str() != "count"
            || tcx.trait_of_assoc(mid) != Some(iterator)
            || !self.check.expr_adjustments(receiver).is_empty()
            || !self.check.expr_ty(e).is_usize()
        {
            return Ok(None);
        }
        let Some(iter) = self.check.expr_ty(receiver).ty_adt_def() else {
            return Ok(None);
        };
        if !verified(tcx, iter.did()) {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let Ok(Some(instance)) =
            ty::Instance::try_resolve(tcx, env, mid, self.check.node_args(e.hir_id))
        else {
            return Ok(None);
        };
        let implementation = instance.def_id();
        if implementation.krate != iter.did().krate
            || !verified(tcx, implementation)
            || tcx
                .opt_associated_item(implementation)
                .and_then(|item| item.trait_item_def_id())
                != Some(mid)
        {
            return Ok(None);
        }
        self.byte_search(receiver, fun, args, true)
    }

    pub(super) fn byte_search(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        count: bool,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::Path(ref path) = fun.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, fun.hir_id) else {
            return Ok(None);
        };
        if !verified(tcx, id) {
            return Ok(None);
        }
        // Each free function has a unique name in this verified source file.
        // Diagnostic paths can change with an alias or an extern crate import.
        let Some((haystack, needles)) = args.split_last() else {
            return Ok(None);
        };
        let reverse = match (tcx.item_name(id).as_str(), needles.len(), count) {
            ("memchr", 1, false) | ("memchr_iter", 1, true) | ("memchr2", 2, false) => false,
            ("memrchr", 1, false) => true,
            _ => return Ok(None),
        };
        let output = self.check.expr_ty(e);
        if needles
            .iter()
            .any(|n| self.check.expr_ty_adjusted(n) != tcx.types.u8)
            || !matches!(*self.check.expr_ty_adjusted(haystack).kind(),
                ty::Ref(_, slice, hir::Mutability::Not) if matches!(*slice.kind(), ty::Slice(t) if t == tcx.types.u8))
            || (count
                && output
                    .ty_adt_def()
                    .is_none_or(|def| def.did().krate != id.krate))
            || (!count
                && !matches!(output.kind(), ty::Adt(def, params)
                if tcx.is_lang_item(def.did(), crate::LangItem::Option) && params.type_at(0).is_usize()))
        {
            return Ok(None);
        }

        // Bind all arguments in order even for empty slices and early hits.
        let suffix = e.hir_id.local_id.as_u32();
        let bytes = self.unique_local(format!("baBytes{suffix}"));
        let index = self.unique_local(format!("baIndex{suffix}"));
        let result = self.unique_local(format!("baFound{suffix}"));
        let mut lines = Vec::new();
        let mut tests = Vec::new();
        for (i, needle) in needles.iter().enumerate() {
            let byte = self.unique_local(format!("baNeedle{suffix}_{i}"));
            lines.push(format!("let {byte}: u8 = {}", self.expr(needle)?));
            tests.push(format!("{bytes}[{index}] == {byte}"));
        }
        lines.push(format!("let {bytes}: [u8] = {}", self.expr(haystack)?));
        let hit = if count {
            lines.push(format!("let {result}: u64 = 0u64"));
            block(&[format!("{result} += 1u64")])
        } else {
            lines.push(format!("let {result}: Option<u64> = .None"));
            block(&[format!("{result} = .Some({index})"), "break".into()])
        };
        let search = format!("if {} {hit}", tests.join(" || "));
        if reverse {
            lines.push(format!("let {index}: u64 = {bytes}.len()"));
            let step = block(&[format!("{index} -= 1u64"), search]);
            lines.push(format!("while {index} != 0u64 {step}"));
        } else {
            lines.push(format!(
                "for {index} in 0u64..{bytes}.len() {}",
                block(&[search])
            ));
        }
        lines.push(result);
        Ok(Some(block(&lines)))
    }
}
