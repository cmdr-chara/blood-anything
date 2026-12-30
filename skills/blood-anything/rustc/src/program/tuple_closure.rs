//! A returned closure can store a shared view. Clone the captured value
//! on each call, then transfer the tuple fields in their HIR order.
use super::*;
use hir::ExprKind as E;

pub(super) struct TupleClosure {
    item: ty::ParamTy,
    order: Vec<usize>,
    clone_trait: DefId,
}

pub(super) fn prove<'tcx>(
    tcx: TyCtxt<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<TupleClosure> {
    let [source] = body.params else { return None };
    let [input_type] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, item, hir::Mutability::Not) = *input_type.kind() else {
        return None;
    };
    let ty::Param(parameter) = *item.kind() else {
        return None;
    };
    if key.args.is_some()
        || tcx.generics_of(key.id).count() != 1
        || tcx.def_kind(key.id) != DefKind::Fn
        || !matches!(sig.output().kind(), ty::Closure(..))
    {
        return None;
    }
    let source = entry_fold::by_value(source.pat)?;
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    let tail = block.expr?;
    let E::Closure(closure) = tail.kind else {
        return None;
    };
    let check = tcx.typeck(key.id.expect_local());
    let [capture] = tcx.closure_captures(closure.def_id) else {
        return None;
    };
    if capture.get_root_variable() != source
        || !capture.place.projections.is_empty()
        || !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
        || !check.expr_adjustments(tail).is_empty()
        || tcx.erase_and_anonymize_regions(check.expr_ty(tail)) != sig.output()
    {
        return None;
    }
    let callback = tcx.hir_body(closure.body);
    let [input] = callback.params else {
        return None;
    };
    let PatKind::Tuple(parts, dots) = input.pat.kind else {
        return None;
    };
    let ty::Tuple(fields) = *check.pat_ty(input.pat).kind() else {
        return None;
    };
    let E::Tup([head, rest @ ..]) = callback.value.kind else {
        return None;
    };
    if dots.as_opt_usize().is_some()
        || parts.is_empty()
        || parts.len() != rest.len()
        || fields.len() != parts.len()
        || !fields.iter().all(|t| t == item)
        || !check.expr_adjustments(callback.value).is_empty()
    {
        return None;
    }
    let E::MethodCall(_, base, [], _) = head.kind else {
        return None;
    };
    if check.type_dependent_def_id(head.hir_id)? != tcx.lang_items().clone_fn()?
        || check.node_args(head.hir_id).type_at(0) != item
        || check.expr_ty(head) != item
        || !check.expr_adjustments(head).is_empty()
        || !matches!(base.kind, E::Path(_))
        || loan_path_local(check, base)? != source
        || !builtin_reborrow(check.expr_adjustments(base))
    {
        return None;
    }
    let bindings = parts
        .iter()
        .map(entry_fold::by_value)
        .collect::<Option<Vec<_>>>()?;
    let mut order = Vec::new();
    for value in rest {
        if !matches!(value.kind, E::Path(_)) {
            return None;
        }
        let local = loan_path_local(check, value)?;
        let index = bindings.iter().position(|id| *id == local)?;
        if order.contains(&index)
            || check.expr_ty(value) != item
            || !check.expr_adjustments(value).is_empty()
        {
            return None;
        }
        order.push(index);
    }
    Some(TupleClosure {
        item: parameter,
        order,
        clone_trait: tcx.lang_items().clone_trait()?,
    })
}

impl TupleClosure {
    pub(super) fn signature(&self, types: &Types<'_>, f: &mut Function<'_>) {
        let item = type_param_name(self.item.name, self.item.index);
        let bound = trait_name(types.tcx, self.clone_trait);
        let name = format!("BaTupleClosure_{}", f.name);
        f.params.push(("source".into(), format!("view {item}")));
        f.generics.push(format!("{item}: {bound}"));
        f.output = format!("{name}<{item}>");
        f.shared_view_input = Some(0);
        f.tuple_closure = Some(name.clone());

        let n = self.order.len();
        let tuple = |len| format!("({})", vec!["T"; len].join(", "));
        let (input, pattern) = if n == 1 {
            (
                "BaTuple1<T>".to_string(),
                "BaTuple1 { field0: x0 }".to_string(),
            )
        } else {
            let vars = (0..n).map(|i| format!("x{i}")).collect::<Vec<_>>();
            (tuple(n), format!("({})", vars.join(", ")))
        };
        let output = tuple(n + 1);
        let moved = self
            .order
            .iter()
            .map(|i| format!("move x{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        // Pass the view through a plain T parameter to dispatch on T.
        // A direct operation on callback.source resolves against view T.
        let mut declarations = types.witness_declarations.borrow_mut();
        declarations
            .entry("BaTupleClosure_".into())
            .or_insert_with(|| {
                format!(
                    "priv fn baTupleClone<T: {bound}>(value: T) -> T from {{}} {{
    {bound}.clone_op(value)
}}"
                )
            });
        let declaration = format!("pub struct {name}<T> {{ source: view T }}

pub fn baInvoke_{name}<T: {bound}>(callback: {name}<T>, move input: {input}) -> {output} from {{ input }} {{
    let {pattern} = move input
    (baTupleClone<T>(callback.source), {moved})
}}");
        declarations.insert(name, declaration);
    }
}
