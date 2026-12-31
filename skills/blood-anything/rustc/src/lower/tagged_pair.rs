//! Two tagged handles to a fresh Rc<RefCell<S>> can cross the boundary
//! together. A single linear value carries S and both tags, never two
//! snapshots. The host adopts it into one cell with two strong owners
//! and lends that cell to each subsequent tagged loan.
use super::*;
use crate::types::Types;
use hir::{BindingMode, HirId};

const NAME: &str = "BaTaggedRcPair";

pub(crate) enum TaggedPair<'tcx> {
    Fresh {
        init: &'tcx Expr<'tcx>,
        first: bool,
        second: bool,
    },
    Forward {
        target: DefId,
        argument: HirId,
    },
}

fn local(check: &TypeckResults<'_>, value: &Expr<'_>, binding: HirId) -> bool {
    matches!(value.kind, E::Path(ref path) if check.qpath_res(path, value.hir_id) == Res::Local(binding))
        && check.expr_adjustments(value).is_empty()
}

fn binding<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<(HirId, &'tcx Expr<'tcx>)> {
    let StmtKind::Let(decl) = stmt.kind else {
        return None;
    };
    let PatKind::Binding(BindingMode::NONE, id, _, None) = decl.pat.kind else {
        return None;
    };
    decl.els.is_none().then_some((id, decl.init?))
}

// A fresh record takes the only input by value exactly once. Other
// fields may contain primitive literals or empty standard collections.
fn state<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    init: &Expr<'tcx>,
    input: HirId,
) -> Option<()> {
    let E::Struct(_, fields, hir::StructTailExpr::None) = init.kind else {
        return None;
    };
    let mut source = Some(input);
    for field in fields {
        let value = field.expr;
        if !check.expr_adjustments(value).is_empty() {
            return None;
        }
        if local(check, value, input) {
            source.take()?;
            continue;
        }
        let ty = check.expr_ty(value);
        if matches!(value.kind, E::Lit(_)) && ty.is_primitive() {
            continue;
        }
        let E::Call(fun, []) = value.kind else {
            return None;
        };
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::AssocFn, method) = check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        let def = ty.ty_adt_def()?;
        if tcx.trait_of_assoc(method).is_some()
            || tcx
                .type_of(tcx.impl_of_assoc(method)?)
                .skip_binder()
                .ty_adt_def()?
                != def
            || tcx.item_name(method).as_str() != "new"
            || ![
                sym::Vec,
                rustc_span::Symbol::intern("VecDeque"),
                rustc_span::Symbol::intern("LinkedList"),
            ]
            .iter()
            .any(|&item| tcx.is_diagnostic_item(item, def.did()))
        {
            return None;
        }
    }
    source.is_none().then_some(())
}

