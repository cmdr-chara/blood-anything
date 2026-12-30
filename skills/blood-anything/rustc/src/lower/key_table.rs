//! The table is stored as (entries, builder). Only construction and
//! cardinality are independent of Hash, Eq and BuildHasher dispatch.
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
                    types.key_table_field(lower.check.expr_ty_adjusted(base), field.name);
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
