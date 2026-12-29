//! Match a borrowed enum without materializing its owning payloads.
use super::*;

fn scalar(ty: Ty<'_>) -> bool {
    ty.is_bool() || ty.is_char() || ty.is_numeric()
}

// Shared text can be reborrowed as str, but the view carries neither
// handle identity nor reference counts. All other opaque fields are erased.
struct EnumUses<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'a ty::TypeckResults<'tcx>,
    binding: hir::HirId,
    text_bindings: HashSet<hir::HirId>,
    valid: bool,
}

impl<'tcx> Visitor<'tcx> for EnumUses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if !self.valid {
            return;
        }
        if let E::Match(input, arms, _) = expr.kind
            && local_path(input, self.binding)
            && self.check.expr_adjustments(input).is_empty()
        {
            for arm in arms {
                self.valid &= self.safe_pattern(arm.pat);
                self.visit_arm(arm);
            }
        } else if let E::Let(binding) = expr.kind
            && local_path(binding.init, self.binding)
            && self.check.expr_adjustments(binding.init).is_empty()
        {
            self.valid = self.safe_pattern(binding.pat);
        } else if let E::Path(ref path) = expr.kind
            && let Res::Local(id) = self.check.qpath_res(path, expr.hir_id)
            && self.text_bindings.contains(&id)
        {
            self.valid = super::super::shared_str(self.check.expr_ty_adjusted(expr));
        } else if local_path(expr, self.binding) {
            self.valid =
                self.types
                    .local_call_input(self.check, expr)
                    .is_some_and(|(_, _, input)| {
                        let ty::Ref(_, expected, hir::Mutability::Not) = *input.kind() else {
                            return false;
                        };
                        [self.check.expr_ty(expr), self.check.expr_ty_adjusted(expr)].iter().all(|ty|
                            matches!(*ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == expected))
                            && self.check.expr_adjustments(expr).iter().all(|a| {
                                matches!(
                                    a.kind,
                                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                                )
                            })
                    });
        } else if matches!(expr.kind, E::Closure(_)) {
            self.valid = false;
        } else {
            hir::intravisit::walk_expr(self, expr);
        }
    }
}

impl<'tcx> EnumUses<'_, 'tcx> {
    fn safe_pattern(&mut self, pat: &'tcx hir::Pat<'tcx>) -> bool {
        let check = self.check;
        let tcx = self.types.tcx;
        match pat.kind {
            PatKind::Wild => true,
            PatKind::Ref(inner, _, hir::Mutability::Not) => self.safe_pattern(inner),
            PatKind::Or(parts) => parts.iter().all(|p| self.safe_pattern(p)),
            PatKind::TupleStruct(ref path, parts, dots) if dots.as_opt_usize().is_none() => {
                let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, pat.hir_id) else {
                    return false;
                };
                let variant = tcx.parent(ctor);
                let def = tcx.adt_def(tcx.parent(variant));
                let fields = &def.variant_with_id(variant).fields;
                parts.len() == fields.len()
                    && parts.iter().zip(fields).all(|(part, field)| {
                        let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
                        if matches!(part.kind, PatKind::Wild) || scalar(ty) {
                            return true;
                        }
                        if self.types.shared_text(ty)
                            && let PatKind::Binding(_, id, _, None) = part.kind
                            && matches!(*check.node_type(id).kind(),
                                ty::Ref(_, inner, hir::Mutability::Not) if inner == ty)
                        {
                            self.text_bindings.insert(id);
                            return true;
                        }
                        false
                    })
            }
            PatKind::Expr(e) => matches!(e.kind, hir::PatExprKind::Path(ref path)
            if matches!(check.qpath_res(path, e.hir_id), Res::Def(DefKind::Ctor(..), _))),
            _ => false,
        }
    }
}

impl<'tcx> Types<'tcx> {
    // Keep the original tag and every field of the constructed variant.
    // The type never enters the ordinary type map: accepting it there would
    // also permit inputs, where Rust can supply an unrepresented variant.
    pub fn output_variant(
        &self,
        body: &'tcx hir::Body<'tcx>,
        tail: &'tcx hir::Expr<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<String> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *output.kind() else { return None };
        if !def.is_enum() || !args.is_empty() || def.has_dtor(tcx) {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let (id, count) = match tail.kind {
            E::Struct(ref path, fields, hir::StructTailExpr::None) => {
                let Res::Def(DefKind::Variant, id) = check.qpath_res(path, tail.hir_id) else {
                    return None;
                };
                (id, fields.len())
            }
            E::Call(fun, fields) => {
                let E::Path(ref path) = fun.kind else { return None };
                let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                (tcx.parent(ctor), fields.len())
            }
            E::Path(ref path) => {
                let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, tail.hir_id) else {
                    return None;
                };
                (tcx.parent(ctor), 0)
            }
            _ => return None,
        };
        if tcx.def_kind(id) != DefKind::Variant || tcx.parent(id) != def.did()
            || check.expr_ty(tail) != output
        {
            return None;
        }
        let variant = def.variant_with_id(id);
        if variant.fields.len() != count || (count == 0 && !matches!(tail.kind, E::Path(_))) {
            return None;
        }
        let mut members = Vec::new();
        for field in &variant.fields {
            let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
            if !(scalar(ty)
                || super::super::shared_str(ty)
                || ty.ty_adt_def().is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String)))
            {
                return None;
            }
            members.push(format!("{}: {}", ident(field.name), self.blood(ty).ok()?));
        }
        let name = format!("BaVariant_{}", self.external_name(id));
        let tag = ident(variant.name);
        let declaration = if members.is_empty() {
            format!("pub enum {name} {{ {tag} }}")
        } else {
            format!("pub enum {name} {{ {tag} {{ {} }} }}", members.join(", "))
        };
        let mut declarations = self.witness_declarations.borrow_mut();
        let existing = declarations.entry(name.clone()).or_insert_with(|| declaration.clone());
        (*existing == declaration).then_some(name)
    }

    pub(super) fn enum_input(
        &self,
        body: &'tcx hir::Body<'tcx>,
        index: usize,
        def: ty::AdtDef<'tcx>,
        name: &str,
    ) -> Code {
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) =
            body.params[index].pat.kind
        else {
            return Err("pattern on borrowed enum".into());
        };
        let mut uses = EnumUses {
            types: self,
            check: self.tcx.typeck_body(body.id()),
            binding,
            text_bindings: HashSet::new(),
            valid: !def.variants().is_empty(),
        };
        uses.visit_expr(body.value);
        if !uses.valid {
            return Err(format!(
                "whole use of partial enum {}",
                self.tcx.def_path_str(def.did())
            ));
        }
        let mut variants = Vec::new();
        for variant in def.variants() {
            let mut rendered = ident(variant.name);
            let mut fields = Vec::new();
            for field in &variant.fields {
                let ty = self
                    .tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                let value = if scalar(ty) || self.shared_text(ty) {
                    self.field_type(ty)?
                } else {
                    "()".into()
                };
                fields.push(format!("{}: {value}", ident(field.name)));
            }
            if !fields.is_empty() {
                rendered.push_str(&format!(" {{ {} }}", fields.join(", ")));
            }
            variants.push(rendered);
        }
        self.witness_declarations.borrow_mut().insert(
            name.into(),
            format!("pub enum {name} {{ {} }}", variants.join(", ")),
        );
        Ok(name.into())
    }
}
