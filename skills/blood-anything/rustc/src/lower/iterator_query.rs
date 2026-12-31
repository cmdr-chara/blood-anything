//! An iterator can override any and collect. Keep the receiver's operation
//! and the predicate separate, including the shared loan made by Borrow.
use super::*;
use rustc_span::Symbol;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn query_any(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let ty::Ref(_, iter, hir::Mutability::Mut) = *self.check.expr_ty(receiver).kind() else {
            return None;
        };
        let E::Closure(closure) = predicate.kind else {
            return None;
        };
        if !self.key.is_original()
            || !self.iterator_method(call, "any")
            || !matches!(iter.kind(), ty::Param(_))
            || self.parameter_index(receiver).is_none()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || self.check.node_args(call.hir_id).type_at(0) != iter
        {
            return None;
        }
        let body = tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
            return None;
        };
        let test = crate::program::strip_trivial_hir(body.value);
        let E::Binary(op, left, query) = test.kind else {
            return None;
        };
        let E::MethodCall(_, value, [], _) = left.kind else {
            return None;
        };
        let ty::Ref(_, q, hir::Mutability::Not) = *self.check.expr_ty(query).kind() else {
            return None;
        };
        let equals = self.check.type_dependent_def_id(test.hir_id)?;
        let equality = tcx.trait_of_assoc(equals)?;
        let borrow = self.check.type_dependent_def_id(left.hir_id)?;
        let item = self.normalized_item(tcx.get_diagnostic_item(sym::IteratorItem)?, iter)?;
        if op.node != hir::BinOpKind::Eq
            || !tcx.is_lang_item(equality, crate::LangItem::PartialEq)
            || !tcx.param_env(self.id).caller_bounds().any(|clause| {
                clause.as_trait_clause().is_some_and(|bound| {
                    let bound = bound.skip_binder();
                    bound.def_id() == equality
                        && bound.self_ty() == q
                        && bound.trait_ref.args.type_at(1) == q
                })
            })
            || !tcx.is_diagnostic_item(sym::Borrow, tcx.trait_of_assoc(borrow)?)
            || self.expr_local(value) != Some(binding)
            || self.parameter_index(query).is_none()
            || !matches!(q.kind(), ty::Param(_))
            || !matches!(item.kind(), ty::Alias(..) | ty::Param(_))
            || self.check.expr_ty(value) != item
            || self.check.node_args(left.hir_id).type_at(0) != item
            || self.check.node_args(left.hir_id).type_at(1) != q
            || self.check.expr_ty(left) != self.check.expr_ty(query)
            || ![value, query, left]
                .iter()
                .all(|e| crate::program::builtin_reborrow(self.check.expr_adjustments(e)))
            || !self.check.expr_adjustments(predicate).is_empty()
        {
            return None;
        }
        let eq = self.same_type_eq_witness(equality)?;
        for (name, owner, code) in [
            (
                "BaIteratorAny",
                iter,
                "pub trait BaIteratorAny<A> {
    fn any(mut iter: Self, predicate: (move A) -> bool) -> bool
}",
            ),
            (
                "BaBorrowQuery",
                q,
                "pub trait BaBorrowQuery<A> {
    fn borrow(item: A) -> view Self from { item }
}",
            ),
        ] {
            self.method_witnesses.push((
                Symbol::intern(name),
                tcx.mk_args(&[owner.into(), item.into()]),
            ));
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert(name.into(), code.into());
        }
        Some((|| {
            let item = self.ty(item)?;
            let q = self.ty(q)?;
            let it = self.expr(receiver)?;
            let query = self.expr(query)?;
            let x = self.unique_local("baSearchItem".into());
            Ok(format!(
                "BaIteratorAny.any(mut {it}, {{ (move {x}: {item}) -> bool => {eq}.eq<{q}>(BaBorrowQuery.borrow<{q}>({x}), {query}) }})"
            ))
        })())
    }

    // The Rust result collection operation belongs to the iterator, not
    // to T or E. Passing the owned iterator lets an override decide when
    // to poll, and lets the destination stop before any later error.
    pub(super) fn collect_result(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let iter = self.check.expr_ty(receiver);
        let output = self.check.expr_ty(call);
        if !self.key.is_original()
            || !self.iterator_method(call, "collect")
            || !matches!(iter.kind(), ty::Param(_))
            || !self.check.expr_adjustments(receiver).is_empty()
            || self.parameter_index(receiver).is_none()
            || !self.program.functions[&self.key].error_value
            || self.check.node_args(call.hir_id).type_at(0) != iter
        {
            return None;
        }
        let item = self.normalized_item(tcx.get_diagnostic_item(sym::IteratorItem)?, iter)?;
        let (source, error) = result_parts(tcx, item)?;
        let (target, out_error) = result_parts(tcx, output)?;
        if error != out_error
            || ![source, target, error]
                .iter()
                .all(|t| matches!(t.kind(), ty::Param(_)))
        {
            return None;
        }
        self.method_witnesses.push((
            Symbol::intern("BaIteratorCollect"),
            tcx.mk_args(&[iter.into(), item.into(), output.into()]),
        ));
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaIteratorCollect".into(),
            "pub trait BaIteratorCollect<A, B> {\n    fn collect(move iter: Self) -> B\n}".into(),
        );
        self.std_results.insert(call.hir_id);
        Some(
            self.value(receiver)
                .map(|it| format!("BaIteratorCollect.collect(move {it})")),
        )
    }
}
