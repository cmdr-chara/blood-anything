//! Initial values of otherwise opaque pointer-bearing structs.
use super::*;
use crate::types::owned_chain::{binding, last};
use hir::ExprKind as E;

pub(super) fn zero(expr: &Expr<'_>) -> bool {
    matches!(expr.kind, E::Lit(lit) if matches!(lit.node, rustc_ast::LitKind::Int(n, _) if n.get() == 0))
}

impl<'tcx> Types<'tcx> {
    // Prove the very first loop test is false. No later path of the
    // drain method can run, and no post-loop statement may have effects.
    fn empty_drain(&self, owner: ty::AdtDef<'tcx>) -> Option<()> {
        let tcx = self.tcx;
        let body = tcx.hir_body_owned_by(owner.destructor(tcx)?.did.as_local()?);
        let check = tcx.typeck_body(body.id());
        let [param] = body.params else { return None };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let ([], only) = last(block)? else {
            return None;
        };
        let E::Loop(inner, _, hir::LoopSource::While, _) = only.kind else {
            return None;
        };
        let ([], test) = last(inner)? else {
            return None;
        };
        let E::If(cond, _, _) = test.kind else {
            return None;
        };
        let cond = strip_trivial_hir(cond);
        let E::MethodCall(_, pop, [], _) = cond.kind else {
            return None;
        };
        let predicate = check.type_dependent_def_id(cond.hir_id)?;
        if !self.is_option_method(predicate) || tcx.item_name(predicate).as_str() != "is_some" {
            return None;
        }
        let E::MethodCall(_, base, [], _) = pop.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(pop.hir_id)?;
        if !matches!(base.kind, E::Path(_))
            || local_path_binding(check, base)? != binding(param.pat)?
            || check.expr_ty_adjusted(base).peel_refs().ty_adt_def() != Some(owner)
            || tcx.trait_of_assoc(method).is_some()
            || self.option_payload(check.expr_ty(pop)).is_none()
        {
            return None;
        }
        // An inherent pop whose first operation returns None on an
        // integer zero field is inert on the all-zero constructor.
        let body = tcx.hir_body_owned_by(method.as_local()?);
        let [param] = body.params else { return None };
        let check = tcx.typeck_body(body.id());
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let (hir::StmtKind::Expr(first) | hir::StmtKind::Semi(first)) = block.stmts.first()?.kind
        else {
            return None;
        };
        let E::If(cond, early, _) = first.kind else {
            return None;
        };
        let E::Binary(op, field, rhs) = strip_trivial_hir(cond).kind else {
            return None;
        };
        let E::Field(base, _) = field.kind else {
            return None;
        };
        let E::Block(exit, None) = early.kind else {
            return None;
        };
        let ([], ret) = last(exit)? else { return None };
        let E::Ret(Some(none)) = ret.kind else {
            return None;
        };
        (op.node == hir::BinOpKind::Eq
            && zero(rhs)
            && check.expr_ty(field).is_integral()
            && check.type_dependent_def_id(cond.hir_id).is_none()
            && matches!(base.kind, E::Path(_))
            && check.expr_ty_adjusted(base).ty_adt_def() == Some(owner)
            && local_path_binding(check, base)? == binding(param.pat)?
            && loan_option_none(tcx, check, none))
        .then_some(())
    }
}

// A pruned raw-link owner may still have a fully known initial state.
// Its name stays out of ordinary type resolution: only a constructor or
// a direct return forwarding another proved constructor gets this ABI.
impl<'tcx> Types<'tcx> {
    pub(super) fn initial_declaration(&self, id: DefId, name: &str) -> Option<String> {
        let tcx = self.tcx;
        let def = tcx.adt_def(id);
        if !id.is_local()
            || !def.is_struct()
            || def.non_enum_variant().ctor.is_some()
            || tcx.data_layout.pointer_size().bits() != 64
        {
            return None;
        }
        let empty_drop = def.has_dtor(tcx);
        if empty_drop {
            self.empty_drain(def)?;
        }
        let mut params = Vec::new();
        for param in &tcx.generics_of(id).own_params {
            if !matches!(param.kind, ty::GenericParamDefKind::Type { .. }) {
                return None;
            }
            params.push(type_param_name(param.name, param.index));
        }
        let mut fields = Vec::new();
        let mut linked = false;
        for field in def.all_fields() {
            let ty = tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            let storage = if empty_drop {
                if ty.ty_adt_def().is_some_and(|d| d.is_phantom_data()) {
                    continue;
                }
                if ty.is_integral() && !wide_int(ty) {
                    self.blood(ty).ok()?
                } else {
                    let payload = self.option_payload(ty)?;
                    let nonnull = payload.ty_adt_def()?.did();
                    if nonnull.is_local()
                        || tcx.crate_name(nonnull.krate).as_str() != "core"
                        || !matches!(
                            tcx.def_path_str(nonnull).as_str(),
                            "core::ptr::NonNull" | "std::ptr::NonNull"
                        )
                    {
                        return None;
                    }
                    linked = true;
                    "Option<u64>".into()
                }
            } else if let ty::RawPtr(node, hir::Mutability::Mut) = *ty.kind() {
                let target = node.ty_adt_def()?;
                if tcx.visibility(field.did).is_public() || !target.did().is_local()
                    || !target.is_struct() || !node.is_sized(tcx, ty::TypingEnv::fully_monomorphized())
                    || !target.all_fields().any(|f| {
                        let link = tcx.type_of(f.did).instantiate_identity().skip_normalization();
                        matches!(*link.kind(), ty::RawPtr(inner, _) if inner.ty_adt_def() == Some(target))
                    })
                {
                    return None;
                }
                linked = true;
                "u64".to_string()
            } else {
                if !matches!(
                    ty.kind(),
                    ty::Param(_) | ty::Int(_) | ty::Uint(_) | ty::Bool
                ) && !ty
                    .ty_adt_def()
                    .is_some_and(|d| d.is_enum() && d.is_payloadfree() && !d.has_dtor(tcx))
                {
                    return None;
                }
                self.blood(ty).ok()?
            };
            fields.push(format!("{}: {storage}", ident(field.name)));
        }
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("<{}>", params.join(", "))
        };
        linked.then(|| format!("pub struct {name}{suffix} {{ {} }}", fields.join(", ")))
    }
}
