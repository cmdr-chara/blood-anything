//! Private recursive maps are stored as parallel vectors. Reject any
//! observation of a transformed field outside a proven cursor operation.
use super::*;
use crate::types::MapTree;
use hir::intravisit::Visitor;

pub(super) fn scalar(ty: Ty<'_>) -> bool {
    ty.is_bool() || ty.is_char() || (ty.is_integral() && !wide_int(ty))
}

#[derive(Clone)]
pub(super) struct Step<'tcx> {
    field: hir::HirId,
    operation: Operation<'tcx>,
    path: String,
    index: String,
    tree: MapTree,
    key: Ty<'tcx>,
    value: Ty<'tcx>,
}

struct Fields<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    valid: bool,
}

impl<'tcx> Fields<'_, '_, 'tcx> {
    fn transformed(&self, ty: Ty<'tcx>) -> bool {
        ty.peel_refs()
            .ty_adt_def()
            .is_some_and(|def| self.lower.program.types.map_trees.contains_key(&def.did()))
    }
}

impl<'tcx> Visitor<'tcx> for Fields<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let check = &self.lower.check;
        match e.kind {
            E::Struct(..) if self.transformed(check.expr_ty(e)) => self.valid = false,
            E::Field(base, _) if self.transformed(check.expr_ty_adjusted(base)) => {
                self.valid &= self
                    .lower
                    .indexed_steps
                    .values()
                    .any(|step| step.field == e.hir_id);
            }
            E::Closure(c) => self.visit_body(self.lower.tcx.hir_body(c.body)),
            _ => (),
        }
        intravisit::walk_expr(self, e)
    }

    fn visit_pat(&mut self, p: &'tcx Pat<'tcx>) {
        if matches!(p.kind, PatKind::Struct(..)) && self.transformed(self.lower.check.pat_ty(p)) {
            self.valid = false;
        }
        intravisit::walk_pat(self, p)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn valid_map_tree_uses(&self, body: &'tcx hir::Body<'tcx>) -> bool {
        if self.program.types.map_trees.is_empty() {
            return true;
        }
        let mut fields = Fields {
            lower: self,
            valid: true,
        };
        fields.visit_body(body);
        fields.valid
    }

    pub(super) fn indexed_map_cursor(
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
        let ty::Ref(_, node, mode) = *self.check.expr_ty(init).kind() else {
            return Ok(false);
        };
        let ty::Adt(def, args) = *node.kind() else {
            return Ok(false);
        };
        let Some(&tree) = self.program.types.map_trees.get(&def.did()) else {
            return Ok(false);
        };
        let E::AddrOf(hir::BorrowKind::Ref, borrow, owner) = init.kind else {
            return Ok(false);
        };
        let E::Field(base, _) = owner.kind else {
            return Ok(false);
        };
        let root = self.expr_local(base).ok_or("computed map owner")?;
        let origin = *self.origins.get(&root).ok_or("map tree parameter")?;
        let ty::Ref(_, outer, mutability) = *self.check.expr_ty(base).kind() else {
            return Ok(false);
        };
        if !self.fixed_local(base)
            || mode != borrow
            || mode != mutability
            || local.els.is_some()
            || !self
                .tcx
                .hir_body_owned_by(self.id.expect_local())
                .params
                .iter()
                .any(|param| param.pat.hir_id == root)
            || outer != self.check.expr_ty_adjusted(base)
            || self.check.expr_ty(owner) != node
            || self.check.pat_ty(local.pat) != self.check.expr_ty(init)
            || self.local_use_count(scope, root) != 1
        {
            return Err("recursive map owner alias".into());
        }
        let key = args.type_at(0);
        let value = args.type_at(1);
        if matches!(key.kind(), ty::Param(_)) {
            self.require_hash_bounds(key)?;
        } else if !scalar(key) {
            return Err("unproven map key".into());
        }
        if !matches!(value.kind(), ty::Param(_)) && !scalar(value) {
            return Err("unproven map payload".into());
        }
        if mode.is_mut() {
            if !self.derived_struct_default(node) {
                return Err("recursive map requires derived default".into());
            }
            self.effects.mutable.insert(origin);
        }
        let mut scan = Cursor {
            lower: self,
            cursor,
            tree,
            key,
            mode,
            steps: Vec::new(),
        };
        scan.visit_block(scope);
        let steps = scan.steps;
        if !mode.is_mut() && !steps.iter().any(|(_, _, op)| matches!(op, Operation::Read)) {
            return Err("recursive map lookup requires a copyable terminal read".into());
        }
        let uses = steps
            .iter()
            .map(|(_, _, op)| match op {
                Operation::Descend(_) | Operation::Lookup(_) => 2,
                _ => 1,
            })
            .sum::<usize>();
        if uses == 0 || uses != self.local_use_count(scope, cursor) {
            return Err("escaping recursive map cursor".into());
        }
        let path = self.expr(owner)?;
        let index = self.unique_local(format!("baNode{}", cursor.local_id.as_u32()));
        lines.push(format!("let {index}: u64 = 0u64"));
        for (expr, field, operation) in steps {
            self.indexed_steps.insert(
                expr,
                Step {
                    field,
                    operation,
                    path: path.clone(),
                    index: index.clone(),
                    tree,
                    key,
                    value,
                },
            );
        }
        Ok(true)
    }

    pub(super) fn indexed_map_step(&mut self, step: Step<'tcx>) -> Code {
        let Step {
            operation,
            path,
            index,
            tree,
            key,
            value,
            ..
        } = step;
        let edges = format!("{path}.{}", ident(tree.edges));
        let payloads = format!("{path}.{}", ident(tree.payload));
        let value_ty = self.ty(value)?;
        let arg = match operation {
            Operation::Read => return Ok(format!("{payloads}[{index}]")),
            Operation::Set(arg) => {
                return Ok(format!("{payloads}[{index}] = {}", self.direct_value(arg)?));
            }
            Operation::Lookup(arg) | Operation::Descend(arg) => arg,
        };
        let item = self.expr(arg)?;
        let found = self.unique_local("baFound".into());
        let read = format!("{edges}[{index}].get_view({item})");
        if matches!(operation, Operation::Lookup(_)) {
            return Ok(format!(
                "{index} = match {read} {{ .Some({found}) => {found}.to_owned(), .None => {{ return Option<{value_ty}>.None }} }}"
            ));
        }
        let key_ty = self.ty(key)?;
        let next = self.unique_local("baChild".into());
        let insert = block(&[
            format!("{edges}[{index}].insert(move {item}, {next})"),
            format!("{edges}.push(Map.new<{key_ty}, u64>())"),
            format!("{payloads}.push(Option<{value_ty}>.None)"),
        ]);
        Ok(block(&[
            format!(
                "let {next} = match {read} {{ .Some({found}) => {found}.to_owned(), .None => {edges}.len() }}"
            ),
            format!("if {next} == {edges}.len() {insert}"),
            format!("{index} = {next}"),
        ]))
    }
}

