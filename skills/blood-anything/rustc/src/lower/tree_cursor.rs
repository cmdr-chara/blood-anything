//! A unique mutable cursor descending through an ordered map entry. The
//! current node occupies the parameter's place, so every use of the cursor
//! is a use of that place. Parents wait on a stack until the scope exits.
use super::*;
use hir::intravisit::Visitor;

#[derive(Clone, Copy)]
enum Make<'tcx> {
    Default,
    Value(&'tcx Expr<'tcx>),
    Closure(&'tcx hir::Closure<'tcx>),
}

#[derive(Clone)]
pub(super) struct Step<'tcx> {
    key: &'tcx Expr<'tcx>,
    make: Make<'tcx>,
    field: String,
    stack: String,
    place: String,
    node: Ty<'tcx>,
}

struct Scan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    cursor: hir::HirId,
    node: Ty<'tcx>,
    steps: Vec<(hir::HirId, &'tcx Expr<'tcx>, Make<'tcx>, rustc_span::Symbol)>,
    uses: usize,
    valid: bool,
}

impl<'tcx> Scan<'_, '_, 'tcx> {
    fn step(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Make<'tcx>, rustc_span::Symbol)> {
        let lower = self.lower;
        let check = &lower.check;
        let E::Assign(place, value, _) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, entry, made, _) = value.kind else {
            return None;
        };
        let E::MethodCall(_, map, [key], _) = entry.kind else {
            return None;
        };
        let E::Field(base, name) = map.kind else {
            return None;
        };
        if lower.expr_local(place)? != self.cursor
            || lower.expr_local(base)? != self.cursor
            || !lower.inherent_btree_call(entry, "entry")
            || !matches!(*check.expr_ty_adjusted(value).kind(), ty::Ref(_, target, hir::Mutability::Mut) if target == self.node)
            || lower.program.types.tree_map_parts(check.expr_ty(map))?.1 != self.node
        {
            return None;
        }
        let make = match made {
            [] if lower.inherent_btree_call(value, "or_default") => Make::Default,
            [item] if lower.inherent_btree_call(value, "or_insert") => Make::Value(item),
            [make] if lower.inherent_btree_call(value, "or_insert_with") => {
                match (make.kind, check.expr_ty(make).kind()) {
                    (E::Closure(closure), _) => Make::Closure(closure),
                    (_, ty::FnDef(id, _)) if lower.tcx.is_diagnostic_item(sym::default_fn, *id) => {
                        Make::Default
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some((key, make, name.name))
    }

    // A value still borrowed from a node would follow that node when the
    // cursor moves on. Accept only uses that end in owned data.
    fn ends_owned(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let lower = self.lower;
        if !matches!(lower.tcx.parent_hir_node(expr.hir_id), hir::Node::Expr(parent) if matches!(parent.kind, E::Field(..)))
        {
            return false;
        }
        for (_, node) in lower.tcx.hir_parent_iter(expr.hir_id) {
            let hir::Node::Expr(parent) = node else {
                return false;
            };
            if let E::Assign(..) | E::AssignOp(..) | E::Binary(..) = parent.kind {
                return true;
            }
            if !matches!(
                parent.kind,
                E::Field(..) | E::MethodCall(..) | E::Index(..) | E::AddrOf(..) | E::Unary(..)
            ) {
                return false;
            }
            let borrowed = lower.check.expr_ty(parent).walk().any(|part| {
                part.as_region().is_some() || part.as_type().is_some_and(|ty| ty.is_ref())
            });
            if !matches!(parent.kind, E::Field(..) | E::Index(..)) && !borrowed {
                return true;
            }
        }
        false
    }
}

impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let Some((key, make, field)) = self.step(expr) {
            self.steps.push((expr.hir_id, key, make, field));
            self.uses += 2;
            return;
        }
        if self.lower.expr_local(expr) == Some(self.cursor) {
            self.uses += 1;
            self.valid &= self.ends_owned(expr);
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn inherent_btree_call(&self, call: &Expr<'tcx>, method: &str) -> bool {
        self.check
            .type_dependent_def_id(call.hir_id)
            .is_some_and(|id| {
                matches!(self.tcx.crate_name(id.krate).as_str(), "alloc" | "std")
                    && self.tcx.trait_of_assoc(id).is_none()
                    && self.tcx.item_name(id).as_str() == method
            })
    }

    pub(super) fn tree_cursor(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let PatKind::Binding(hir::BindingMode::MUT, cursor, _, None) = local.pat.kind else {
            return Ok(false);
        };
        let Some(init) = local.init else {
            return Ok(false);
        };
        let ty::Ref(_, node, hir::Mutability::Mut) = *self.check.expr_ty(init).kind() else {
            return Ok(false);
        };
        if !node
            .ty_adt_def()
            .is_some_and(|def| def.is_struct() && def.did().is_local())
            || !self.fixed_local(init)
            || local.els.is_some()
        {
            return Ok(false);
        }
        let mut scan = Scan {
            lower: self,
            cursor,
            node,
            steps: Vec::new(),
            uses: 0,
            valid: true,
        };
        scan.visit_block(scope);
        let Scan {
            steps, uses, valid, ..
        } = scan;
        let Some(&(_, _, _, field)) = steps.first() else {
            return Ok(false);
        };
        let root = self.expr_local(init).ok_or("tree cursor owner")?;
        let index = *self.origins.get(&root).ok_or("tree cursor parameter")?;
        if !valid
            || steps.iter().any(|step| step.3 != field)
            || self.local_use_count(scope, root) != 1
            || self.local_use_count(scope, cursor) != uses
        {
            return Err("unproved ordered map cursor use".into());
        }
        // Swapping placeholders runs extra drops, so none may be observable.
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if self.program.types.has_observable_drop(node, env) {
            return Err("ordered map cursor destructor".into());
        }
        self.derived_default(node)
            .ok_or("ordered map cursor placeholder")?;
        self.effects.mutable.insert(index);
        let place = self.expr(init)?;
        let suffix = cursor.local_id.as_u32();
        let stack = self.unique_local(format!("baParents{suffix}"));
        let parent = self.unique_local(format!("baParent{suffix}"));
        let at = self.unique_local(format!("baParentAt{suffix}"));
        let child = self.unique_local(format!("baChild{suffix}"));
        let name = self.ty(node)?;
        lines.push(format!("let {stack}: Vec<({name}, u64)> = []"));
        lines.push(format!("defer {{ while !{stack}.is_empty() {} }}", block(&[
            format!("let ({parent}, {at}) = match move (try {stack}.pop()) {{ .Ok(pair) => move pair, .Err(_) => {{ assert false }} }}"),
            format!("let {child}: {name} = std.mem.replace(mut {place}, move {parent})"),
            format!("{place}.{}[{at}].1 = move {child}", ident(field)),
        ])));
        self.bindings.insert(cursor, place.clone());
        self.aliases.insert(cursor, root);
        for (id, key, make, field) in steps {
            self.tree_steps.insert(
                id,
                Step {
                    key,
                    make,
                    field: ident(field),
                    stack: stack.clone(),
                    place: place.clone(),
                    node,
                },
            );
        }
        Ok(true)
    }

    pub(super) fn tree_cursor_step(&mut self, id: hir::HirId, step: Step<'tcx>) -> Code {
        let Step {
            key,
            make,
            field,
            stack,
            place,
            node,
        } = step;
        let suffix = id.local_id.as_u32();
        let key_ty = self.check.expr_ty(key);
        let label = self.unique_local(format!("baLabel{suffix}"));
        let at = self.unique_local(format!("baAt{suffix}"));
        let child = self.unique_local(format!("baChild{suffix}"));
        let parent = self.unique_local(format!("baParent{suffix}"));
        let map = format!("{place}.{field}");
        let (before, same) = if self.blood_ordered(key_ty) && !wide_int(key_ty) {
            (
                format!("{map}[{at}].0 < {label}"),
                format!("{map}[{at}].0 == {label}"),
            )
        } else if key_ty
            .ty_adt_def()
            .is_some_and(|def| crate::types::is_std_path_buf(self.tcx, def.did()))
            && self
                .tcx
                .sess
                .target
                .options
                .families
                .iter()
                .any(|family| family == "unix" || family == "windows")
        {
            let helper = if self.tcx.sess.target.options.families.iter().any(|family| family == "windows") {
                "baWinPathCmp"
            } else {
                "baUnixPathCmp"
            };
            self.helper(helper);
            let order = format!("{helper}({map}[{at}].0.encoded[..], {label}.encoded[..])");
            (format!("{order} < 0"), format!("{order} == 0"))
        } else {
            return Err("ordered map cursor key".into());
        };
        let name = self.ty(node)?;
        let default = self
            .derived_default(node)
            .ok_or("ordered map cursor placeholder")?;
        let mut lines = vec![format!(
            "let {label}: {} = {}",
            self.ty(key_ty)?,
            self.expr(key)?
        )];
        let eager = if let Make::Value(value) = make {
            let value = self.direct_value(value)?;
            lines.push(format!("let {child}Value: {name} = {value}"));
            Some(format!("move {child}Value"))
        } else {
            None
        };
        let end = self.unique_local(format!("baEnd{suffix}"));
        let low = self.unique_local(format!("baLow{suffix}"));
        lines.push(format!("let {low}: u64 = 0"));
        lines.push(format!("let {end}: u64 = {map}.len()"));
        lines.push(format!("let {at}: u64 = 0"));
        lines.push(format!(
            "while {low} < {end} {{\n    {at} = {low} + ({end} - {low}) / 2\n    if {before} {{ {low} = {at} + 1 }} else {{ {end} = {at} }}\n}}"
        ));
        lines.push(format!("{at} = {low}"));
        let mut vacant = Vec::new();
        let made = match make {
            Make::Default => default.clone(),
            Make::Value(_) => eager.unwrap(),
            Make::Closure(closure) => self.inline_closure_body(closure, [], &mut vacant)?,
        };
        vacant.push(format!("let {child}: {name} = {made}"));
        vacant.push(format!(
            "match (try {map}.insert({at}, (move {label}, move {child}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
        ));
        lines.push(format!(
            "if !({at} < {map}.len() && {same}) {}",
            block(&vacant)
        ));
        lines.push(format!(
            "let {child}: {name} = std.mem.replace(mut {map}[{at}].1, {default})"
        ));
        lines.push(format!(
            "let {parent}: {name} = std.mem.replace(mut {place}, move {child})"
        ));
        lines.push(format!("{stack}.push((move {parent}, {at}))"));
        Ok(block(&lines))
    }
}
