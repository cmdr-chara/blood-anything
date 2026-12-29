//! Match a borrowed enum, then lazily test text returned by virtual
//! accessors. The host borrows the original Rc in place. Views into its
//! pointee expire inside the operation that compares them.
use super::*;
use crate::types::shared_str;

#[derive(PartialEq)]
pub(super) struct Predicate {
    variant: DefId,
    absent: bool,
    condition: Condition,
}

#[derive(PartialEq)]
enum Condition {
    Test {
        method: DefId,
        contains: bool,
        key: usize,
    },
    Not(Box<Self>),
    Lazy(hir::BinOpKind, Box<Self>, Box<Self>),
}

impl<'tcx> Proof<'_, 'tcx> {
    fn condition(&self, expr: &'tcx Expr<'tcx>, binding: HirId) -> Option<Condition> {
        let check = self.check;
        let tcx = self.types.tcx;
        if !check.expr_adjustments(expr).is_empty() || !check.expr_ty(expr).is_bool() {
            return None;
        }
        let (reader, key, contains) = match expr.kind {
            E::Block(_, None) => return self.condition(direct_tail(expr)?, binding),
            E::Unary(UnOp::Not, inner) => {
                return Some(Condition::Not(Box::new(self.condition(inner, binding)?)));
            }
            E::Binary(op, left, right)
                if matches!(op.node, hir::BinOpKind::And | hir::BinOpKind::Or) =>
            {
                return Some(Condition::Lazy(
                    op.node,
                    Box::new(self.condition(left, binding)?),
                    Box::new(self.condition(right, binding)?),
                ));
            }
            E::Binary(op, left, right) if op.node == hir::BinOpKind::Eq => {
                let method = check.type_dependent_def_id(expr.hir_id)?;
                if !tcx.is_lang_item(tcx.trait_of_assoc(method)?, crate::LangItem::PartialEq)
                    || !shared_str(check.expr_ty(left))
                    || !shared_str(check.expr_ty(right))
                {
                    return None;
                }
                if parameter(self.body, left).is_some() {
                    (right, left, false)
                } else {
                    (left, right, false)
                }
            }
            E::MethodCall(_, slice, [arg], _) => {
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, key) = arg.kind else {
                    return None;
                };
                let ty::Ref(_, list, hir::Mutability::Not) = *check.expr_ty(slice).kind() else {
                    return None;
                };
                if !matches!(*list.kind(), ty::Slice(t) if shared_str(t))
                    || !builtin_reborrow(check.expr_adjustments(arg))
                    || !crate::program::inherent_slice_method(
                        tcx,
                        check.type_dependent_def_id(expr.hir_id)?,
                        &["contains"],
                    )
                {
                    return None;
                }
                (slice, key, true)
            }
            _ => return None,
        };
        if !shared_str(check.expr_ty(key)) || !builtin_reborrow(check.expr_adjustments(key)) {
            return None;
        }
        Some(Condition::Test {
            method: self.virtual_reader(reader, binding)?,
            contains,
            key: parameter(self.body, key)?,
        })
    }

    pub(super) fn predicate(
        &self,
        owner: Ty<'tcx>,
        forward: Option<(DefId, HirId)>,
    ) -> Option<DynamicField<'tcx>> {
        let Selection {
            source,
            pattern,
            success,
            absent,
        } = selection(self.body)?;
        if parameter(self.body, source) != Some(0) {
            return None;
        }
        let (variant, binding) = self.variant(source, pattern)?;
        Some(DynamicField {
            input: owner.ty_adt_def()?.did(),
            source: Source::Predicate(Predicate {
                variant,
                absent: literal_condition(absent)?,
                condition: self.condition(success, binding)?,
            }),
            payload: self.types.tcx.types.bool,
            forward,
        })
    }
}

impl Condition {
    fn render(
        &self,
        service: &str,
        params: &[(String, String)],
        methods: &mut Vec<(DefId, bool)>,
    ) -> String {
        match self {
            Self::Test {
                method,
                contains,
                key,
            } => {
                let index = methods.len();
                methods.push((*method, *contains));
                format!(
                    "{service}.test{index}({}.token, {})",
                    params[0].0, params[*key].0
                )
            }
            Self::Not(inner) => format!("!({})", inner.render(service, params, methods)),
            Self::Lazy(op, left, right) => format!(
                "({} {} {})",
                left.render(service, params, methods),
                op.as_str(),
                right.render(service, params, methods)
            ),
        }
    }
}

impl Lower<'_, '_> {
    pub(super) fn dynamic_predicate(&mut self, test: &Predicate) -> Code {
        let name = format!("BaDynamicTest{}", identity(self.key.id));
        if self.unique_local(name.clone()) != name {
            return Err("shadowed dynamic test provider".into());
        }
        let params = &self.program.functions[&self.key].params;
        let mut methods = Vec::new();
        let condition = test.condition.render(&name, params, &mut methods);
        let mut decl = format!(
            "pub service {name} {{\n    // Match borrowed {} without cloning.\n    fn select(token: u64) -> bool;\n",
            self.tcx.def_path_str(test.variant)
        );
        for (index, (method, contains)) in methods.into_iter().enumerate() {
            let comparison = if contains {
                ".contains(&key)"
            } else {
                " == key"
            };
            decl.push_str(&format!(
                "    // {}(){comparison}\n    fn test{index}(token: u64, key: str) -> bool;\n",
                self.tcx.def_path_str(method)
            ));
        }
        decl.push('}');
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert(decl);
        self.effects.needs.insert(name.clone());
        Ok(format!(
            "{{ if {name}.select({}.token) {{ {condition} }} else {{ {} }} }}",
            params[0].0, test.absent
        ))
    }
}
