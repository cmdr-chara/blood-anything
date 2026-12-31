//! Some default methods take a record wrapping a shared slice and only use
//! it as an implementation of a supertrait. Keep that implementation generic
//! in Blood. Its reader witness has the same associated type as the receiver.
//! No field, borrowed result or write may cross this boundary.
use super::*;
use crate::program::{builtin_reborrow, loan_path_local};
use crate::types::{Types, associated_types, trait_includes, trait_name};

pub(crate) struct SliceReader {
    owner: DefId,
    item: String,
    methods: HashSet<hir::HirId>,
    helpers: HashMap<hir::HirId, DefId>,
}

impl SliceReader {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        id: DefId,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let [receiver, input, rest @ ..] = sig.inputs() else {
            return None;
        };
        let ty::Adt(def, args) = *input.kind() else {
            return None;
        };
        let [storage, item] = args.as_slice() else {
            return None;
        };
        let storage = storage.as_type()?;
        let item = item.as_type()?;
        let ty::Alias(_, projection) = item.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = projection.kind else {
            return None;
        };
        let owner = tcx.parent(def_id);
        let env = ty::TypingEnv::post_analysis(tcx, id);
        if !matches!(receiver.kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == tcx.types.self_param)
            || tcx.generics_of(id).count() != 1
            || tcx.generics_of(owner).count() != 1
            || !rest.iter().all(|t| t.is_integral())
            || !result_parts(tcx, sig.output())
                .is_some_and(|(v, e)| v.is_unit() && !types.borrowed(e))
            || !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || !crate::types::shared_slice(storage)
            || input.needs_drop(tcx, env)
            || !tcx.type_is_copy_modulo_regions(env, item)
            || !owner.is_local()
            || !trait_includes(tcx, tcx.trait_of_assoc(id)?, owner)
            || associated_types(tcx, owner) != [def_id]
            || projection.args.len() != 1
            || projection.args.type_at(0) != tcx.types.self_param
        {
            return None;
        }
        let projected = Ty::new_projection(tcx, ty::IsRigid::No, def_id, [*input]);
        if tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(projected))
            .ok()?
            != item
        {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = body.params[1].pat.kind
        else {
            return None;
        };
        struct Uses<'tcx> {
            tcx: TyCtxt<'tcx>,
            check: &'tcx TypeckResults<'tcx>,
            root: hir::HirId,
            reader: SliceReader,
            invalid: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Uses<'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                let check = self.check;
                let tcx = self.tcx;
                if let E::MethodCall(_, receiver, args, _) = e.kind
                    && loan_path_local(check, receiver) == Some(self.root)
                    && builtin_reborrow(check.expr_adjustments(receiver))
                    && matches!(
                        check.expr_ty_adjusted(receiver).kind(),
                        ty::Ref(_, _, hir::Mutability::Not)
                    )
                    && let Some(method) = check.type_dependent_def_id(e.hir_id)
                    && tcx.trait_of_assoc(method) == Some(self.reader.owner)
                    && check.node_args(e.hir_id).len() == 1
                    && check.node_args(e.hir_id).type_at(0) == check.expr_ty(receiver)
                    && args.iter().all(|a| check.expr_ty_adjusted(a).is_integral())
                    && !tcx
                        .fn_sig(method)
                        .instantiate_identity()
                        .skip_normalization()
                        .skip_binder()
                        .safety()
                        .is_unsafe()
                    && (check.expr_ty(e).is_integral()
                        || matches!(check.expr_ty(e).kind(), ty::Alias(..)))
                {
                    self.reader.methods.insert(e.hir_id);
                    for arg in args {
                        self.visit_expr(arg);
                    }
                    return;
                }
                if let E::Call(fun, [arg, rest @ ..]) = e.kind
                    && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, src) = arg.kind
                    && loan_path_local(check, src) == Some(self.root)
                    && check.expr_adjustments(src).is_empty()
                    && builtin_reborrow(check.expr_adjustments(arg))
                    && matches!(fun.kind, E::Path(_))
                    && let ty::FnDef(helper, _) = *check.expr_ty(fun).kind()
                    && helper.is_local()
                    && !track_caller(tcx, helper)
                    && tcx.generics_of(helper).count() == 1
                    && let decl = tcx
                        .fn_sig(helper)
                        .instantiate_identity()
                        .skip_normalization()
                        .skip_binder()
                    && !decl.safety().is_unsafe()
                    && !decl.output().has_non_region_param()
                    && !decl
                        .output()
                        .walk()
                        .any(|a| a.as_type().is_some_and(|ty| ty.is_ref()))
                    && matches!(decl.inputs(), [v, rest @ ..]
                        if matches!(v.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(0))
                        && rest.iter().all(|arg| arg.is_integral()))
                    && tcx.param_env(helper).caller_bounds().any(|clause| {
                        clause.as_trait_clause().is_some_and(|c| {
                            c.skip_binder().def_id() == self.reader.owner
                                && c.skip_binder().self_ty().is_param(0)
                        })
                    })
                {
                    self.reader.helpers.insert(e.hir_id, helper);
                    for arg in rest {
                        self.visit_expr(arg);
                    }
                    return;
                }
                self.invalid |= loan_path_local(check, e) == Some(self.root)
                    || matches!(e.kind, E::Closure(..));
                intravisit::walk_expr(self, e);
            }
        }
        let mut uses = Uses {
            tcx,
            check: tcx.typeck_body(body.id()),
            root: binding,
            invalid: false,
            reader: SliceReader {
                owner,
                item: types.blood(item).ok()?,
                methods: HashSet::new(),
                helpers: HashMap::new(),
            },
        };
        intravisit::Visitor::visit_expr(&mut uses, body.value);
        (!uses.invalid && !uses.reader.methods.is_empty()).then_some(uses.reader)
    }

    pub(crate) fn bound(&self, tcx: TyCtxt<'_>) -> String {
        format!(
            "BaSliceReader: {}<{}> + std.Storable",
            trait_name(tcx, self.owner),
            self.item
        )
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn slice_reader_call(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let f = &self.program.functions[&self.key];
        let reader = f.slice_reader.as_ref()?;
        if reader.methods.contains(&e.hir_id)
            && let E::MethodCall(_, receiver, args, _) = e.kind
        {
            let method = self.check.type_dependent_def_id(e.hir_id)?;
            let args = std::iter::once(receiver).chain(args).collect::<Vec<_>>();
            // This selects the shared witness declaration. The expression
            // still passes the original reader, never the mutable target.
            let site = self.tcx.mk_args(&[self.tcx.types.self_param.into()]);
            return Some(self.call_operation_with_site(
                e,
                reader.owner,
                method,
                &args,
                false,
                Some(site),
            ));
        }
        let key = Key::original(*reader.helpers.get(&e.hir_id)?);
        let E::Call(_, [_, rest @ ..]) = e.kind else {
            return None;
        };
        Some((|| {
            let helper = self
                .program
                .functions
                .get(&key)
                .ok_or("missing reader helper")?;
            let [element, view] = helper.generics.as_slice() else {
                return Err("unsupported slice reader bounds".into());
            };
            let (item, item_bounds) = element.split_once(": ").ok_or("missing reader item")?;
            let (input, bounds) = view.split_once(": ").ok_or("missing reader bound")?;
            let witness = format!("{}<{item}>", trait_name(self.tcx, reader.owner));
            if !item_bounds
                .split(" + ")
                .all(|b| matches!(b, "Copy" | "std.Storable"))
                || !bounds.split(" + ").any(|b| b == witness)
                || !bounds
                    .split(" + ")
                    .all(|b| b == witness || b == "std.Storable")
                || helper.params.first().is_none_or(|(_, ty)| ty != input)
                || !helper.effects.mutable.is_empty()
                || !helper.effects.fails.is_empty()
                || !helper.owned.is_empty()
                || helper.erased_borrows
                || helper.params.len() != rest.len() + 1
            {
                return Err("unsupported slice reader helper".into());
            }
            let mut values = vec![f.params[1].0.clone()];
            for arg in rest {
                values.push(self.expr(arg)?);
            }
            self.calls.push(Call {
                target: key,
                handles_error: false,
                origins: vec![None; values.len()],
            });
            Ok(format!(
                "{}<{}, BaSliceReader>({})",
                helper.name,
                reader.item,
                values.join(", ")
            ))
        })())
    }
}
