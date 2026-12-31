//! A unique mutable cursor can descend through a boxed map entry. The
//! current map occupies the parameter's field. Ancestors are inaccessible
//! until this scope exits, when we rebuild the path in reverse order.
use super::*;
use hir::intravisit::Visitor;

#[derive(Clone, Copy)]
enum Operation<'tcx> {
    Descend(&'tcx Expr<'tcx>, &'tcx hir::Closure<'tcx>),
    Insert(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>),
}

#[derive(Clone)]
pub(super) struct Step<'tcx> {
    operation: Operation<'tcx>,
    stack: String,
    map: String,
    node: String,
    field: String,
}

struct Scan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    cursor: hir::HirId,
    node: Ty<'tcx>,
    map: Ty<'tcx>,
    steps: Vec<(hir::HirId, Operation<'tcx>)>,
}

impl<'tcx> Scan<'_, '_, 'tcx> {
    fn receiver(&self, field: &Expr<'tcx>) -> bool {
        matches!(field.kind, E::Field(base, _) if self.lower.expr_local(base) == Some(self.cursor)
            && self.lower.check.expr_ty_adjusted(base) == self.node
            && self.lower.check.expr_ty(field) == self.map)
    }

    fn operation(&self, expr: &'tcx Expr<'tcx>) -> Option<Operation<'tcx>> {
        let lower = self.lower;
        let check = &lower.check;
        if let E::MethodCall(_, field, [key, value], _) = expr.kind
            && self.receiver(field)
            && self.lower.inherent_std_call(expr, "insert")
            && let hir::Node::Stmt(stmt) = lower.tcx.parent_hir_node(expr.hir_id)
            && matches!(stmt.kind, StmtKind::Semi(_))
        {
            return Some(Operation::Insert(key, value));
        }
        let E::Assign(place, value, _) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, entry, [make], _) = value.kind else {
            return None;
        };
        let E::MethodCall(_, field, [key], _) = entry.kind else {
            return None;
        };
        let E::Closure(closure) = make.kind else {
            return None;
        };
        // Only standard &mut Box<Node> -> &mut Node coercion is erased.
        if lower.expr_local(place)? != self.cursor
            || !self.receiver(field)
            || !self.lower.inherent_std_call(entry, "entry")
            || !self.lower.inherent_std_call(value, "or_insert_with")
            || check.expr_ty_adjusted(value) != check.expr_ty(place)
            || !matches!(*check.expr_ty(value).kind(), ty::Ref(_, boxed, hir::Mutability::Mut)
                if lower.program.types.boxed_value(boxed) == Some(self.node))
            || lower
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|capture| !capture.is_by_ref())
        {
            return None;
        }
        Some(Operation::Descend(key, closure))
    }
}

impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let Some(step) = self.operation(expr) {
            // No use inside a key, value, or closure is covered by this
            // step. The complete local use count below includes captures.
            self.steps.push((expr.hir_id, step));
            return;
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn inherent_std_call(&self, call: &Expr<'tcx>, method: &str) -> bool {
        self.check
            .type_dependent_def_id(call.hir_id)
            .is_some_and(|id| {
                !id.is_local()
                    && self.tcx.crate_name(id.krate).as_str() == "std"
                    && self.tcx.trait_of_assoc(id).is_none()
                    && self.tcx.item_name(id).as_str() == method
            })
    }

    pub(super) fn boxed_map_field(
        &self,
        node: Ty<'tcx>,
    ) -> Option<(Ty<'tcx>, Ty<'tcx>, rustc_span::Symbol)> {
        let ty::Adt(def, args) = *node.kind() else {
            return None;
        };
        if !def.is_struct() || !def.did().is_local() || def.has_dtor(self.tcx) || !args.is_empty() {
            return None;
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let map = field.ty(self.tcx, args).skip_normalization();
        let ty::Adt(_, params) = *map.kind() else {
            return None;
        };
        let types = &self.program.types;
        if !types.concrete_hash_map(map)
            || types.boxed_value(params.type_at(1)) != Some(node)
            || self.tcx.visibility(field.did).is_public()
        {
            return None;
        }
        let key = params.type_at(0);
        super::map_tree::scalar(key).then_some((map, key, field.name))
    }

    pub(super) fn map_cursor(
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
        let Some((map, key, field)) = self.boxed_map_field(node) else {
            return Ok(false);
        };
        if !self.fixed_local(init)
            || local.els.is_some()
            || self.check.pat_ty(local.pat) != self.check.expr_ty(init)
        {
            return Ok(false);
        }
        let root = self.expr_local(init).ok_or("map cursor owner")?;
        let index = *self.origins.get(&root).ok_or("map cursor parameter")?;
        let mut scan = Scan {
            lower: self,
            cursor,
            node,
            map,
            steps: Vec::new(),
        };
        scan.visit_block(scope);
        let steps = scan.steps;
        let descents = steps
            .iter()
            .filter(|(_, op)| matches!(op, Operation::Descend(..)))
            .count();
        if descents == 0
            || self.local_use_count(scope, root) != 1
            || self.local_use_count(scope, cursor) != steps.len() + descents
        {
            return Err("unproved recursive map cursor use".into());
        }

        self.effects.mutable.insert(index);
        let field = ident(field);
        let place = format!("{}.{field}", self.expr(init)?);
        let stack = self.unique_local("baParents".into());
        let parent = self.unique_local("baParent".into());
        let label = self.unique_local("baLabel".into());
        let branch = self.unique_local("baBranch".into());
        let name = self.ty(node)?;
        lines.push(format!(
            "let {stack}: Vec<({}, {})> = []",
            self.ty(map)?,
            self.ty(key)?
        ));
        let restore = block(&[
            format!(
                "let ({parent}, {label}) = match (try {stack}.pop()) {{ .Ok(pair) => pair, .Err(_) => {{ assert false }} }}"
            ),
            format!("let {branch} = std.mem.replace(mut {place}, {parent})"),
            format!("{place}.insert({label}, std.Box.new({name} {{ {field}: {branch} }}))"),
        ]);
        lines.push(format!("defer {{ while !{stack}.is_empty() {restore} }}"));
        for (id, operation) in steps {
            self.map_steps.insert(
                id,
                Step {
                    operation,
                    stack: stack.clone(),
                    map: place.clone(),
                    node: name.clone(),
                    field: field.clone(),
                },
            );
        }
        Ok(true)
    }

    pub(super) fn map_step(&mut self, step: Step<'tcx>) -> Code {
        let Step {
            operation,
            map,
            stack,
            node,
            field,
        } = step;
        let label = self.unique_local("baLabel".into());
        let key = match operation {
            Operation::Insert(key, _) | Operation::Descend(key, _) => key,
        };
        let mut lines = vec![format!(
            "let {label}: {} = {}",
            self.ty(self.check.expr_ty(key))?,
            self.expr(key)?
        )];
        match operation {
            Operation::Insert(_, value) => {
                let item = self.direct_value(value)?;
                lines.push(format!("{map}.insert({label}, {item})"));
            }
            Operation::Descend(_, make) => {
                let default = self.inline_closure_body(make, [], &mut lines)?;
                let next = self.unique_local("baNext".into());
                let parent = self.unique_local("baParent".into());
                // Replace only the value on a hit, keeping the key in
                // place. The vacant path alone evaluates the initializer.
                let empty = format!("std.Box.new({node} {{ {field}: Map.new() }})");
                let occupied = format!(
                    "match move {map}.replace({label}, {empty}) {{ .Some(boxed) => boxed, .None => {{ assert false }} }}"
                );
                lines.push(format!(
                    "let {next} = if {map}.contains({label}) {{ {occupied} }} else {{ {default} }}"
                ));
                let child = self.unique_local("baChild".into());
                lines.push(format!("let {child} = {next}.take()"));
                lines.push(format!(
                    "let {parent} = std.mem.replace(mut {map}, {child}.{field})"
                ));
                lines.push(format!("{stack}.push(({parent}, {label}))"));
            }
        }
        Ok(block(&lines))
    }
}
