//! Lookups and link updates on externally numbered nodes.
//! Zero denotes null. Other pointers are 1-based indices into the same
//! node vector, including back links. No allocation or address arithmetic.
use super::pointer_cursor::LevelSearch;
use super::*;
use crate::program::{builtin_reborrow, direct_tail, loan_option_none, strip_trivial_hir as strip};
use crate::types::{
    Types,
    owned_chain::{binding, last},
};
mod cursor;
mod write;
pub(crate) use cursor::TreeCursor;

pub(crate) enum PointerLookup<'tcx> {
    Tree(TreeLookup<'tcx>),
    Levels(LevelSearch<'tcx>),
}

impl<'tcx> PointerLookup<'tcx> {
    pub(crate) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        TreeLookup::input(types, sig)
            .map(Self::Tree)
            .or_else(|| LevelSearch::input(types, sig).map(Self::Levels))
    }

    pub(crate) fn signature(&self) -> (&str, [Ty<'tcx>; 2]) {
        match self {
            Self::Tree(tree) => (&tree.layout, [tree.rows.key, tree.rows.value]),
            Self::Levels(view) => view.signature(),
        }
    }
}

pub(crate) struct TreeLookup<'tcx> {
    pub(crate) layout: String,
    pub(crate) rows: NodeTable<'tcx>,
    root: String,
}

pub(crate) struct NodeTable<'tcx> {
    pub(crate) key: Ty<'tcx>,
    pub(crate) value: Ty<'tcx>,
    pointer: Ty<'tcx>,
    layout: String,
    links: Vec<String>,
}

impl<'tcx> TreeLookup<'tcx> {
    pub(crate) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [owner, query] = sig.inputs() else {
            return None;
        };
        let view = Self::header(types, *owner)?;
        let ty::Ref(_, key, hir::Mutability::Not) = *query.kind() else {
            return None;
        };
        let ty::Ref(_, value, hir::Mutability::Not) = *types.option_payload(sig.output())?.kind()
        else {
            return None;
        };
        (key == view.rows.key && value == view.rows.value).then_some(view)
    }

    fn header(types: &Types<'tcx>, owner: Ty<'tcx>) -> Option<Self> {
        let ty::Ref(_, header, hir::Mutability::Not) = *owner.kind() else {
            return None;
        };
        Self::table(types, header)
    }

    fn table(types: &Types<'tcx>, header: Ty<'tcx>) -> Option<Self> {
        let ty::Adt(def, args) = *header.kind() else {
            return None;
        };
        let name = types.initial_records.get(&def.did())?;
        let tcx = types.tcx;
        // Reuse only already-proven initial records, whose raw fields
        // are all thin pointers and whose destructors are absent here.
        if def.has_dtor(tcx) || def.repr().packed() || args.len() != 2 {
            return None;
        }
        let [root] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let pointer = root.ty(tcx, args).skip_normalization();
        let ty::RawPtr(target, hir::Mutability::Mut) = *pointer.kind() else {
            return None;
        };
        let ty::Adt(_, params) = *target.kind() else {
            return None;
        };
        if params != args {
            return None;
        }
        let rows = NodeTable::new(types, target)?;
        let key = types.blood(rows.key).ok()?;
        let value = types.blood(rows.value).ok()?;
        Some(Self {
            layout: format!("({name}<{key}, {value}>, {})", rows.layout),
            rows,
            root: ident(root.name),
        })
    }
}

impl<'tcx> NodeTable<'tcx> {
    fn new(types: &Types<'tcx>, target: Ty<'tcx>) -> Option<Self> {
        let ty::Adt(node, params) = *target.kind() else {
            return None;
        };
        let tcx = types.tcx;
        let node_name = types.initial_records.get(&node.did())?;
        if params.len() != 2 || node.repr().packed() || node.has_dtor(tcx) {
            return None;
        }
        let mut args = params.types();
        let key = args.next()?;
        let value = args.next()?;
        if ![key, value].iter().all(|t| {
            matches!(t.kind(), ty::Param(_) | ty::Int(_) | ty::Uint(_) | ty::Char) && !wide_int(*t)
        }) {
            return None;
        }
        let pointer = Ty::new_mut_ptr(tcx, target);
        let mut links = Vec::new();
        for field in node.all_fields() {
            let ty = field.ty(tcx, params).skip_normalization();
            if ty.is_raw_ptr() {
                if ty != pointer {
                    return None;
                }
                links.push(ident(field.name));
            }
        }
        if links.is_empty() {
            return None;
        }
        let args = format!("<{}, {}>", types.blood(key).ok()?, types.blood(value).ok()?);
        Some(Self {
            layout: format!("Vec<{node_name}{args}>"),
            key,
            value,
            pointer,
            links,
        })
    }

    fn validate(&self, nodes: &str, row: &str) -> String {
        let guards: Vec<_> = self
            .links
            .iter()
            .map(|name| format!("assert {nodes}[{row}].{name} <= {nodes}.len()"))
            .collect();
        format!("for {row} in 0u64..{nodes}.len() {}", block(&guards))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn tree_field(
        &self,
        expr: &'tcx Expr<'tcx>,
        cursor: hir::HirId,
        expected: Ty<'tcx>,
    ) -> Option<String> {
        let E::Field(base, name) = expr.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, pointer) = base.kind else {
            return None;
        };
        if self.expr_local(pointer)? != cursor
            || self.check.expr_ty(expr) != expected
            || !self.check.expr_adjustments(base).is_empty()
            || !builtin_reborrow(self.check.expr_adjustments(expr))
        {
            return None;
        }
        Some(ident(name.name))
    }

