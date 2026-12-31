//! The table is stored as (entries, builder). Construction, cardinality
//! and Debug iteration do not dispatch Hash, Eq or BuildHasher.
use super::*;
use hir::intravisit::Visitor;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn key_table_builder(&self, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        constructor_input(self.tcx, &self.check, expr, sym::HashMap, "with_hasher")
    }

    pub(super) fn key_table_query(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, rustc_span::Symbol)> {
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return None;
        };
        let E::Field(base, field) = receiver.kind else {
            return None;
        };
        if !self
            .program
            .types
            .key_table_field(self.check.expr_ty_adjusted(base), field.name)
            || !Self::builtin_read(&self.check, base)
        {
            return None;
        }
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        let owner = self
            .tcx
            .type_of(self.tcx.impl_of_assoc(id)?)
            .skip_binder()
            .ty_adt_def()?;
        (self.tcx.is_diagnostic_item(sym::HashMap, owner.did())
            && self.tcx.trait_of_assoc(id).is_none()
            && matches!(self.tcx.item_name(id).as_str(), "len" | "is_empty"))
        .then_some((base, field.name))
    }

    pub(super) fn debug_key_table(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
        let E::Field(base, field) = expr.kind else {
            return None;
        };
        let types = &self.program.types;
        let ty::Adt(map, args) = *self.check.expr_ty(expr).kind() else {
            return None;
        };
        if !self.key.is_original()
            || !self.tcx.is_diagnostic_item(sym::HashMap, map.did())
            || !types.key_table_field(self.check.expr_ty_adjusted(base), field.name)
            || !self.builtin_debug_field(expr, map.did())
            || !matches!(args.type_at(0).kind(), ty::Param(_))
        {
            return None;
        }
        Some((args.type_at(0), args.type_at(1)))
    }

    pub(super) fn fmt_debug_key_table(
        &mut self,
        buf: &str,
        expr: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        value: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let table = format!("{}.0", self.expr(expr)?);
        let mut inner = Vec::new();
        let order = self.hash_visit_order(&table, &mut inner);
        let at = self.unique_local("baFmtMapAt".into());
        let index = self.unique_local("baFmtMapIndex".into());
        let mut entry = vec![
            format!(r#"if {at} != 0u64 {{ {buf}.push(", ") }}"#),
            format!("let {index} = {order}[{at}]"),
        ];
        self.fmt_debug_push_typed(buf, key, format!("{table}.keys_view()[{index}]"), &mut entry)?;
        entry.push(format!(r#"{buf}.push(": ")"#));
        self.fmt_debug_push_typed(buf, value, format!("{table}.values_view()[{index}]"), &mut entry)?;
        inner.push(format!(r#"{buf}.push("{{")"#));
        inner.push(format!("for {at} in 0..{order}.len() {}", block(&entry)));
        inner.push(format!(r#"{buf}.push("}}")"#));
        lines.push(block(&inner));
        Ok(())
    }

    // Check all uses before lowering, including nested closures and patterns.
    // Otherwise a specialization could project a native Map out of the pair
    // through a binding, or a MIR fallback could bypass the field ABI.
    pub(crate) fn check_key_tables(&self, body: &'tcx hir::Body<'tcx>) -> Result<(), String> {
        if self.program.types.key_tables.is_empty() {
            return Ok(());
        }
        let mut scan = Uses {
            lower: self,
            unsupported: false,
        };
        scan.visit_body(body);
        if scan.unsupported {
            return Err("unsupported stateful hash table access".into());
        }
        Ok(())
    }
}

struct Uses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    unsupported: bool,
}

impl<'tcx> Visitor<'tcx> for Uses<'_, '_, 'tcx> {
    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        if let PatKind::Struct(_, fields, _) = pat.kind {
            let ty = self.lower.check.pat_ty(pat);
            self.unsupported |= fields
                .iter()
                .any(|f| self.lower.program.types.key_table_field(ty, f.ident.name));
        }
        intravisit::walk_pat(self, pat);
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        let types = &lower.program.types;
        if let Some((base, _)) = lower.key_table_query(expr) {
            self.visit_expr(base);
            return;
        }
        match expr.kind {
            E::Closure(closure) => self.visit_body(lower.tcx.hir_body(closure.body)),
            E::Field(base, field) => {
                self.unsupported |=
                    types.key_table_field(lower.check.expr_ty_adjusted(base), field.name)
                    && lower.debug_key_table(expr).is_none();
            }
            E::Struct(_, fields, tail) => {
                let ty = lower.check.expr_ty(expr);
                if !matches!(tail, hir::StructTailExpr::None) {
                    self.unsupported |= types.has_key_table(ty);
                }
                self.unsupported |= fields.iter().any(|field| {
                    types.key_table_field(ty, field.ident.name)
                        && lower.key_table_builder(field.expr).is_none()
                });
            }
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}
