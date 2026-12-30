//! A projected enum retains its active variant and the live payload. Both
//! arms must forward to the same resolved operation on their own payload.
use super::*;
use hir::ExprKind as E;

pub(crate) struct Dispatch {
    method: DefId,
    variants: [String; 2],
    choice: String,
    extra: Option<String>,
    result: String,
    mutable: bool,
    fallible: bool,
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<Dispatch> {
    let tcx = types.tcx;
    let (input, args) = sig.inputs().split_first()?;
    let ty::Ref(_, holder, mode) = *input.kind() else {
        return None;
    };
    let ty::Adt(record, _) = *holder.kind() else {
        return None;
    };
    if key.args.is_some()
        || !record.did().is_local()
        || !record.is_struct()
        || record.repr().packed()
        || record.has_dtor(tcx)
        || !types.is_partial_view(holder)
        || track_caller(tcx, key.id)
        || sig.safety().is_unsafe()
        || sig.output().has_non_region_param()
        || types.borrowed(sig.output())
        || args.len() > 1
    {
        return None;
    }
    let method = tcx.opt_associated_item(key.id)?.trait_item_def_id()?;
    let owner = tcx.trait_of_assoc(method)?;
    if !owner.is_local() || tcx.generics_of(method).count() != 1 || track_caller(tcx, method) {
        return None;
    }
    // No Self-dependent argument/result or additional method parameter.
    let decl = tcx.fn_sig(method).instantiate_identity().skip_binder();
    if decl.output().has_non_region_param()
        || decl.inputs()[1..].iter().any(|t| t.has_non_region_param())
    {
        return None;
    }
    let (receiver, params) = body.params.split_first()?;
    let root = entry_fold::by_value(receiver.pat)?;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    let tail = block.expr?;
    let E::Match(place, [left, right], hir::MatchSource::Normal) = tail.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, borrow, field) = place.kind else {
        return None;
    };
    let E::Field(base, _) = field.kind else {
        return None;
    };
    let ty::Adt(sum, _) = *check.expr_ty(field).kind() else {
        return None;
    };
    if mode != borrow
        || !sum.is_enum()
        || !sum.did().is_local()
        || sum.variants().len() != 2
        || sum.has_dtor(tcx)
        || !matches!(base.kind, E::Path(_))
        || loan_path_local(check, base)? != root
        || !builtin_reborrow(check.expr_adjustments(base))
        || !check.expr_adjustments(field).is_empty()
        || !check.expr_adjustments(place).is_empty()
        || !check.expr_adjustments(tail).is_empty()
    {
        return None;
    }
    let mut seen = HashSet::new();
    for arm in [left, right] {
        let PatKind::TupleStruct(ref path, [slot], dots) = arm.pat.kind else {
            return None;
        };
        let ctor = check.qpath_res(path, arm.pat.hir_id).opt_def_id()?;
        let variant = sum
            .variants()
            .iter()
            .find(|v| v.ctor_def_id() == Some(ctor))?;
        let E::MethodCall(_, payload, actual, _) = arm.body.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some()
            || arm.guard.is_some()
            || !seen.insert(ctor)
            || variant.fields.len() != 1
            || check.type_dependent_def_id(arm.body.hir_id)? != method
            || !matches!(payload.kind, E::Path(_))
            || loan_path_local(check, payload)? != entry_fold::by_value(slot)?
            || !builtin_reborrow(check.expr_adjustments(payload))
            || actual.len() != params.len()
            || !check.expr_adjustments(arm.body).is_empty()
        {
            return None;
        }
        let ty::Ref(_, target, mutability) = *check.expr_ty(payload).kind() else {
            return None;
        };
        if mutability != mode || check.node_args(arm.body.hir_id).type_at(0) != target {
            return None;
        }
        for (param, arg) in params.iter().zip(actual) {
            if !matches!(arg.kind, E::Path(_))
                || loan_path_local(check, arg)? != entry_fold::by_value(param.pat)?
                || !check.expr_adjustments(arg).is_empty()
            {
                return None;
            }
        }
    }
    let extra = match args {
        [] => None,
        [t] if t.is_adt()
            && !types.borrowed(*t)
            && !types.is_copy(*t)
            && !types.is_partial_view(*t) =>
        {
            Some(types.blood(*t).ok()?)
        }
        _ => return None,
    };
    let mut variants = sum.variants().iter().map(|v| ident(v.name));
    let variants = [variants.next()?, variants.next()?];
    if variants[0] == variants[1] {
        return None;
    }
    Some(Dispatch {
        method,
        variants,
        choice: format!(
            "BaChoice_{}",
            tcx.def_path_str(sum.did()).replace("::", "_")
        ),
        extra,
        result: types.blood(sig.output()).ok()?,
        mutable: mode == hir::Mutability::Mut,
        fallible: result_parts(tcx, sig.output()).is_some(),
    })
}

impl Dispatch {
    pub(super) fn signature(&self, types: &Types<'_>, f: &mut Function<'_>) {
        let bound = trait_name(types.tcx, types.tcx.parent(self.method));
        let choice = &self.choice;
        let [a, b] = &self.variants;
        types.witness_declarations.borrow_mut().insert(
            choice.clone(),
            format!("pub enum {choice}<L, R> {{ {a} {{ data: L }}, {b} {{ data: R }} }}"),
        );
        f.generics = vec![format!("L: {bound}"), format!("R: {bound}")];
        f.params.push(("this".into(), format!("{choice}<L, R>")));
        if self.mutable {
            f.effects.mutable.insert(0);
        }
        if let Some(ty) = &self.extra {
            f.params.push(("value".into(), ty.clone()));
            f.owned.insert(1);
        }
        f.erased_borrows = true;
        f.error_value = self.fallible;
        f.output = self.result.clone();
    }

    pub(super) fn render<'tcx>(
        &self,
        tcx: TyCtxt<'tcx>,
        operations: &mut Vec<Operation<'tcx>>,
    ) -> String {
        let owner = tcx.parent(self.method);
        let name = ident(tcx.item_name(self.method));
        let bound = trait_name(tcx, owner);
        let (access, transfer) = if self.mutable {
            ("mut ", "move ")
        } else {
            ("", "")
        };
        let arg = self
            .extra
            .as_ref()
            .map(|ty| format!(", move arg1: {ty}"))
            .unwrap_or_default();
        let value = if self.extra.is_some() {
            ", move value"
        } else {
            ""
        };
        let result = &self.result;
        operations.push(Operation {
            owner,
            method: self.method,
            declaration: format!("fn {name}({access}arg0: Self{arg}) -> {result}"),
            result: result.clone(),
            name: name.clone(),
            arg_count: 1 + usize::from(self.extra.is_some()),
            fallible: self.fallible,
            error_value: false,
            constant: false,
            projection: None,
            method_types: vec![],
            nested_witness: None,
            witness: None,
            byte_buffer_args: vec![],
        });
        let call = format!("{bound}.{name}({access}item{value})");
        let arm = |variant: &str| {
            let expr = if self.mutable {
                // The operation returns Result as a value. Restore the
                // mutated payload before returning either Ok or Err.
                let choice = &self.choice;
                format!(
                    "{{\n            let result = {call}\n            \
                     this = {choice}<L, R>.{variant} {{ data: move item }}\n            result\n        }}"
                )
            } else {
                call.clone()
            };
            format!(".{variant} {{ data: item }} => {expr}")
        };
        let arms = self.variants.each_ref().map(|v| arm(v)).join(",\n        ");
        format!("{{\n    match {transfer}this {{\n        {arms}\n    }}\n}}")
    }
}
