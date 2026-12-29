//! A tail-recursive walk over a single link column and an optional
//! projection of the selected node's only scalar payload.
use super::*;
use crate::program::strip_trivial_hir as strip;

impl<'tcx> LinkView<'tcx> {
    pub(crate) fn indexed(
        types: &Types<'tcx>,
        key: Key<'tcx>,
        input: Ty<'tcx>,
        argument: Option<Ty<'tcx>>,
        output: Ty<'tcx>,
    ) -> Option<(Self, String, String, Option<ty::ParamTy>)> {
        let tcx = types.tcx;
        let (header, access) = match *input.kind() {
            ty::Ref(_, header, hir::Mutability::Mut) if argument.is_some() && output.is_unit() => {
                (header, Access::Push)
            }
            ty::Ref(_, header, hir::Mutability::Mut)
                if argument.is_none() && types.option_payload(output).is_some() =>
            {
                (header, Access::Pop)
            }
            ty::Ref(_, header, hir::Mutability::Mut) if argument.is_none() && output.is_unit() => {
                (header, Access::Drain)
            }
            ty::Ref(_, header, hir::Mutability::Mut)
                if argument == Some(tcx.types.u32) && types.option_payload(output).is_some() =>
            {
                (header, Access::Remove)
            }
            _ if argument != Some(tcx.types.i32) => return None,
            ty::Ref(_, header, hir::Mutability::Not) => (header, Access::Read),
            _ if input == output
                && types.option_payload(input).is_some()
                && matches!(tcx.def_kind(key.id), DefKind::AssocFn) =>
            {
                let owner = tcx.type_of(tcx.impl_of_assoc(key.id)?);
                let header = match key.args {
                    Some(args) => owner.instantiate(tcx, args),
                    None => owner.instantiate_identity(),
                };
                (header.skip_normalization(), Access::Walk)
            }
            _ => return None,
        };
        let (view, parameter) = Self::header(types, header, access)?;
        let ty::Adt(_, args) = *header.kind() else {
            return None;
        };
        let element = args.get(0)?.as_type()?;
        if args.len() != 1 {
            return None;
        }
        let copy = match *element.kind() {
            ty::Param(p) => Some(p),
            ty::Int(_) | ty::Uint(_) | ty::Bool if !wide_int(element) => None,
            _ => return None,
        };
        let ty::Adt(node, args) = *view.node.kind() else {
            return None;
        };
        let mut fields = node
            .all_fields()
            .map(|f| f.ty(tcx, args).skip_normalization())
            .filter(|&ty| ty != view.link);
        if fields.next()? != element || fields.next().is_some() || node.has_dtor(tcx) {
            return None;
        }
        if view.pushes() || view.reclaims() {
            if (view.pushes() && argument != Some(element))
                || (matches!(view.access, Access::Pop | Access::Remove)
                    && types.option_payload(output)? != element)
                || view.columns.len() != 2
                || view.roots.len() != 2
                || !types.default_node_allocator()
            {
                return None;
            }
            return Some((view, parameter, types.blood(output).ok()?, copy));
        }
        if view.access == Access::Walk {
            return (input == view.link).then_some((view, parameter, "Option<u64>".into(), None));
        }
        let ty::Ref(_, value, hir::Mutability::Not) = *types.option_payload(output)?.kind() else {
            return None;
        };
        if value != element {
            return None;
        }
        let result = format!("Option<{}>", types.blood(element).ok()?);
        Some((view, parameter, result, copy))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // No overloaded dereference, transformed pointer, statement, call
    // through a trait, or capture in the projection.
    pub(super) fn link_field(
        &self,
        view: &LinkView<'tcx>,
        field: &'tcx Expr<'tcx>,
        binding: hir::HirId,
    ) -> Option<usize> {
        let E::Field(base, _) = field.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, raw) = base.kind else {
            return None;
        };
        let E::MethodCall(_, pointer, [], _) = raw.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(raw.hir_id)?;
        if method.is_local()
            || self.tcx.crate_name(method.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(method).is_some()
            || self.tcx.item_name(method).as_str() != "as_ptr"
            || self.expr_local(pointer)? != binding
            || self.check.expr_ty(pointer) != view.pointer
            || self.check.expr_ty(base) != view.node
            || !self.check.expr_adjustments(base).is_empty()
            || !self.check.expr_adjustments(field).is_empty()
        {
            return None;
        }
        Some(self.check.field_index(field.hir_id).as_usize())
    }

    fn walk_column(
        &self,
        view: &LinkView<'tcx>,
        tail: &'tcx Expr<'tcx>,
        start: hir::HirId,
        index: hir::HirId,
    ) -> Option<usize> {
        let E::Match(link, [empty, step], MatchSource::Normal) = tail.kind else {
            return None;
        };
        let pointer = self.some_binding(step.pat)?;
        let E::Match(at, [zero, rest], MatchSource::Normal) = step.body.kind else {
            return None;
        };
        let PatKind::Expr(pat) = zero.pat.kind else {
            return None;
        };
        let PatExprKind::Lit {
            ref lit,
            negated: false,
        } = pat.kind
        else {
            return None;
        };
        let E::Call(some, [value]) = zero.body.kind else {
            return None;
        };
        let ty::FnDef(ctor, _) = *self.check.expr_ty(some).kind() else {
            return None;
        };
        if [empty, step, zero, rest]
            .iter()
            .any(|arm| arm.guard.is_some())
            || self.expr_local(link)? != start
            || self.expr_local(at)? != index
            || !self.none_pattern(empty.pat)
            || !crate::program::loan_option_none(self.tcx, self.check.raw, empty.body)
            || !matches!(lit.node, LitKind::Int(n, _) if n.get() == 0)
            || !matches!(rest.pat.kind, PatKind::Wild)
            || !matches!(some.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(ctor), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
            || self.expr_local(value)? != pointer
        {
            return None;
        }
        let E::Call(callee, [next, decrement]) = rest.body.kind else {
            return None;
        };
        let ty::FnDef(target, args) = *self.check.expr_ty(callee).kind() else {
            return None;
        };
        let E::Binary(op, left, right) = decrement.kind else {
            return None;
        };
        if !matches!(callee.kind, E::Path(_))
            || target != self.key.id
            || args.skip_binder()
                != self
                    .key
                    .args
                    .unwrap_or_else(|| ty::GenericArgs::identity_for_item(self.tcx, target))
            || op.node != hir::BinOpKind::Sub
            || self.expr_local(left)? != index
            || !matches!(right.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == 1))
        {
            return None;
        }
        let field = self.link_field(view, strip(next), pointer)?;
        Some(view.columns.iter().position(|&i| i == field)? + 1)
    }

    pub(super) fn indexed_link_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &LinkView<'tcx>,
    ) -> Option<String> {
        let start = binding(body.params[0].pat)?;
        let index = binding(body.params[1].pat)?;
        let tail = crate::program::direct_tail(body.value)?;
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        let at = &function.params[1].0;
        let row = self.unique_local("baRow".into());
        let mut lines = view.guards(owner, &self.unique_local("baIndex".into()), &row);
        if view.access == Access::Walk {
            let column = self.walk_column(view, tail, start, index)?;
            let cursor = self.unique_local("baCursor".into());
            let count = self.unique_local("baCount".into());
            // None is checked before subtraction even for i32::MIN.
            let sub = if self.tcx.sess.overflow_checks() {
                format!("{count} - 1i32")
            } else {
                format!("{count}.wrapping_sub(1i32)")
            };
            lines.push(format!("let {cursor} = {owner}.0"));
            lines.push(format!("let {count} = {at}"));
            lines.push(format!(
                "while {cursor} is .Some({row}) {{
    if {count} == 0i32 {{ break }}
    {cursor} = {owner}.{column}[{row}]
    {count} = {sub}
}}"
            ));
            lines.push(cursor);
            return Some(block(&lines));
        }

        // Only an unchanged shared input and its unmodified index may
        // forward a snapshot. Verify the callee has the same layout.
        if let E::MethodCall(_, arg, [offset], _) | E::Call(_, [arg, offset]) = tail.kind
            && self.expr_local(arg) == Some(start)
            && self.expr_local(offset) == Some(index)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
            && !matches!(tail.kind, E::Call(fun, _) if !matches!(fun.kind, E::Path(_)))
        {
            let result = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let callee = self.program.functions.get(&call.target)?;
            return (callee.link_view.as_ref()?.access == Access::Read
                && callee.params[0].1 == function.params[0].1
                && callee.output == function.output)
                .then(|| block(&[result]));
        }

        let E::MethodCall(_, walk, [projection], _) = tail.kind else {
            return None;
        };
        let E::Call(fun, [root, offset]) = walk.kind else {
            return None;
        };
        let E::Field(base, field) = root.kind else {
            return None;
        };
        let ty::FnDef(target, args) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let E::Closure(closure) = projection.kind else {
            return None;
        };
        let mapper = self.tcx.hir_body(closure.body);
        let [param] = mapper.params else { return None };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, value) = strip(mapper.value).kind
        else {
            return None;
        };
        if !self.real_option_method(self.check.type_dependent_def_id(tail.hir_id)?, "map")
            || !matches!(fun.kind, E::Path(_))
            || !target.is_local()
            || self.expr_local(base)? != start
            || self.expr_local(offset)? != index
            || self.check.expr_ty_adjusted(base) != self.check.expr_ty(base).peel_refs()
            || self.check.expr_ty(root) != view.link
            || !view.roots.contains(&ident(field.name))
            || view
                .columns
                .contains(&self.link_field(view, value, binding(param.pat)?)?)
        {
            return None;
        }
        let key = self.call_key(target, args.skip_binder()).ok()?;
        let Some(callee) = self.program.functions.get(&key) else {
            if !key.is_original() && self.program.functions.contains_key(&Key::original(target)) {
                self.request = Some(key);
            }
            return None;
        };
        let other = callee.link_view.as_ref()?;
        let link = if key.args.is_none() {
            ty::EarlyBinder::bind(self.tcx, other.link)
                .instantiate(self.tcx, args.skip_binder())
                .skip_normalization()
        } else {
            other.link
        };
        if other.access != Access::Walk
            || link != view.link
            || callee.todo.is_some()
            || other.columns != view.columns
            || key.is_partial()
        {
            return None;
        }
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![Some(0), Some(1)],
        });
        let payload = view.columns.len() + 1;
        let mut parts = vec![format!("{owner}.0.{}", ident(field.name))];
        parts.extend((1..payload).map(|i| format!("{owner}.{i}.clone()")));
        let suffix = if key.args.is_none() && !callee.generics.is_empty() {
            let args = args.skip_binder();
            if args.len() != 1 || callee.generics.len() != 1 {
                return None;
            }
            format!("<{}>", self.ty(args.get(0)?.as_type()?).ok()?)
        } else {
            String::new()
        };
        let call = format!("{}{suffix}(({}), {at})", callee.name, parts.join(", "));
        lines.push(format!("match {call} {{ .Some({row}) => {0}.Some({owner}.{payload}[{row}]), .None => {0}.None }}", function.output));
        Some(block(&lines))
    }
}