impl<'tcx> TaggedPair<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<(Self, Ty<'tcx>)> {
        let tcx = types.tcx;
        let ty::Tuple(parts) = *output.kind() else {
            return None;
        };
        if parts.len() != 2 || parts[0] != parts[1] {
            return None;
        }
        let handle = parts[0];
        let ty::Adt(def, args) = *handle.kind() else {
            return None;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || def.all_fields().count() != 2
            || types.names.contains_key(&def.did())
            || types.names.values().any(|s| s == NAME)
        {
            return None;
        }
        let field = def
            .all_fields()
            .find(|f| f.ty(tcx, args).skip_normalization().is_bool())?;
        let shared = def.all_fields().find(|f| f.did != field.did)?;
        // A declared field may contain a non-rigid associated projection
        // where typeck has already made the same projection rigid.
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        let rc = tcx
            .try_normalize_erasing_regions(env, shared.ty(tcx, args))
            .ok()?;
        let cell = types.rc_target(rc)?;
        let ty::Adt(refcell, inner) = *cell.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::RefCell, refcell.did()) {
            return None;
        }
        let payload = inner.type_at(0);
        let data = payload.ty_adt_def()?;
        if !data.is_struct()
            || !data.did().is_local()
            || data.has_dtor(tcx)
            || !types.names.contains_key(&data.did())
        {
            return None;
        }
        let [param] = body.params else { return None };
        let PatKind::Binding(BindingMode::NONE, input, _, None) = param.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let tail = block.expr?;
        let check = tcx.typeck_body(body.id());
        let plain = |e: &Expr<'tcx>| check.expr_adjustments(e).is_empty();
        if !plain(body.value) || !plain(tail) || !check.pat_ty(param.pat).is_param(0) {
            return None;
        }
        if let ([], E::Call(fun, [arg])) = (block.stmts, tail.kind) {
            let E::Path(ref path) = fun.kind else {
                return None;
            };
            let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                return None;
            };
            if !target.is_local() || !local(check, arg, input) || check.expr_ty(tail) != output {
                return None;
            }
            return Some((
                Self::Forward {
                    target,
                    argument: arg.hir_id,
                },
                payload,
            ));
        }
        let [start, a, b] = block.stmts else {
            return None;
        };
        let (stored, init) = binding(start)?;
        if !plain(init) || check.expr_ty(init) != payload {
            return None;
        }
        state(tcx, check, init, input)?;
        let half = |stmt: &hir::Stmt<'tcx>| {
            let (id, value) = binding(stmt)?;
            let E::Struct(_, fields, hir::StructTailExpr::None) = value.kind else {
                return None;
            };
            let flag = fields.iter().find(|f| f.ident.name == field.name)?.expr;
            let ptr = fields.iter().find(|f| f.ident.name == shared.name)?.expr;
            let E::Lit(lit) = flag.kind else { return None };
            let LitKind::Bool(tag) = lit.node else {
                return None;
            };
            (plain(value)
                && plain(flag)
                && plain(ptr)
                && check.expr_ty(value) == handle
                && check.expr_ty(ptr) == rc)
                .then_some((id, ptr, tag))
        };
        let (left, fresh, first) = half(a)?;
        let (right, clone, second) = half(b)?;
        let wrapped = new_argument(tcx, check, fresh, sym::Rc)?;
        let owner = new_argument(tcx, check, wrapped, sym::RefCell)?;
        if !plain(wrapped) || check.expr_ty(wrapped) != cell || !local(check, owner, stored) {
            return None;
        }
        let E::MethodCall(_, receiver, [], _) = clone.kind else {
            return None;
        };
        let E::Field(base, selected) = receiver.kind else {
            return None;
        };
        let E::Tup([x, y]) = tail.kind else {
            return None;
        };
        if !local(check, base, left)
            || selected.name != shared.name
            || !tcx.is_lang_item(
                check.type_dependent_def_id(clone.hir_id)?,
                crate::LangItem::CloneFn,
            )
            || check.node_args(clone.hir_id).type_at(0) != rc
            || !matches!(check.expr_adjustments(receiver), [adj] if matches!(adj.kind, Adjust::Borrow(_)))
            || !local(check, x, left)
            || !local(check, y, right)
        {
            return None;
        }
        Some((
            Self::Fresh {
                init,
                first,
                second,
            },
            payload,
        ))
    }

    pub(crate) fn output(&self, state: &str) -> String {
        format!("{NAME}<{state}>")
    }

    pub(super) fn forwards(&self, target: DefId, args: &[&Expr<'_>]) -> bool {
        matches!(self, Self::Forward { target: id, argument } if *id == target
            && matches!(args, [arg] if arg.hir_id == *argument))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn tagged_pair_body(
        &mut self,
        pair: &TaggedPair<'tcx>,
        body: &'tcx hir::Body<'tcx>,
    ) -> Code {
        match pair {
            TaggedPair::Fresh {
                init,
                first,
                second,
            } => {
                let state = self.expr(init)?;
                let ty = &self.program.functions[&self.key].output;
                self.program.types.witness_declarations.borrow_mut().insert(
                    NAME.into(),
                    format!(
                        "pub linear struct {NAME}<S> {{ state: S, first: bool, second: bool }}"
                    ),
                );
                Ok(format!(
                    "{{\n    {ty} {{ state: move {state}, first: {first}, second: {second} }}\n}}"
                ))
            }
            TaggedPair::Forward { target, .. } => {
                if !self
                    .program
                    .functions
                    .get(&Key::original(*target))
                    .is_some_and(|f| matches!(f.tagged_pair, Some(TaggedPair::Fresh { .. })))
                {
                    return Err("unproved tagged Rc constructor".into());
                }
                self.expr(body.value)
            }
        }
    }
}