#[derive(Clone, Copy)]
enum Operation<'tcx> {
    Descend(&'tcx Expr<'tcx>),
    Lookup(&'tcx Expr<'tcx>),
    Set(&'tcx Expr<'tcx>),
    Read,
}

struct Cursor<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    cursor: hir::HirId,
    tree: MapTree,
    mode: hir::Mutability,
    key: Ty<'tcx>,
    steps: Vec<(hir::HirId, hir::HirId, Operation<'tcx>)>,
}

impl<'tcx> Cursor<'_, '_, 'tcx> {
    fn field(&self, e: &Expr<'tcx>, name: rustc_span::Symbol) -> bool {
        matches!(e.kind, E::Field(base, field) if field.name == name
            && self.lower.expr_local(base) == Some(self.cursor)
            && self.lower.check.expr_ty_adjusted(base) == self.lower.check.expr_ty(base).peel_refs())
    }

    fn operation(&self, e: &'tcx Expr<'tcx>) -> Option<(hir::HirId, Operation<'tcx>)> {
        let lower = self.lower;
        let check = &lower.check;
        if !self.mode.is_mut()
            && let E::MethodCall(_, field, [], _) = e.kind
            && self.field(field, self.tree.payload)
            && lower.real_option_method(check.type_dependent_def_id(e.hir_id)?, "as_ref")
            && let E::Block(block, _) = lower
                .tcx
                .hir_body_owned_by(lower.id.expect_local())
                .value
                .kind
            && block.expr.is_some_and(|tail| tail.hir_id == e.hir_id)
        {
            return Some((field.hir_id, Operation::Read));
        }
        let E::Assign(lhs, rhs, _) = e.kind else {
            return None;
        };
        if self.mode.is_mut() && self.field(lhs, self.tree.payload) {
            return Some((lhs.hir_id, Operation::Set(rhs)));
        }
        if lower.expr_local(lhs)? != self.cursor || check.expr_ty(rhs) != check.expr_ty(lhs) {
            return None;
        }
        if self.mode.is_mut() {
            let E::MethodCall(_, entry, [], _) = rhs.kind else {
                return None;
            };
            let E::MethodCall(_, field, [arg], _) = entry.kind else {
                return None;
            };
            if lower.inherent_std_call(entry, "entry")
                && lower.inherent_std_call(rhs, "or_default")
                && self.field(field, self.tree.edges)
                && check.expr_ty(arg) == self.key
                && lower.fixed_local(arg)
            {
                return Some((field.hir_id, Operation::Descend(arg)));
            }
        } else {
            let E::Match(head, _, MatchSource::TryDesugar(_)) = rhs.kind else {
                return None;
            };
            let E::Call(_, [get]) = head.kind else {
                return None;
            };
            let E::MethodCall(_, field, [borrow], _) = get.kind else {
                return None;
            };
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, arg) = borrow.kind else {
                return None;
            };
            if lower.inherent_std_call(get, "get")
                && self.field(field, self.tree.edges)
                && check.expr_ty(arg) == self.key
                && lower.fixed_local(arg)
                && check.expr_ty_adjusted(borrow) == check.expr_ty(borrow)
                && check.node_args(get.hir_id).types().last()? == self.key
            {
                return Some((field.hir_id, Operation::Lookup(arg)));
            }
        }
        None
    }
}

impl<'tcx> Visitor<'tcx> for Cursor<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let Some((field, op)) = self.operation(e) {
            self.steps.push((e.hir_id, field, op));
        } else {
            intravisit::walk_expr(self, e);
        }
    }
}
