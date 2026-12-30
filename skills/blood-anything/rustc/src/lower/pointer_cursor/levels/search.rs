//! Search descends the supplied levels. Keep the active count separate
//! from the header's capacity and check each index at its point of use.
use super::*;

pub(crate) struct LevelSearch<'tcx> {
    rows: LevelRows<'tcx>,
    layout: String,
    height: String,
}

impl<'tcx> LevelSearch<'tcx> {
    pub(in crate::lower) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [owner, key] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, collection, hir::Mutability::Not) = *owner.kind() else {
            return None;
        };
        let ty::Ref(_, value, hir::Mutability::Not) = *types.option_payload(sig.output())?.kind()
        else {
            return None;
        };
        let rows = LevelRows::input(types, collection, None)?;
        if [*key, value] != rows.payloads {
            return None;
        }
        let ty::Adt(def, args) = *collection.kind() else {
            return None;
        };
        // The snapshot contract uses the first usize field of the header.
        // Reject any read of another counter, e.g. capacity.
        let height = def.all_fields().find(|field| {
            field.ty(types.tcx, args).skip_normalization() == types.tcx.types.usize
        })?;
        Some(Self {
            layout: format!("(u64, Vec<{}>, u64)", rows.node),
            rows,
            height: ident(height.name),
        })
    }

    pub(in crate::lower) fn signature(&self) -> (&str, [Ty<'tcx>; 2]) {
        (&self.layout, self.rows.payloads)
    }
}

fn single<'tcx>(expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let E::Block(block, None) = expr.kind else {
        return Some(expr);
    };
    let ([], step) = last(block)? else {
        return None;
    };
    Some(step)
}

fn zero(expr: &Expr<'_>) -> bool {
    matches!(expr.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == 0))
}

