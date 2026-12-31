//! A Successors cursor consists of the next optional value and a callback.
//! For inert copyable states and shared primitive captures the standard Clone
//! implementation copies both without observing or advancing the cursor.
use super::*;

pub(super) struct Successors {
    seed: String,
    advance: String,
    ty: String,
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn successor_binding(
        &mut self,
        local: &'tcx hir::LetStmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(init) = local.init else {
            return Ok(false);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let E::Call(fun, [first, callback]) = init.kind else {
            return Ok(false);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(false);
        };
        if local.els.is_some()
            || !matches!(fun.kind, E::Path(_))
            || self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "successors"
            || !self.check.expr_adjustments(init).is_empty()
        {
            return Ok(false);
        }
        let ty::Adt(def, args) = self.check.expr_ty(first).kind() else {
            return Ok(false);
        };
        let E::Closure(closure) = callback.kind else {
            return Ok(false);
        };
        let scalar = |t: Ty<'tcx>| t.is_integral() && !wide_int(t);
        let item = args.type_at(0);
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            || !(scalar(item)
                || matches!(item.kind(), ty::Tuple(parts) if parts.iter().all(scalar)))
            || !self.check.expr_adjustments(first).is_empty()
            || self
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|capture| {
                    !matches!(
                        capture.info.capture_kind,
                        ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
                    ) || !capture.place.projections.is_empty()
                        || !scalar(self.check.instantiate(capture.place.base_ty))
                })
        {
            return Err("unproven successors state or capture".into());
        }
        let n = init.hir_id.local_id.as_u32();
        let seed = self.unique_local(format!("baSeed{n}"));
        let ty = self.ty(item)?;
        lines.push(format!("let {seed}: Option<{ty}> = {}", self.value(first)?));
        let advance = self.closure_literal(callback, None)?;
        self.helper("baSuccessor");
        self.successors
            .insert(key, Successors { seed, advance, ty });
        Ok(true)
    }

    // Successors::next computes the successor *before* yielding the item.
    // Copying the optional state here keeps a cloned cursor independent.
    pub(super) fn successor_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        binder: &str,
    ) -> bool {
        let (base, cloned) = if let E::MethodCall(_, recv, [], _) = source.kind
            && self
                .check
                .type_dependent_def_id(source.hir_id)
                .is_some_and(|id| Some(id) == self.tcx.lang_items().clone_fn())
        {
            (recv, true)
        } else {
            (source, false)
        };
        let Some(id) = self.expr_local(base) else {
            return false;
        };
        let Some(cursor) = self.successors.get(&id) else {
            return false;
        };
        let n = source.hir_id.local_id.as_u32();
        let next = self.unique_local(format!("baNext{n}"));
        let value = self.unique_local(format!("baPresent{n}"));
        setup.push(format!("let {next} = {}.clone()", cursor.seed));
        steps.push(format!(
            "let {binder} = match {next} {{ .Some({value}) => {value}, .None => break }}"
        ));
        steps.push(format!(
            "{next} = baSuccessor<{}>({binder}, {})",
            cursor.ty, cursor.advance
        ));
        if !cloned {
            self.successors.remove(&id);
        }
        true
    }

    pub(super) fn successor_sum(
        &mut self,
        call: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, outer, [mapper], _) = recv.kind else {
            return Ok(None);
        };
        let out = self.check.expr_ty(call);
        if !self.iterator_method(recv, "map")
            || !matches!(mapper.kind, E::Closure(_))
            || !out.is_integral()
            || wide_int(out)
            || !self.check.expr_adjustments(outer).is_empty()
            || super::iter::recv_item(
                self.tcx,
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                self.check.expr_ty(recv),
            ) != Some(out)
        {
            return Ok(None);
        }
        let n = call.hir_id.local_id.as_u32();
        let item = self.unique_local(format!("baItem{n}"));
        let sum = self.unique_local(format!("baSum{n}"));
        let mut setup = Vec::new();
        let mut steps = Vec::new();
        if !self.successor_loop(outer, &mut setup, &mut steps, &item) {
            return Ok(None);
        }
        let mapped = self.iterator_callback(mapper, &[&item], &mut setup)?;
        setup.push(format!("let {sum}: {} = 0", self.ty(out)?));
        steps.push(format!("{sum} += {mapped}"));
        setup.push(format!("loop {}", block(&steps)));
        setup.push(sum);
        Ok(Some(block(&setup)))
    }

    // RangeFrom::next advances before a predicate can examine its item,
    // including the overflow at the maximum value of the integer type.
    pub(super) fn range_from_find(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let ty::Adt(def, args) = self.check.expr_ty(recv).kind() else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::RangeFrom)
            || !matches!(predicate.kind, E::Closure(_))
        {
            return Ok(None);
        }
        let E::Struct(_, [field], hir::StructTailExpr::None) = recv.kind else {
            return Ok(None);
        };
        let item = args.type_at(0);
        if !item.is_integral() || wide_int(item) {
            return Ok(None);
        }
        let n = recv.hir_id.local_id.as_u32();
        let next = self.unique_local(format!("baNext{n}"));
        let value = self.unique_local(format!("baItem{n}"));
        let mut lines = vec![format!(
            "let {next}: {} = {}",
            self.ty(item)?,
            self.expr(field.expr)?
        )];
        let test = self.iterator_callback(predicate, &[&value], &mut lines)?;
        let add = if self.tcx.sess.overflow_checks() {
            format!("{next} += 1")
        } else {
            format!("{next} = {next}.wrapping_add(1)")
        };
        lines.push(format!(
            "loop {{\nlet {value} = {next}\n{add}\nif {test} {{ break }}\n}}"
        ));
        // Rust's RangeFrom has no terminal state.
        lines.push(format!(
            "Option<{}>.Some({next}.wrapping_sub(1))",
            self.ty(item)?
        ));
        Ok(Some(block(&lines)))
    }
}
