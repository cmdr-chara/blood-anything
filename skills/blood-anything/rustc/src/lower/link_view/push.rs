//! Insert a newly boxed node at either end of a doubly linked list.
//! The caller keeps ownership. No destructor runs during this operation.
//! Both link columns grow in declaration order, with a stable zero-based
//! identity for every previously allocated node.
use super::*;
use crate::lower::pointer_cursor::{local, statement};
use crate::program::{
    builtin_reborrow, direct_tail, loan_option_none, local_path_binding, strip_trivial_hir as strip,
};
use crate::types::owned_chain::last;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn push_link_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &LinkView<'tcx>,
    ) -> Option<String> {
        let [first, second] = body.params else {
            return None;
        };
        let root = binding(first.pat)?;
        let value = binding(second.pat)?;
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        let E::Block(block_body, None) = body.value.kind else {
            return None;
        };
        let (steps, tail) = last(block_body)?;
        if steps.is_empty() {
            let (base, arg) = match tail.kind {
                E::Call(fun, [base, arg]) if matches!(fun.kind, E::Path(_)) => (base, arg),
                E::MethodCall(_, base, [arg], _) => (base, arg),
                _ => return None,
            };
            if self.expr_local(base)? != root
                || self.expr_local(arg)? != value
                || !builtin_reborrow(self.check.expr_adjustments(base))
                || !self.check.expr_adjustments(arg).is_empty()
            {
                return None;
            }
            let result = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let target = self.program.functions.get(&call.target)?;
            return (target.link_view.as_ref()?.pushes()
                && target.params[0].1 == function.params[0].1)
                .then(|| block(&[result]));
        }
        let [create, a, b, leak, update, attach] = steps else {
            return None;
        };
        let (node, allocation) = local(create)?;
        let (pointer, some) = local(leak)?;
        self.prove_link_allocation(view, allocation, value, node, some)?;

        let header = |expr: &'tcx Expr<'tcx>| {
            let E::Field(base, field) = expr.kind else {
                return None;
            };
            (self.expr_local(base)? == root && builtin_reborrow(self.check.expr_adjustments(base)))
                .then(|| ident(field.name))
        };
        let E::AssignOp(op, length, one) = tail.kind else {
            return None;
        };
        if op.node.as_str() != "+="
            || self.check.expr_ty(length) != self.tcx.types.u32
            || self.check.type_dependent_def_id(tail.hir_id).is_some()
            || !matches!(one.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == 1))
        {
            return None;
        }
        let count = format!("{owner}.0.{}", header(length)?);
        let E::Assign(end, fresh, _) = statement(attach)?.kind else {
            return None;
        };
        let end_name = header(end)?;
        if !view.roots.contains(&end_name) || self.expr_local(fresh)? != pointer {
            return None;
        }
        let old = format!("{owner}.0.{end_name}");
        let mut inward = None;
        let mut outward = None;
        for assignment in [a, b] {
            let E::Assign(field, source, _) = statement(assignment)?.kind else {
                return None;
            };
            let E::Field(base, _) = field.kind else {
                return None;
            };
            if self.expr_local(base)? != node
                || self.check.expr_ty_adjusted(base) != view.node
                || self.check.expr_ty(base) != self.check.expr_ty(allocation)
            {
                return None;
            }
            let column = view.column(self.check.field_index(field.hir_id).as_usize())?;
            if loan_option_none(self.tcx, &self.check, source) {
                outward = Some(column);
            } else if header(source)? == end_name {
                inward = Some(column);
            } else {
                return None;
            }
        }
        let (inward, outward) = (inward?, outward?);
        if inward == outward {
            return None;
        }

        let E::Match(start, [empty, occupied], MatchSource::Normal) = statement(update)?.kind
        else {
            return None;
        };
        if header(start)? != end_name
            || empty.guard.is_some()
            || occupied.guard.is_some()
            || !self.none_pattern(empty.pat)
        {
            return None;
        }
        let E::Assign(other, new_end, _) = strip(empty.body).kind else {
            return None;
        };
        let other_name = header(other)?;
        let E::Assign(back, new_link, _) = strip(occupied.body).kind else {
            return None;
        };
        let neighbor = self.some_binding(occupied.pat)?;
        if !view.roots.contains(&other_name)
            || other_name == end_name
            || self.expr_local(new_end)? != pointer
            || self.expr_local(new_link)? != pointer
            || view.column(self.link_field(view, back, neighbor)?)? != outward
        {
            return None;
        }
        let row = self.unique_local("baRow".into());
        let fresh = self.unique_local("baNew".into());
        let mut lines = view.guards(owner, &self.unique_local("baIndex".into()), &row);
        let increment = if self.tcx.sess.overflow_checks() {
            format!("{count} + 1u32")
        } else {
            format!("{count}.wrapping_add(1u32)")
        };
        lines.extend([
            format!("let {fresh} = Option<u64>.Some({owner}.1.len())"),
            format!("{owner}.{inward}.push({old})"),
            format!("{owner}.{outward}.push(Option<u64>.None)"),
            format!("{owner}.3.push({}.clone())", function.params[1].0),
            format!("if {old} is .Some({row}) {{ {owner}.{outward}[{row}] = {fresh} }} else {{ {owner}.0.{other_name} = {fresh} }}"),
            format!("{old} = {fresh}"),
            format!("{count} = {increment}"),
        ]);
        Some(block(&lines))
    }

    fn prove_link_allocation(
        &self,
        view: &LinkView<'tcx>,
        allocation: &'tcx Expr<'tcx>,
        value: hir::HirId,
        node: hir::HirId,
        some: &'tcx Expr<'tcx>,
    ) -> Option<()> {
        let E::Call(allocate, [init]) = allocation.kind else {
            return None;
        };
        let E::Call(make, [arg]) = init.kind else {
            return None;
        };
        let E::Call(wrap, [raw]) = some.kind else {
            return None;
        };
        let E::Call(leak, [boxed]) = raw.kind else {
            return None;
        };
        let ty::Adt(def, args) = *self.check.expr_ty(allocation).kind() else {
            return None;
        };
        if !def.is_box()
            || !self.program.types.global_allocator(args)
            || args.type_at(0) != view.node
            || self.check.expr_ty(init) != view.node
            || self.expr_local(arg)? != value
            || self.expr_local(boxed)? != node
            || self.check.expr_ty(boxed) != self.check.expr_ty(allocation)
            || self.check.expr_ty(some) != view.link
            || !matches!(make.kind, E::Path(_))
            || !matches!(wrap.kind, E::Path(_))
            || ![allocation, init, arg, some, raw, boxed]
                .iter()
                .all(|e| self.check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        self.box_operation(allocate, def, "new")?;
        self.box_operation(leak, def, "into_raw")?;
        let ty::FnDef(id, _) = *self.check.expr_ty(wrap).kind() else {
            return None;
        };
        let implementation = self.tcx.impl_of_assoc(id)?;
        if self.tcx.trait_of_assoc(id).is_some()
            || self.tcx.item_name(id).as_str() != "new"
            || self
                .tcx
                .type_of(implementation)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()?
                != view.pointer.ty_adt_def()?
        {
            return None;
        }

        // Inline only a literal that stores the unchanged argument and
        // initializes both links to None, with no dropped temporaries.
        let ty::FnDef(ctor, _) = *self.check.expr_ty(make).kind() else {
            return None;
        };
        if self.tcx.trait_of_assoc(ctor).is_some() {
            return None;
        }
        let body = self.tcx.hir_maybe_body_owned_by(ctor.as_local()?)?;
        let [param] = body.params else { return None };
        let check = self.tcx.typeck_body(body.id());
        let literal = direct_tail(body.value)?;
        let E::Struct(_, fields, hir::StructTailExpr::None) = literal.kind else {
            return None;
        };
        if fields.len() != 3 || check.expr_ty(literal).ty_adt_def()? != view.node.ty_adt_def()? {
            return None;
        }
        for field in fields {
            if !check.expr_adjustments(field.expr).is_empty() {
                return None;
            }
            if view
                .columns
                .contains(&check.field_index(field.hir_id).as_usize())
            {
                if !loan_option_none(self.tcx, check, field.expr) {
                    return None;
                }
            } else if local_path_binding(check, field.expr)? != binding(param.pat)? {
                return None;
            }
        }
        Some(())
    }
}