impl<'tcx> Lower<'_, 'tcx> {
    // Both key tests must compare Option<&K> to Some(&query) through Ord.
    fn level_comparison(
        &self,
        expr: &'tcx Expr<'tcx>,
        query: hir::HirId,
        variant: &str,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::Match(call, [hit, miss], MatchSource::Normal) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, key, [rhs], _) = call.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, some) = rhs.kind else {
            return None;
        };
        let E::Call(ctor, [arg]) = some.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, value) = arg.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(ctor).kind() else {
            return None;
        };
        let PatKind::Expr(pattern) = hit.pat.kind else {
            return None;
        };
        let PatExprKind::Path(ref path) = pattern.kind else {
            return None;
        };
        let arm = self.check.qpath_res(path, pattern.hir_id).opt_def_id()?;
        let ordering = self.check.expr_ty(call).ty_adt_def()?;
        if !self
            .tcx
            .is_diagnostic_item(sym::Ord, self.tcx.trait_of_assoc(method)?)
            || self.tcx.item_name(method).as_str() != "cmp"
            || !matches!(ctor.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionSome)
            || self.expr_local(value)? != query
            || !self.check.expr_adjustments(value).is_empty()
            || !ordering
                .variants()
                .iter()
                .any(|v| v.ctor_def_id() == Some(arm) && v.name.as_str() == variant)
            || hit.guard.is_some()
            || miss.guard.is_some()
            || !matches!(miss.pat.kind, PatKind::Wild)
        {
            return None;
        }
        Some((key, single(hit.body)?, single(miss.body)?))
    }

    fn level_index(
        &self,
        load: &'tcx Expr<'tcx>,
        cursor: hir::HirId,
        rows: &LevelRows<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::Index(vector, index, _) = load.kind else {
            return None;
        };
        let E::Field(reference, field) = vector.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, node) = reference.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, base) = node.kind else {
            return None;
        };
        (self.expr_local(base)? == cursor
            && self.check.expr_ty(base) == rows.pointer
            && self.check.expr_ty(index) == self.tcx.types.usize
            && ident(field.name) == rows.links)
            .then_some(index)
    }

    fn level_null_branch(
        &self,
        test: &'tcx Expr<'tcx>,
        cursor: hir::HirId,
        rows: &LevelRows<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::If(cond, yes, None) = test.kind else {
            return None;
        };
        self.raw_null_test(strip(cond), cursor, rows.pointer)?;
        single(yes)
    }

    fn level_descent(
        &self,
        walk: &'tcx Expr<'tcx>,
        view: &LevelSearch<'tcx>,
        owner: hir::HirId,
        query: hir::HirId,
        cursor: hir::HirId,
    ) -> Option<String> {
        let E::Match(head, [outer], MatchSource::ForLoopDesugar) = strip(walk).kind else {
            return None;
        };
        let E::Call(_, [rev]) = head.kind else {
            return None;
        };
        let E::MethodCall(_, range, [], _) = rev.kind else {
            return None;
        };
        let E::Struct(_, [start, end], hir::StructTailExpr::None) = range.kind else {
            return None;
        };
        let E::Field(base, height) = end.expr.kind else {
            return None;
        };
        let def = self.check.expr_ty(range).ty_adt_def()?;
        if !self.iterator_method(rev, "rev")
            || !self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
            || start.ident.name.as_str() != "start"
            || !zero(start.expr)
            || end.ident.name.as_str() != "end"
            || self.expr_local(base)? != owner
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || ident(height.name) != view.height
        {
            return None;
        }
        let E::Loop(levels, _, LoopSource::ForLoop, _) = outer.body.kind else {
            return None;
        };
        let (_, some) = Self::for_loop_step(levels).ok()?;
        let PatKind::Struct(_, [level], _) = some.pat.kind else {
            return None;
        };
        let inner = single(some.body)?;
        let E::Loop(scan, _, LoopSource::Loop, _) = inner.kind else {
            return None;
        };
        let ([read, test, borrow], branch) = last(scan)? else {
            return None;
        };
        let (next, load) = local(read)?;
        let rows = &view.rows;
        let index = self.level_index(load, cursor, rows)?;
        let E::Continue(skip) = self.level_null_branch(statement(test)?, next, rows)?.kind else {
            return None;
        };
        let (key, field) = local(borrow)?;
        let (lhs, hit, miss) = self.level_comparison(branch, query, "Less")?;
        let E::Assign(place, value, _) = hit.kind else {
            return None;
        };
        let E::Break(stop, None) = miss.kind else {
            return None;
        };
        if self.expr_local(index)? != binding(level.pat)?
            || skip.target_id.ok()? != outer.body.hir_id
            || stop.target_id.ok()? != inner.hir_id
            || self.expr_local(lhs)? != key
            || self.expr_local(place)? != cursor
            || self.expr_local(value)? != next
        {
            return None;
        }
        self.level_payload(field, next, rows.payloads[0])
    }

    pub(in crate::lower) fn level_search(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &LevelSearch<'tcx>,
        owner: hir::HirId,
        query: hir::HirId,
    ) -> Option<String> {
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let ([init], tail) = last(outer)? else {
            return None;
        };
        let (cursor, root) = local(init)?;
        let E::Field(base, header) = root.kind else {
            return None;
        };
        let rows = &view.rows;
        if self.expr_local(base)? != owner
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || ident(header.name) != rows.root
            || !self.blood_ordered(rows.payloads[0])
        {
            return None;
        }
        let E::Block(scan, None) = tail.kind else {
            return None;
        };
        let ([walk, advance, test], branch) = last(scan)? else {
            return None;
        };
        let key = self.level_descent(statement(walk)?, view, owner, query, cursor)?;
        let E::Assign(place, load, _) = statement(advance)?.kind else {
            return None;
        };
        let E::Ret(Some(null)) = self.level_null_branch(statement(test)?, cursor, rows)?.kind
        else {
            return None;
        };
        let (lhs, hit, miss) = self.level_comparison(branch, query, "Equal")?;
        let E::Ret(Some(field)) = hit.kind else {
            return None;
        };
        let E::Ret(Some(none)) = miss.kind else {
            return None;
        };
        if self.expr_local(place)? != cursor
            || !zero(self.level_index(load, cursor, rows)?)
            || !loan_option_none(self.tcx, self.check.raw, null)
            || !loan_option_none(self.tcx, self.check.raw, none)
            || self.level_payload(lhs, cursor, rows.payloads[0])? != key
        {
            return None;
        }
        let value = self.level_payload(field, cursor, rows.payloads[1])?;
        let function = &self.program.functions[&self.key];
        let name = &function.params[0].0;
        let target = &function.params[1].0;
        let output = &function.output;
        let mut lines = self.validate_levels(name, &rows.links);
        let at = self.unique_local("baCurrent".into());
        let level = self.unique_local("baHeight".into());
        let next = self.unique_local("baNext".into());
        let found = self.unique_local("baFound".into());
        let links = format!("{name}.1[{at} - 1u64].{}", rows.links);
        let row = format!("{name}.1[{next} - 1u64]");
        // None sorts before Some(query). A null pointer ends only this
        // level, and lowering the level never resets the current node.
        let step = block(&[
            format!("let {next} = {links}[{level}]"),
            format!("if {next} == 0u64 {{ break }}"),
            format!("if {row}.{key} is .Some({found}) {{ if !({found} < {target}) {{ break }} }}"),
            format!("{at} = {next}"),
        ]);
        let descent = block(&[format!("{level} -= 1u64"), format!("while true {step}")]);
        lines.extend([
            format!("let {at} = {name}.0"),
            format!("let {level} = {name}.2"),
            format!("while {level} > 0u64 {descent}"),
            format!("let {next} = {links}[0]"),
            format!("if {next} == 0u64 {{ return {output}.None }}"),
            format!("if {row}.{key} is .Some({found}) {{ if {found} == {target} {{ return {row}.{value} }} }}"),
            format!("{output}.None"),
        ]);
        Some(block(&lines))
    }
}
