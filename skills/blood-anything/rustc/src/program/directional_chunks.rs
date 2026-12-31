// A local iterator can store either chunks_exact_mut() or its reversal.
// The two variants share one exclusive backing slice. Counting complete
// chunks consumed avoids touching a partial tail in either direction.
use super::*;
use hir::ExprKind as E;

struct Shape<'tcx> {
    field: rustc_span::Symbol,
    element: Ty<'tcx>,
    kind: ty::AdtDef<'tcx>,
}

fn shape<'tcx>(tcx: TyCtxt<'tcx>, owner: Ty<'tcx>) -> Option<Shape<'tcx>> {
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    if !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || def.repr().packed()
        || !args.iter().all(|arg| arg.as_region().is_some())
    {
        return None;
    }
    let [field] = def.non_enum_variant().fields.raw.as_slice() else {
        return None;
    };
    let ty::Adt(kind, params) = *field.ty(tcx, args).skip_normalization().kind() else {
        return None;
    };
    if !kind.did().is_local() || !kind.is_enum() || kind.has_dtor(tcx) || kind.variants().len() != 2
    {
        return None;
    }
    let mut elements = [None, None];
    for variant in kind.variants() {
        let [item] = variant.fields.raw.as_slice() else {
            return None;
        };
        let ty = item.ty(tcx, params).skip_normalization();
        let reverse = crate::types::std_iter_adaptor(tcx, ty) == Some("rev");
        let chunks = if reverse {
            let ty::Adt(_, inner) = *ty.kind() else {
                return None;
            };
            inner.type_at(0)
        } else {
            ty
        };
        let ty::Adt(cursor, inner) = *chunks.kind() else {
            return None;
        };
        if !crate::types::is_chunks_exact_mut(tcx, cursor.did()) {
            return None;
        }
        elements[reverse as usize] = Some(inner.types().next()?);
    }
    let element = elements[0]?;
    (elements[1]? == element && element.is_integral() && !wide_int(element)).then_some(Shape {
        field: field.name,
        element,
        kind,
    })
}

fn view<'tcx>(types: &Types<'tcx>, element: Ty<'tcx>) -> Option<String> {
    let name = "BaDirectionalChunks";
    let declaration =
        format!("pub struct {name}<T> {{ data: [T], width: u64, taken: u64, reverse: bool }}");
    types
        .witness_declarations
        .borrow_mut()
        .insert(name.into(), declaration);
    Some(format!("{name}<{}>", types.blood(element).ok()?))
}

fn iterator_method(tcx: TyCtxt<'_>, id: DefId, name: &str) -> bool {
    tcx.trait_of_assoc(id)
        .is_some_and(|tr| tcx.is_lang_item(tr, crate::LangItem::Iterator))
        && tcx.item_name(id).as_str() == name
}

