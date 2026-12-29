//! Move out of an opaque field under the caller's exclusive loan. Each
//! operation replaces its field before evaluating the next tuple component.
use super::cell_path::CellPath;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;

#[derive(PartialEq)]
struct Take {
    path: CellPath,
    optional: bool,
}

pub(crate) struct FieldTake {
    fields: Vec<Take>,
    forward: Option<(DefId, hir::HirId)>,
}

impl Take {
    fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let result = check.expr_ty(expr);
        if !check.expr_adjustments(expr).is_empty() {
            return None;
        }
        let optional = types.option_payload(result).is_some();
        let place = match expr.kind {
            E::MethodCall(_, field, [], _) if optional => {
                let method = check.type_dependent_def_id(expr.hir_id)?;
                if !types.is_option_method(method)
                    || tcx.item_name(method).as_str() != "take"
                    || !builtin_reborrow(check.expr_adjustments(field))
                    || !matches!(*check.expr_ty_adjusted(field).kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == result)
                {
                    return None;
                }
                field
            }
            E::Call(fun, [arg]) => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, field) = arg.kind else {
                    return None;
                };
                // Only accept core's take and defaults with an inert replacement.
                if id.krate != tcx.lang_items().get(crate::LangItem::Option)?.krate
                    || tcx.item_name(id).as_str() != "take"
                    || tcx.def_kind(tcx.parent(id)) != DefKind::Mod
                    || tcx.parent(id).is_crate_root()
                    || !tcx.parent(tcx.parent(id)).is_crate_root()
                    || tcx.item_name(tcx.parent(id)).as_str() != "mem"
                    || !check.expr_adjustments(fun).is_empty()
                    || !check.expr_adjustments(field).is_empty()
                    || !builtin_reborrow(check.expr_adjustments(arg))
                    || !matches!(*check.expr_ty_adjusted(arg).kind(),ty::Ref(_,t,hir::Mutability::Mut) if t==result)
                    || !(optional
                        || (types.vec_element(result).is_some()
                            && matches!(*result.kind(), ty::Adt(_, args) if types.global_allocator(args))))
                {
                    return None;
                }
                field
            }
            _ => return None,
        };
        if check.expr_ty(place) != result {
            return None;
        }
        let path = CellPath::project(types, body, place, hir::Mutability::Mut)?;
        Some(Self { path, optional })
    }

    fn owner(&self) -> String {
        format!("BaTaken{}", self.path.name())
    }

    fn output(&self) -> String {
        let owner = self.owner();
        if self.optional {
            format!("Option<{owner}>")
        } else {
            owner
        }
    }
}

impl FieldTake {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        result: Ty<'tcx>,
        represented: bool,
    ) -> Option<Self> {
        let tcx = types.tcx;
        if result.has_non_region_param() {
            return None;
        }
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let id = body.id().hir_id.owner.def_id;
            let check = tcx.typeck_body(body.id());
            let (first, rest) = body.params.split_first()?;
            let tail = direct_tail(body.value)?;
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let sig = tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_normalization()
                .skip_binder();
            // A hidden return type must not expose its concrete tuple slots.
            if sig.output().has_aliases()
                || track_caller(tcx, id.to_def_id())
                || !matches!(
                    check.pat_ty(first.pat).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                )
                || !check.expr_adjustments(tail).is_empty()
                || tcx.erase_and_anonymize_regions(check.expr_ty(tail))
                    != tcx.erase_and_anonymize_regions(result)
                || sig
                    .output()
                    .walk()
                    .any(|a| a.as_region().is_some_and(|r| !r.is_static()))
                || rest.iter().any(|param| {
                    let t = check.pat_ty(param.pat);
                    !scalar(t)
                        && !(matches!(t.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, t))
                })
            {
                return None;
            }
            if let E::Call(fun, [base, args @ ..]) = tail.kind
                && parameter(body, base) == Some(0)
            {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if !check.expr_adjustments(fun).is_empty()
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || check.expr_ty_adjusted(base) != check.expr_ty(base)
                    || args.iter().any(|e| {
                        !check.expr_adjustments(e).is_empty()
                            || !(parameter(body, e).is_some_and(|i| i > 0)
                                || matches!(e.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((target, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                continue;
            }
            // Decide at the actual field access. The forwarding function
            // alone cannot tell if the destination has a usable view.
            let field_visible = if forward.is_some() {
                types
                    .input_type(body, 0, check.pat_ty(first.pat), None)
                    .is_ok()
            } else {
                represented
            };
            if field_visible {
                return None;
            }
            let components = match tail.kind {
                E::Tup(parts) if parts.len() >= 2 => parts,
                _ => std::slice::from_ref(tail),
            };
            let fields = components
                .iter()
                .map(|e| Take::prove(types, body, e))
                .collect::<Option<Vec<_>>>()?;
            return Some(Self { fields, forward });
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.fields == next.fields
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        self.fields[0].path.input(types)
    }

    pub(crate) fn output(&self, types: &Types<'_>) -> Code {
        let mut outputs = Vec::new();
        for take in &self.fields {
            let name = take.owner();
            let decl = format!("pub linear struct {name} {{ ticket: u64 }}");
            if types
                .witness_declarations
                .borrow_mut()
                .entry(name)
                .or_insert_with(|| decl.clone())
                != &decl
            {
                return Err("conflicting field transfer owner".into());
            }
            outputs.push(take.output());
        }
        Ok(if outputs.len() == 1 {
            outputs.remove(0)
        } else {
            format!("({})", outputs.join(", "))
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn field_take_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &FieldTake,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let receiver = &self.program.functions[&self.key].params[0].0;
        let mut calls = Vec::new();
        for take in &proof.fields {
            let path = take.path.describe(self.tcx);
            let service = format!("BaTake{}", take.path.name());
            if self.unique_local(service.clone()) != service {
                return Err("shadowed field transfer service".into());
            }
            let owner = take.owner();
            let result = take.output();
            let empty = if take.optional {
                "None"
            } else {
                "an empty Vec"
            };
            let decl = format!(
                "pub service {service} {{
    // {path}
    // Replace with {empty} under exclusive access. Move the old value without cloning.
    // Release drops one owner. Drain pending owners on host unwind.
    fn take(token: u64) -> {result};
    fn release(move value: {owner});
}}"
            );
            if self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| decl.clone())
                != &decl
            {
                return Err("conflicting field transfer service".into());
            }
            self.effects.needs.insert(service.clone());
            calls.push(format!("move {service}.take({receiver}.token)"));
        }
        let value = if calls.len() == 1 {
            calls.remove(0)
        } else {
            format!("move ({})", calls.join(", "))
        };
        Ok(format!("{{\n    {value}\n}}"))
    }
}
