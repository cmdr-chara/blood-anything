//! Sum and Product are implemented on the result type. Even when the
//! sequence is nonempty they may read only a prefix, or use a custom
//! fold. Keep the unconsumed iterator alongside the leading element.
use super::*;
use rustc_span::Symbol;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn once_chain_reduction(
        &mut self,
        call: &'tcx Expr<'tcx>,
        chain: &'tcx Expr<'tcx>,
        name: &str,
    ) -> Option<Code> {
        let operation = match name {
            "sum" => "BaChainSum",
            "product" => "BaChainProduct",
            _ => return None,
        };
        let E::MethodCall(_, head, [tail], _) = chain.kind else {
            return None;
        };
        let E::Call(fun, [first]) = head.kind else {
            return None;
        };
        let ty::FnDef(once, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        let item = self.check.expr_ty(first);
        let source = self.check.expr_ty(tail);
        let output = self.check.expr_ty(call);
        if !self.key.is_original()
            || !self.iterator_method(call, name)
            || !self.iterator_method(chain, "chain")
            || once.is_local()
            || !matches!(
                tcx.def_path_str(once).as_str(),
                "std::iter::once" | "core::iter::once" | "core::iter::sources::once::once"
            )
            || !matches!(fun.kind, E::Path(_))
            || !matches!(output.kind(), ty::Param(_))
            || !matches!(source.kind(), ty::Param(_))
            || self.expr_local(tail).is_none()
            || self.expr_local(first).is_none()
            || [head, tail, first, chain]
                .iter()
                .any(|e| !self.check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        let owner = tcx.lang_items().iterator_trait()?;
        let assoc = tcx.get_diagnostic_item(sym::IteratorItem)?;
        if self.normalized_item(assoc, source)? != tcx.erase_and_anonymize_regions(item) {
            return None;
        }
        let next = tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|i| i.name().as_str() == "next")?
            .def_id;
        let iterator = self.iterator_next_witness(owner, next);
        self.method_witnesses.push((
            Symbol::intern(operation),
            tcx.mk_args(&[output.into(), item.into(), source.into()]),
        ));
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        declarations.insert(
            "BaOnceChain".into(),
            format!("pub struct BaOnceChain<A, I> {{ first: Option<A>, rest: I }}

pub fn baOnceChainNext<A: std.Storable, I: {iterator}<A>>(mut chain: BaOnceChain<A, I>) -> Option<A> {{
    match move chain.first {{
        .Some(value) => {{ chain.first = .None; .Some(value) }},
        .None => {{ chain.first = .None; {iterator}.next(mut chain.rest) }}
    }}
}}"),
        );
        declarations.insert(
            operation.into(),
            format!(
                "pub trait {operation}<A, I> {{
    fn {name}(move chain: BaOnceChain<A, I>) -> Self
}}"
            ),
        );
        drop(declarations);
        Some((|| {
            let first = self.value(first)?;
            let rest = self.value(tail)?;
            Ok(format!(
                "{operation}.{name}<{}>(move BaOnceChain<{}, {}> {{ first: .Some({first}), rest: move {rest} }})",
                self.ty(output)?,
                self.ty(item)?,
                self.ty(source)?
            ))
        })())
    }

    // A chain with a borrowed tail cannot be stored as an owned iterator.
    // Pass both parts to the consuming method witness. Only an immediate
    // use is eligible, so the move and the borrow retain their ordering.
    pub(super) fn prefixed_collect(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Option<Code> {
        let chain = local.init?;
        let E::MethodCall(_, head, [tail], _) = chain.kind else {
            return None;
        };
        let E::Call(fun, [first]) = head.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cursor) = tail.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return None;
        };
        let StmtKind::Semi(stmt) = b.stmts.get(index + 1)?.kind else {
            return None;
        };
        let E::Assign(dest, call, _) = stmt.kind else {
            return None;
        };
        let E::Call(callee, [arg]) = call.kind else {
            return None;
        };
        let ty::FnDef(method, site) = *self.check.expr_ty(callee).kind() else {
            return None;
        };
        let ty::FnDef(once, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        let tr = tcx.trait_of_assoc(method)?;
        let site = site.skip_binder();
        if local.els.is_some()
            || site.len() != 2
            || site[1].as_type()? != self.check.expr_ty(chain)
            || tcx.defaultness(method).has_value()
            || track_caller(tcx, method)
            || !self.iterator_method(chain, "chain")
            || once.is_local()
            || !matches!(
                tcx.def_path_str(once).as_str(),
                "std::iter::once" | "core::iter::once" | "core::iter::sources::once::once"
            )
            || !matches!(fun.kind, E::Path(_))
            || !matches!(callee.kind, E::Path(_))
            || !self.local_field_place(cursor)
            || !self.local_field_place(dest)
            || self.expr_local(first).is_none()
            || self.expr_local(arg) != Some(key)
            || [head, tail, first, chain, arg, call]
                .iter()
                .any(|e| !self.check.expr_adjustments(e).is_empty())
            || !crate::program::only_borrow_uses(
                tcx.hir_body_owned_by(self.id.expect_local()),
                key,
                &HashSet::from([arg.hir_id]),
            )
        {
            return None;
        }
        let result = self.borrowed_iterator_method(tr, method, &[tail], site, Some(first))?;
        Some(result.and_then(|result| {
            self.expr_substitutions.insert(call.hir_id, result);
            let line = self.expr(stmt);
            self.expr_substitutions.remove(&call.hir_id);
            line
        }))
    }
}