// Match both variants and prove that every arm exclusively borrows its
// own payload and calls the standard iterator step exactly once.
pub(super) fn step<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(String, row_cursor::RowBody)> {
    let tcx = types.tcx;
    let [source] = sig.inputs() else { return None };
    let ty::Ref(_, owner, hir::Mutability::Mut) = *source.kind() else {
        return None;
    };
    let implementation = tcx.impl_of_assoc(key.id)?;
    if !key.is_original()
        || !matches!(
            tcx.def_kind(implementation),
            DefKind::Impl { of_trait: true }
        )
        || tcx.item_name(key.id).as_str() != "next"
        || !tcx.is_lang_item(
            tcx.impl_trait_ref(implementation)
                .instantiate_identity()
                .skip_normalization()
                .def_id,
            crate::LangItem::Iterator,
        )
    {
        return None;
    }
    let record = shape(tcx, owner)?;
    let check = tcx.typeck_body(body.id());
    let root = entry_fold::by_value(body.params[0].pat)?;
    let E::Match(head, [a, b], hir::MatchSource::Normal) = direct_tail(body.value)?.kind else {
        return None;
    };
    let E::Field(base, field) = head.kind else {
        return None;
    };
    if field.name != record.field
        || loan_path_local(check, base)? != root
        || !builtin_reborrow(check.expr_adjustments(base))
        || !check.expr_adjustments(head).is_empty()
    {
        return None;
    }
    let mut seen = HashSet::new();
    for arm in [a, b] {
        let PatKind::TupleStruct(ref path, [item], _) = arm.pat.kind else {
            return None;
        };
        let ctor = check.qpath_res(path, arm.pat.hir_id).opt_def_id()?;
        let PatKind::Binding(hir::BindingMode::REF_MUT, local, _, None) = item.kind else {
            return None;
        };
        let E::MethodCall(_, receiver, [], _) = arm.body.kind else {
            return None;
        };
        if arm.guard.is_some()
            || !record
                .kind
                .variants()
                .iter()
                .any(|v| v.ctor_def_id() == Some(ctor))
            || !seen.insert(ctor)
            || loan_path_local(check, receiver)? != local
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || !check.expr_adjustments(arm.body).is_empty()
            || !iterator_method(tcx, check.type_dependent_def_id(arm.body.hir_id)?, "next")
        {
            return None;
        }
    }
    let output = format!("Option<[{}]>", types.blood(record.element).ok()?);
    let code = "{
    let count = this.data.len() / this.width
    if this.taken >= count { return .None }
    let index = if this.reverse { count - 1 - this.taken } else { this.taken }
    this.taken += 1
    let start = index * this.width
    .Some(this.data[start..start + this.width])
}"
    .to_owned();
    Some((
        view(types, record.element)?,
        row_cursor::RowBody {
            code,
            output,
            lends: true,
        },
    ))
}

// Keep the original statements, condition and width expressions in the
// normal lowerer. Only the two proven terminal constructors change shape.
pub(super) fn factory<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    function: &mut Function<'tcx>,
) -> Option<()> {
    let tcx = types.tcx;
    if !key.is_original() || sig.safety().is_unsafe() {
        return None;
    }
    let record = shape(tcx, sig.output())?;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let E::If(_, yes, Some(no)) = block.expr?.kind else {
        return None;
    };
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    if scan.found {
        return None;
    }
    let mut input = None;
    let mut sites = HashMap::new();
    for branch in [yes, no] {
        let tail = direct_tail(branch)?;
        let E::Struct(_, [field], hir::StructTailExpr::None) = tail.kind else {
            return None;
        };
        let E::Call(fun, [iter]) = field.expr.kind else {
            return None;
        };
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let ctor = check.qpath_res(path, fun.hir_id).opt_def_id()?;
        if field.ident.name != record.field
            || !record
                .kind
                .variants()
                .iter()
                .any(|v| v.ctor_def_id() == Some(ctor))
            || !check.expr_adjustments(iter).is_empty()
            || !check.expr_adjustments(tail).is_empty()
        {
            return None;
        }
        let reverse = crate::types::std_iter_adaptor(tcx, check.expr_ty(iter)) == Some("rev");
        let chunks = if reverse {
            let E::MethodCall(_, chunks, [], _) = iter.kind else {
                return None;
            };
            if !iterator_method(tcx, check.type_dependent_def_id(iter.hir_id)?, "rev")
                || !check.expr_adjustments(chunks).is_empty()
            {
                return None;
            }
            chunks
        } else {
            iter
        };
        let E::MethodCall(_, data, [width], _) = chunks.kind else {
            return None;
        };
        let source = loan_path_local(check, data)?;
        let index = body
            .params
            .iter()
            .position(|p| entry_fold::by_value(p.pat) == Some(source))?;
        if !inherent_slice_method(
            tcx,
            check.type_dependent_def_id(chunks.hir_id)?,
            &["chunks_exact_mut"],
        ) || !matches!(data.kind, E::Path(_))
            || !crate::types::mutable_slice(sig.inputs()[index])
            || !function.effects.mutable.contains(&index)
            || !builtin_reborrow(check.expr_adjustments(data))
            || input.replace(index).is_some_and(|other| other != index)
        {
            return None;
        }
        sites.insert(tail.hir_id, (width, reverse));
    }
    function.output = view(types, record.element)?;
    function.shared_view_input = input;
    function.chunk_builders = sites;
    Some(())
}
