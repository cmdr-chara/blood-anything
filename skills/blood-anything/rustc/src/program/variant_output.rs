//! Keep one output-only variant through returns and resolved forwarding calls.
//! A consumer never gets an ordinary type mapping for the opaque enum.
use super::*;
use hir::intravisit::{self, Visitor};

#[derive(Default)]
pub(crate) struct VariantOutput {
    constructors: HashSet<hir::HirId>,
    calls: HashMap<hir::HirId, DefId>,
}

#[derive(Default)]
struct Exits<'tcx> {
    values: Vec<&'tcx Expr<'tcx>>,
    unsupported: bool,
}

impl<'tcx> Visitor<'tcx> for Exits<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            ExprKind::Ret(Some(value)) => self.values.push(value),
            ExprKind::Ret(None) | ExprKind::Become(..) => self.unsupported = true,
            // A closure has its own return destination.
            ExprKind::Closure(..) => return,
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl VariantOutput {
    pub(crate) fn constructs(&self, id: hir::HirId) -> bool {
        self.constructors.contains(&id)
    }

    pub(crate) fn forwards(&self, id: hir::HirId, target: DefId) -> bool {
        self.calls.get(&id) == Some(&target)
    }

    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<(Self, String)> {
        let ty::Adt(def, args) = *output.kind() else {
            return None;
        };
        if !def.is_enum() || !args.is_empty() || def.has_dtor(types.tcx) {
            return None;
        }
        Self::scan(types, body, output, &mut HashMap::new())
    }

    fn scan<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
        resolved: &mut HashMap<DefId, Option<String>>,
    ) -> Option<(Self, String)> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let mut exits = Exits::default();
        exits.visit_expr(body.value);
        if exits.unsupported {
            return None;
        }
        exits.values.push(body.value);
        let mut proof = Self::default();
        let mut witness = None;
        while let Some(expr) = exits.values.pop() {
            if check.expr_ty(expr).is_never() {
                continue;
            }
            if check.expr_ty(expr) != output || !check.expr_adjustments(expr).is_empty() {
                return None;
            }
            match expr.kind {
                ExprKind::DropTemps(inner) | ExprKind::Use(inner, _) => {
                    exits.values.push(inner);
                    continue;
                }
                ExprKind::Block(block, None) => {
                    exits.values.push(block.expr?);
                    continue;
                }
                ExprKind::If(_, yes, Some(no)) => {
                    exits.values.extend([yes, no]);
                    continue;
                }
                ExprKind::Match(_, arms, hir::MatchSource::Normal) => {
                    exits.values.extend(arms.iter().map(|arm| arm.body));
                    continue;
                }
                _ => {}
            }
            let name = if let Some(name) = types.output_variant(body, expr, output) {
                proof.constructors.insert(expr.hir_id);
                name
            } else {
                let target = match expr.kind {
                    ExprKind::Call(fun, _) => {
                        let ExprKind::Path(ref path) = fun.kind else {
                            return None;
                        };
                        let Res::Def(DefKind::Fn | DefKind::AssocFn, id) =
                            check.qpath_res(path, fun.hir_id)
                        else {
                            return None;
                        };
                        id
                    }
                    ExprKind::MethodCall(..) => check.type_dependent_def_id(expr.hir_id)?,
                    _ => return None,
                };
                if tcx.trait_of_assoc(target).is_some()
                    || normalized_signature(tcx, Key::original(target))
                        .ok()?
                        .output()
                        != output
                {
                    return None;
                }
                proof.calls.insert(expr.hir_id, target);
                if let Some(local) = target.as_local() {
                    // A pending target has no independent witness yet.
                    if let Some(name) = resolved.get(&target) {
                        name.clone()?
                    } else {
                        resolved.insert(target, None);
                        let nested = tcx.hir_maybe_body_owned_by(local)?;
                        let (_, name) = Self::scan(types, nested, output, resolved)?;
                        resolved.insert(target, Some(name.clone()));
                        name
                    }
                } else {
                    types.imported_variants.get(&target)?.clone()
                }
            };
            if witness.as_ref().is_some_and(|prior| *prior != name) {
                return None;
            }
            witness = Some(name);
        }
        Some((proof, witness?))
    }
}

impl VariantOutput {
    pub(super) fn initial<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<(Self, String)> {
        let ty::Adt(def, args) = *output.kind() else {
            return None;
        };
        let name = types.initial_records.get(&def.did())?;
        let check = types.tcx.typeck_body(body.id());
        let tail = direct_tail(body.value)?;
        let mut exits = Exits::default();
        exits.visit_expr(body.value);
        if exits.unsupported || !exits.values.is_empty() || !check.expr_adjustments(tail).is_empty()
        {
            return None;
        }
        let mut proof = Self::default();
        match tail.kind {
            ExprKind::Struct(_, fields, hir::StructTailExpr::None) => {
                if def.has_dtor(types.tcx) {
                    for field in fields {
                        let expr = field.expr;
                        let ty = check.expr_ty(expr);
                        if !check.expr_adjustments(expr).is_empty()
                            || !(initial_record::zero(expr)
                                || loan_option_none(types.tcx, check, expr)
                                || ty.ty_adt_def().is_some_and(|d| d.is_phantom_data())
                                    && matches!(expr.kind, ExprKind::Path(ref path)
                                        if matches!(check.qpath_res(path, expr.hir_id), Res::Def(DefKind::Ctor(..), _))))
                        {
                            return None;
                        }
                    }
                }
                proof.constructors.insert(tail.hir_id);
            }
            ExprKind::Call(fun, _)
                if let ExprKind::Path(ref path) = fun.kind
                    && let Res::Def(DefKind::Fn | DefKind::AssocFn, target) =
                        check.qpath_res(path, fun.hir_id) =>
            {
                let target = if types
                    .tcx
                    .is_diagnostic_item(rustc_span::sym::default_fn, target)
                {
                    let env =
                        ty::TypingEnv::post_analysis(types.tcx, body.value.hir_id.owner.def_id);
                    ty::Instance::try_resolve(
                        types.tcx,
                        env,
                        target,
                        types.tcx.mk_args(&[output.into()]),
                    )
                    .ok()??
                    .def_id()
                } else {
                    target
                };
                if !target.is_local() || types.tcx.trait_of_assoc(target).is_some() {
                    return None;
                }
                proof.calls.insert(tail.hir_id, target);
            }
            _ => return None,
        }
        let params = args
            .types()
            .map(|t| types.blood(t))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("<{}>", params.join(", "))
        };
        Some((proof, format!("{name}{suffix}")))
    }
}
