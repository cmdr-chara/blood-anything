//! Project a shared Error::source without copying its payload. Concrete
//! sources stay in the original variant. An io::Error's kind and message
//! cannot identify its cause, so the caller lends that separately.
use super::*;
use hir::{BorrowKind, ExprKind as E, Mutability};
use rustc_span::Symbol;

enum Cause {
    Io,
    Stored(String),
    Absent,
    Field(usize),
}

pub(super) fn project<'tcx>(
    types: &Types<'tcx>,
    body: &hir::Body<'tcx>,
    input: Ty<'tcx>,
    output: Ty<'tcx>,
    param: &mut (String, String),
) -> Option<(String, String)> {
    let tcx = types.tcx;
    let ty::Ref(_, target, Mutability::Not) = *types.option_payload(output)?.kind() else {
        return None;
    };
    let error = tcx.get_diagnostic_item(Symbol::intern("Error"))?;
    let ty::Ref(_, owner, Mutability::Not) = *input.kind() else {
        return None;
    };
    if crate::types::dynamic(target) != Some(error)
        || !owner.ty_adt_def()?.did().is_local()
        || owner.has_non_region_param()
        || types.is_partial_view(owner)
    {
        return None;
    }
    let [arg] = body.params else { return None };
    let root = entry_fold::by_value(arg.pat)?;
    let check = tcx.typeck_body(body.id());
    let E::Match(subject, arms, hir::MatchSource::Normal) = direct_tail(body.value)?.kind else {
        return None;
    };
    let (adt, fields) = projection(types, check, subject, root)?;
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id.to_def_id());
    let mut cases = Vec::new();
    let mut payloads = Vec::new();
    let mut rust_types = HashMap::new();
    let mut seen = HashSet::new();
    for (n, arm) in arms.iter().enumerate() {
        if arm.guard.is_some() {
            return None;
        }
        if matches!(arm.pat.kind, PatKind::Wild)
            && n + 1 == arms.len()
            && loan_option_none(tcx, check, arm.body)
        {
            cases.push(("_".to_string(), Cause::Absent));
            continue;
        }
        let PatKind::TupleStruct(ref path, items, dots) = arm.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, arm.pat.hir_id) else {
            return None;
        };
        let variant = tcx.parent(ctor);
        if dots.as_opt_usize().is_some()
            || tcx.def_kind(variant) != DefKind::Variant
            || tcx.parent(variant) != adt
            || !seen.insert(variant)
        {
            return None;
        }
        let slot = items
            .iter()
            .position(|item| !matches!(item.kind, PatKind::Wild))?;
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = items[slot].kind else {
            return None;
        };
        if !items[slot + 1..]
            .iter()
            .all(|item| matches!(item.kind, PatKind::Wild))
        {
            return None;
        }
        let ty::Ref(_, inner, Mutability::Not) = *check.node_type(key).kind() else {
            return None;
        };
        let cause = match arm.body.kind {
            E::Call(fun, [arg]) => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
                    || loan_path_local(check, arg) != Some(key)
                    || !object_reborrow(check.expr_adjustments(arg))
                    || inner.ty_adt_def()?.is_box()
                {
                    return None;
                }
                let name = types.opaque_error_payload(inner)?;
                let index = *rust_types.entry(inner).or_insert(payloads.len());
                if index == payloads.len() {
                    // Erasing distinct types to one Blood representation
                    // would make the dynamic source type ambiguous.
                    if payloads.contains(&name) {
                        return None;
                    }
                    payloads.push(name);
                }
                Cause::Field(index)
            }
            E::MethodCall(_, receiver, [], _) => {
                if loan_path_local(check, receiver) != Some(key) {
                    return None;
                }
                forward(types, check, env, arm.body, receiver, inner, error)?
            }
            _ => return None,
        };
        let binding = if matches!(cause, Cause::Field(_) | Cause::Stored(_)) {
            "baError"
        } else {
            "_"
        };
        let rest = if items.len() > 1 { ", .." } else { "" };
        let name = ident(tcx.item_name(variant));
        cases.push((format!(".{name} {{ field{slot}: {binding}{rest} }}"), cause));
    }

    let (name, ty) = param;
    let mut path = name.clone();
    let count = payloads.len();
    let io = cases.iter().any(|(_, cause)| matches!(cause, Cause::Io));
    let result = if io
        || cases
            .iter()
            .any(|(_, cause)| matches!(cause, Cause::Stored(_)))
    {
        if count != 0 {
            return None;
        }
        let carrier = types.opaque_error_carrier();
        if io {
            types.witness_declarations.borrow_mut().insert(
                "BaIoSource".into(),
                format!("pub struct BaIoSource<T> {{ value: T, io_source: Option<{carrier}> }}"),
            );
            *ty = format!("BaIoSource<{ty}>");
            path.push_str(".value");
        }
        format!("view {carrier}")
    } else if count == 0 {
        return None;
    } else if count == 1 {
        format!("view {}", payloads[0])
    } else {
        // The tag records the concrete type behind &dyn Error. Repeated
        // projections of the same type share one tag.
        let tag = format!("BaErrorRef{count}");
        let args = (0..count)
            .map(|i| format!("A{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let variants = (0..count)
            .map(|i| format!("Kind{i} {{ value: view A{i} }}"))
            .collect::<Vec<_>>()
            .join(", ");
        types.witness_declarations.borrow_mut().insert(
            tag.clone(),
            format!("pub enum {tag}<{args}> {{ {variants} }}"),
        );
        format!("{tag}<{}>", payloads.join(", "))
    };
    path.push_str(&fields);
    let view =
        |place: String| format!("match {place} {{ .None => .None, .Some(cause) => .Some(cause) }}");
    let arms = cases
        .into_iter()
        .map(|(pattern, cause)| {
            let value = match cause {
                Cause::Absent => ".None".to_string(),
                Cause::Io => view(format!("{name}.io_source")),
                Cause::Stored(field) => view(format!("baError.{field}")),
                Cause::Field(_) if count == 1 => ".Some(baError)".to_string(),
                Cause::Field(i) => format!(".Some(BaErrorRef{count}.Kind{i} {{ value: baError }})"),
            };
            format!("    {pattern} => {value}")
        })
        .collect::<Vec<_>>()
        .join(",\n");
    Some((
        format!("Option<{result}>"),
        format!("{{ match {path} {{\n{arms}\n}} }}"),
    ))
}

fn projection<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    subject: &Expr<'tcx>,
    root: hir::HirId,
) -> Option<(DefId, String)> {
    let ty::Ref(_, matched, Mutability::Not) = *check.expr_ty(subject).kind() else {
        return None;
    };
    let adt = matched.ty_adt_def()?;
    if !adt.did().is_local() || !adt.is_enum() || types.is_partial_view(matched) {
        return None;
    }
    let mut fields = Vec::new();
    if loan_path_local(check, subject) != Some(root) {
        let E::AddrOf(BorrowKind::Ref, Mutability::Not, mut place) = subject.kind else {
            return None;
        };
        while let E::Field(base, name) = place.kind {
            // Only built-in reference/Box adjustments are transparent.
            let record = check.expr_ty_adjusted(base);
            if !record.ty_adt_def()?.did().is_local()
                || types.is_partial_view(record)
                || name.as_str().parse::<usize>().is_ok()
                || !check.expr_adjustments(base).iter().all(|a| {
                    matches!(
                        a.kind,
                        Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)
                    )
                })
            {
                return None;
            }
            fields.push(format!(".{}", ident(name)));
            place = base;
        }
        if fields.is_empty() || loan_path_local(check, place) != Some(root) {
            return None;
        }
        fields.reverse();
    }

    Some((adt.did(), fields.concat()))
}

fn forward<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    call: &Expr<'tcx>,
    receiver: &Expr<'tcx>,
    inner: Ty<'tcx>,
    error: DefId,
) -> Option<Cause> {
    let tcx = types.tcx;
    let method = check.type_dependent_def_id(call.hir_id)?;
    let args = check.node_args(call.hir_id);
    if !builtin_reborrow(check.expr_adjustments(receiver))
        || tcx.trait_of_assoc(method) != Some(error)
        || tcx.item_name(method).as_str() != "source"
        || args.type_at(0) != inner
    {
        return None;
    }
    if crate::types::is_io_error(tcx, inner.ty_adt_def()?.did()) {
        return Some(Cause::Io);
    }
    // Resolve the actual impl. The trait default has no cause.
    // A local override must project its own box.
    let id = ty::Instance::try_resolve(tcx, env, method, args)
        .ok()??
        .def_id();
    if id == method {
        return Some(Cause::Absent);
    }
    if tcx.generics_of(id).count() != 0 {
        return None;
    }
    let callee = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    opaque_error_view(types, callee, check.expr_ty(receiver), check.expr_ty(call))
        .map(Cause::Stored)
}