    fn tree_step(
        &mut self,
        view: &NodeTable<'tcx>,
        cursor: hir::HirId,
        query: hir::HirId,
        step: &'tcx Expr<'tcx>,
        row: &str,
    ) -> Option<String> {
        let E::Assign(place, switch, _) = step.kind else {
            return None;
        };
        let E::Match(compare, arms, MatchSource::Normal) = switch.kind else {
            return None;
        };
        let E::MethodCall(_, field, [arg], _) = compare.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(compare.hir_id)?;
        if self.expr_local(place)? != cursor
            || self.expr_local(arg)? != query
            || !builtin_reborrow(self.check.expr_adjustments(arg))
            || !self
                .tcx
                .is_diagnostic_item(sym::Ord, self.tcx.trait_of_assoc(method)?)
            || self.tcx.item_name(method).as_str() != "cmp"
            || !self.blood_ordered(view.key)
            || arms.len() != 3
        {
            return None;
        }
        let name = self.tree_field(field, cursor, view.key)?;
        self.expr_substitutions
            .insert(field.hir_id, format!("{row}.{name}"));
        // Leave the ordering comparison and branch selection to the
        // ordinary lowering. Prove every arm is just a link or Some(&field).
        for arm in arms {
            if arm.guard.is_some() || !matches!(arm.pat.kind, PatKind::Expr(_)) {
                return None;
            }
            if let E::Ret(Some(result)) = arm.body.kind {
                let E::Call(ctor, [reference]) = result.kind else {
                    return None;
                };
                let ty::FnDef(id, _) = *self.check.expr_ty(ctor).kind() else {
                    return None;
                };
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, payload) = reference.kind
                else {
                    return None;
                };
                if !matches!(ctor.kind, E::Path(_))
                    || !matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
                    || !self
                        .tcx
                        .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionSome)
                {
                    return None;
                }
                let name = self.tree_field(payload, cursor, view.value)?;
                self.expr_substitutions
                    .insert(reference.hir_id, format!("{row}.{name}"));
            } else {
                let name = self.tree_field(arm.body, cursor, view.pointer)?;
                self.expr_substitutions
                    .insert(arm.body.hir_id, format!("{row}.{name}"));
            }
        }
        self.expr(switch).ok()
    }

    pub(crate) fn pointer_lookup_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &PointerLookup<'tcx>,
    ) -> Option<String> {
        let owner = binding(body.params[0].pat)?;
        let query = binding(body.params[1].pat)?;
        if let Some(tail) = direct_tail(body.value)
            && let E::MethodCall(_, arg, [key], _) | E::Call(_, [arg, key]) = tail.kind
            && self.expr_local(arg) == Some(owner)
            && self.expr_local(key) == Some(query)
            && builtin_reborrow(self.check.expr_adjustments(arg))
            && builtin_reborrow(self.check.expr_adjustments(key))
            && !matches!(tail.kind, E::Call(fun, _) if !matches!(fun.kind, E::Path(_)))
        {
            let result = self.expr(tail).ok()?;
            let [call] = self.calls.as_slice() else {
                return None;
            };
            let callee = self.program.functions.get(&call.target)?;
            return (callee.pointer_lookup.as_ref()?.signature() == view.signature())
                .then(|| block(&[result]));
        }

        let view = match view {
            PointerLookup::Levels(levels) => return self.level_search(body, levels, owner, query),
            PointerLookup::Tree(tree) => tree,
        };
        let E::Block(outer, None) = body.value.kind else {
            return None;
        };
        let ([statement], none) = last(outer)? else {
            return None;
        };
        let (StmtKind::Expr(scan) | StmtKind::Semi(scan)) = statement.kind else {
            return None;
        };
        let E::Block(scan, None) = scan.kind else {
            return None;
        };
        let ([local], walk) = last(scan)? else {
            return None;
        };
        let StmtKind::Let(local) = local.kind else {
            return None;
        };
        let cursor = binding(local.pat)?;
        let E::Field(header, root) = local.init?.kind else {
            return None;
        };
        if !loan_option_none(self.tcx, self.check.raw, none)
            || local.els.is_some()
            || self.expr_local(header)? != owner
            || ident(root.name) != view.root
            || !builtin_reborrow(self.check.expr_adjustments(header))
        {
            return None;
        }
        let branch = self.pointer_loop(walk, cursor, view.rows.pointer)?;
        let ([], assignment) = last(branch)? else {
            return None;
        };
        let tree = &self.program.functions[&self.key].params[0].0;
        let at = self.local_name(cursor);
        let row = self.unique_local("baRow".into());
        let target = format!("{tree}.1[{at} - 1u64]");
        let next = self.tree_step(&view.rows, cursor, query, assignment, &target)?;
        if !self.calls.is_empty() {
            return None;
        }
        Some(block(&[
            format!("let {at} = {tree}.0.{}", view.root),
            format!("assert {at} <= {tree}.1.len()"),
            view.rows.validate(&format!("{tree}.1"), &row),
            format!("while {at} != 0u64 {{ {at} = {next} }}"),
            format!("{}.None", self.program.functions[&self.key].output),
        ]))
    }

    fn pointer_loop(
        &self,
        walk: &'tcx Expr<'tcx>,
        cursor: hir::HirId,
        pointer: Ty<'tcx>,
    ) -> Option<&'tcx hir::Block<'tcx>> {
        let E::Loop(inner, None, LoopSource::While, _) = walk.kind else {
            return None;
        };
        let ([], test) = last(inner)? else {
            return None;
        };
        let E::If(condition, yes, _) = test.kind else {
            return None;
        };
        let E::Unary(UnOp::Not, null) = strip(condition).kind else {
            return None;
        };
        self.raw_null_test(null, cursor, pointer)?;
        let E::Block(branch, None) = yes.kind else {
            return None;
        };
        Some(branch)
    }
}
