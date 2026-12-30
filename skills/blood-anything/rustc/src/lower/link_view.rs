//! Reads and endpoint updates on an externally supplied pointer graph.
//! One row per distinct live Node address. The first tuple component is
//! the original header with dense row indices in place of pointer values.
//! Each remaining component is a column of links in declaration order.
//! Repeated indices preserve aliases, including cycles. Indexed reads also
//! carry a final column of Copy payloads. Removal requires a closed, exclusively owned chain
//! with a vacant payload slot for each released allocation.
use super::*;
use crate::types::{Types, owned_chain::binding};
use hir::intravisit::Visitor;

mod index;
mod pop;
mod push;

#[derive(PartialEq, Eq)]
enum Access {
    Links,
    Walk,
    Read,
    Push,
    Pop,
    Drain,
    Remove,
}

impl Access {
    fn reclaims(&self) -> bool {
        matches!(self, Access::Pop | Access::Drain | Access::Remove)
    }

    fn has_payload(&self) -> bool {
        matches!(self, Access::Read | Access::Push) || self.reclaims()
    }
}

pub(crate) struct LinkView<'tcx> {
    link: Ty<'tcx>,
    pointer: Ty<'tcx>,
    node: Ty<'tcx>,
    roots: Vec<String>,
    columns: Vec<usize>,
    access: Access,
}

impl LinkView<'_> {
    pub(crate) fn pushes(&self) -> bool {
        self.access == Access::Push
    }

    pub(crate) fn reclaims(&self) -> bool {
        self.access.reclaims()
    }

    fn column(&self, field: usize) -> Option<usize> {
        Some(1 + self.columns.iter().position(|&i| i == field)?)
    }
}

impl<'tcx> LinkView<'tcx> {
    pub(crate) fn input(
        types: &Types<'tcx>,
        input: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<(Self, String)> {
        let ty::Ref(_, header, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        if !(output.is_bool()
            || output.is_integral()
            || types
                .option_payload(output)
                .is_some_and(|t| t.is_integral()))
        {
            return None;
        }
        Self::header(types, header, Access::Links)
    }

    fn header(types: &Types<'tcx>, header: Ty<'tcx>, access: Access) -> Option<(Self, String)> {
        let ty::Adt(def, args) = *header.kind() else {
            return None;
        };
        let name = types.initial_records.get(&def.did())?;
        let tcx = types.tcx;
        // The initial record proof already checked every non-scalar
        // field is PhantomData or Option<core::ptr::NonNull<_>>.
        if !def.has_dtor(tcx) {
            return None;
        }
        let mut roots = Vec::new();
        let mut common = None;
        for field in def.all_fields() {
            let ty = field.ty(tcx, args).skip_normalization();
            if types.option_payload(ty).is_some() {
                if common.replace(ty).is_some_and(|prev| prev != ty) {
                    return None;
                }
                roots.push(ident(field.name));
            }
        }
        let link = common?;
        let pointer = types.option_payload(link)?;
        let ty::Adt(_, params) = *pointer.kind() else {
            return None;
        };
        let node = params.type_at(0);
        let ty::Adt(target, params) = *node.kind() else {
            return None;
        };
        if !target.did().is_local()
            || !target.is_struct()
            || target.repr().packed()
            || !node.is_sized(tcx, ty::TypingEnv::fully_monomorphized())
        {
            return None;
        }
        let columns = target
            .all_fields()
            .enumerate()
            .filter_map(|(index, field)| {
                (field.ty(tcx, params).skip_normalization() == link).then_some(index)
            })
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return None;
        }
        let params = args
            .types()
            .map(|t| types.blood(t))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let mut parts = vec![if access == Access::Walk {
            "Option<u64>".into()
        } else if params.is_empty() {
            name.clone()
        } else {
            format!("{name}<{}>", params.join(", "))
        }];
        parts.extend(columns.iter().map(|_| "Vec<Option<u64>>".into()));
        if access.has_payload() {
            let [element] = params.as_slice() else {
                return None;
            };
            parts.push(if access.reclaims() {
                format!("Vec<Option<{element}>>")
            } else {
                format!("Vec<{element}>")
            });
        }
        Some((
            Self {
                link,
                pointer,
                node,
                roots,
                columns,
                access,
            },
            format!("({})", parts.join(", ")),
        ))
    }

    pub(super) fn storage(&self, ty: Ty<'tcx>) -> Option<&'static str> {
        if ty == self.link {
            Some("Option<u64>")
        } else if ty == self.pointer
            || matches!(ty.kind(), ty::RawPtr(node, _) if *node == self.node)
        {
            Some("u64")
        } else {
            None
        }
    }

    fn guards(&self, owner: &str, index: &str, row: &str) -> Vec<String> {
        let end = format!("{owner}.1.len()");
        let check =
            |expr: String| format!("if {expr} is .Some({index}) {{ assert {index} < {end} }}");
        let mut lines: Vec<_> = self
            .roots
            .iter()
            .map(|name| check(format!("{owner}.0.{name}")))
            .collect();
        let mut steps = Vec::new();
        if self.access == Access::Walk {
            lines = vec![check(format!("{owner}.0"))];
        }
        if self.access.has_payload() {
            lines.push(format!(
                "assert {owner}.{}.len() == {end}",
                self.columns.len() + 1
            ));
        }
        for column in 1..=self.columns.len() {
            if column > 1 {
                lines.push(format!("assert {owner}.{column}.len() == {end}"));
            }
            steps.push(check(format!("{owner}.{column}[{row}]")));
        }
        lines.push(format!("for {row} in 0u64..{end} {}", block(&steps)));
        lines
    }
}

struct Reads<'a, 'b, 'tcx> {
    lower: &'a mut Lower<'b, 'tcx>,
    view: &'a LinkView<'tcx>,
    root: hir::HirId,
    owner: &'a str,
    valid: bool,
}

impl<'tcx> Reads<'_, '_, 'tcx> {
    fn plain_operation(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let check = &self.lower.check;
        match expr.kind {
            E::Assign(place, ..) => self.lower.expr_local(place).is_some(),
            E::AssignOp(_, place, value) => {
                self.lower.expr_local(place).is_some()
                    && check.expr_ty(place).is_integral()
                    && check.expr_ty(value).is_integral()
            }
            E::Binary(_, left, right) => {
                (check.expr_ty(left).is_integral() && check.expr_ty(right).is_integral())
                    || (check.expr_ty(left).is_bool() && check.expr_ty(right).is_bool())
            }
            E::Cast(value, _) => {
                check.expr_ty(expr).is_integral() && check.expr_ty(value).is_integral()
            }
            E::Block(..)
            | E::DropTemps(_)
            | E::Let(_)
            | E::Tup(_)
            | E::Loop(..)
            | E::Break(..)
            | E::If(..)
            | E::Ret(_)
            | E::Lit(_) => true,
            _ => false,
        }
    }

    fn pointer_method(&self, expr: &'tcx Expr<'tcx>, method: &str) -> Option<String> {
        let E::MethodCall(_, base, [], _) = expr.kind else {
            return None;
        };
        let id = self.lower.check.type_dependent_def_id(expr.hir_id)?;
        let tcx = self.lower.tcx;
        if self.lower.check.expr_ty(base) != self.view.pointer
            || id.is_local()
            || tcx.crate_name(id.krate).as_str() != "core"
            || tcx.trait_of_assoc(id).is_some()
            || tcx.item_name(id).as_str() != method
        {
            return None;
        }
        Some(self.lower.local_name(self.lower.expr_local(base)?))
    }

    fn project(
        &self,
        expr: &'tcx Expr<'tcx>,
        base: &'tcx Expr<'tcx>,
        name: rustc_span::Symbol,
    ) -> Option<String> {
        let check = &self.lower.check;
        let ty = check.expr_ty(expr);
        if self.lower.expr_local(base) == Some(self.root)
            && check.expr_ty_adjusted(base) == check.expr_ty(base).peel_refs()
            && (ty.is_integral() || ty == self.view.link)
        {
            return Some(format!("{}.0.{}", self.owner, ident(name)));
        }
        if ty != self.view.link || check.expr_ty_adjusted(base) != self.view.node {
            return None;
        }
        let index = check.field_index(expr.hir_id).as_usize();
        let column = self.view.columns.iter().position(|n| *n == index)? + 1;
        let row = match base.kind {
            E::Unary(UnOp::Deref, ptr) if matches!(check.expr_ty(ptr).kind(), ty::RawPtr(node, _) if *node == self.view.node) => {
                self.lower.local_name(self.lower.expr_local(ptr)?)
            }
            _ => self.pointer_method(base, "as_ref")?,
        };
        Some(format!("{}.{column}[{row}]", self.owner))
    }
}

impl<'tcx> Visitor<'tcx> for Reads<'_, '_, 'tcx> {
    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        self.valid &= binding(pat).is_some()
            || self.lower.some_binding(pat).is_some()
            || matches!(pat.kind, PatKind::Tuple(..) | PatKind::Wild);
        intravisit::walk_pat(self, pat);
    }

    // Only pointer introduction via a header or a proved link projection,
    // copies, Option destructuring, and equality of two link locals. All
    // writes target locals. Calls and casts cannot observe pointer bits.
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if !self.valid {
            return;
        }
        let check = &self.lower.check;
        let replacement = match expr.kind {
            E::Field(base, name) => self.project(expr, base, name.name),
            E::MethodCall(..) => self.pointer_method(expr, "as_ptr"),
            E::Path(_)
                if self
                    .lower
                    .expr_local(expr)
                    .is_some_and(|key| key != self.root) =>
            {
                return;
            }
            E::Path(_) if crate::program::loan_option_none(self.lower.tcx, check.raw, expr) => {
                return;
            }
            E::Call(fun, [value])
                if matches!(fun.kind, E::Path(_))
                    && matches!(check.expr_ty(fun).kind(), ty::FnDef(id, _)
                    if matches!(self.lower.tcx.def_kind(*id), DefKind::Ctor(..))
                    && self.lower.tcx.is_lang_item(self.lower.tcx.parent(*id), crate::LangItem::OptionSome)) =>
            {
                self.visit_expr(value);
                return;
            }
            E::Binary(op, left, right)
                if check.expr_ty(left) == self.view.link
                    && check.expr_ty(right) == self.view.link =>
            {
                let operator = match op.node {
                    hir::BinOpKind::Eq => "==",
                    hir::BinOpKind::Ne => "!=",
                    _ => {
                        self.valid = false;
                        return;
                    }
                };
                self.lower
                    .expr_local(left)
                    .zip(self.lower.expr_local(right))
                    .map(|(a, b)| {
                        format!(
                            "({} {operator} {})",
                            self.lower.local_name(a),
                            self.lower.local_name(b)
                        )
                    })
            }
            _ if self.plain_operation(expr) => {
                intravisit::walk_expr(self, expr);
                return;
            }
            _ => None,
        };
        if let Some(code) = replacement {
            self.lower.expr_substitutions.insert(expr.hir_id, code);
        } else {
            self.valid = false;
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn link_view_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        view: &LinkView<'tcx>,
    ) -> Code {
        let reason = "unproven pointer graph read";
        let root = binding(body.params[0].pat).ok_or(reason)?;
        let owner = self.program.functions[&self.key].params[0].0.clone();
        if view.reclaims() {
            return self
                .pop_link_body(body, view, root)
                .ok_or_else(|| "unproven link removal".into());
        }
        if view.pushes() {
            return self
                .push_link_body(body, view)
                .ok_or_else(|| "unproven link insertion".into());
        }
        if view.access != Access::Links {
            return self
                .indexed_link_body(body, view)
                .ok_or_else(|| reason.into());
        }
        if let Some(tail) = crate::program::direct_tail(body.value)
            && let E::Call(fun, [arg]) = tail.kind
            && matches!(fun.kind, E::Path(_))
            && self.expr_local(arg) == Some(root)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
        {
            let result = self.expr(tail)?;
            if matches!(self.calls.as_slice(), [call] if self.program.functions.get(&call.target)
                .is_some_and(|f| f.link_view.is_some() && f.params[0].1 == self.program.functions[&self.key].params[0].1))
            {
                return Ok(block(&[result]));
            }
            return Err(reason.into());
        }
        let mut reads = Reads {
            lower: self,
            view,
            root,
            owner: &owner,
            valid: true,
        };
        reads.visit_expr(body.value);
        if !reads.valid {
            return Err(reason.into());
        }
        let mut lines = view.guards(
            &owner,
            &self.unique_local("baIndex".into()),
            &self.unique_local("baRow".into()),
        );
        lines.push(self.expr(body.value)?);
        if !self.calls.is_empty() {
            return Err(reason.into());
        }
        Ok(block(&lines))
    }
}
