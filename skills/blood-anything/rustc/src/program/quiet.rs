//! Display bodies whose only observable action is appending to the formatter.
//! Rust streams their fragments; for these bodies one buffered write shows the
//! same bytes, because nothing can panic, loop or touch another stream between
//! two fragments.
use crate::LangItem;
use rustc_middle::mir::TerminatorKind as T;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt};
use rustc_span::def_id::DefId;
use rustc_span::sym;
use std::collections::HashSet;

fn environment<'tcx>() -> ty::TypingEnv<'tcx> {
    ty::TypingEnv::fully_monomorphized()
}

fn plain<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty = ty.peel_refs();
    ty.is_integral()
        || ty.is_bool()
        || ty.is_char()
        || ty.is_str()
        || ty
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
}

pub fn quiet_display<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty = tcx.erase_and_anonymize_regions(ty.peel_refs());
    !ty.has_non_region_param() && displays_quietly(tcx, ty, &mut HashSet::new(), false)
}

// For an owned message, nested I/O errors have already been reduced
// to their stored kind and Display text. Rendering that text is inert.
pub fn stored_display<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty = tcx.erase_and_anonymize_regions(ty.peel_refs());
    !ty.has_non_region_param() && displays_quietly(tcx, ty, &mut HashSet::new(), true)
}

fn displays_quietly<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
    seen: &mut HashSet<ty::Instance<'tcx>>,
    stored: bool,
) -> bool {
    let ty = ty.peel_refs();
    if plain(tcx, ty) {
        return true;
    }
    let Some(owner) = tcx.get_diagnostic_item(sym::Display) else {
        return false;
    };
    let Some(method) = tcx.associated_items(owner).in_definition_order().next() else {
        return false;
    };
    ty::Instance::try_resolve(tcx, environment(), method.def_id, tcx.mk_args(&[ty.into()]))
        .is_ok_and(|found| found.is_some_and(|instance| quiet(tcx, instance, seen, stored)))
}

fn formatting(tcx: TyCtxt<'_>, id: DefId) -> bool {
    matches!(
        tcx.def_path_str(id)
            .trim_start_matches("core::")
            .trim_start_matches("std::"),
        "fmt::Formatter::<'a>::write_str"
            | "fmt::Formatter::<'a>::write_fmt"
            | "fmt::Write::write_str"
            | "fmt::Write::write_fmt"
            | "<fmt::Formatter<'_> as fmt::Write>::write_str"
            | "<fmt::Formatter<'_> as fmt::Write>::write_fmt"
    ) || tcx.inherent_impl_of_assoc(id).is_some_and(|owner| {
        tcx.type_of(owner)
            .skip_binder()
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::FormatArguments))
    })
}

fn quiet<'tcx>(
    tcx: TyCtxt<'tcx>,
    instance: ty::Instance<'tcx>,
    seen: &mut HashSet<ty::Instance<'tcx>>,
    stored: bool,
) -> bool {
    let id = instance.def_id();
    if stored
        && let Some(imp) = tcx.trait_impl_of_assoc(id)
        && tcx.is_diagnostic_item(sym::Display, tcx.impl_trait_ref(imp).skip_binder().def_id)
        && tcx
            .type_of(imp)
            .skip_binder()
            .ty_adt_def()
            .is_some_and(|def| crate::types::is_io_error(tcx, def.did()))
    {
        return true;
    }
    if formatting(tcx, id) {
        return true;
    }
    if tcx.inherent_impl_of_assoc(id).is_some_and(|owner| {
        tcx.type_of(owner)
            .skip_binder()
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::FormatArgument))
    }) {
        return tcx.item_name(id).as_str() == "new_display"
            && instance
                .args
                .types()
                .next()
                .is_some_and(|ty| displays_quietly(tcx, ty, seen, stored));
    }
    if !matches!(instance.def, ty::InstanceKind::Item(_))
        || !tcx.is_mir_available(id)
        || seen.len() > 128
    {
        return false;
    }
    if !seen.insert(instance) {
        return false;
    }
    let body = tcx.instance_mir(instance.def);
    let normal = body.basic_blocks.iter().filter(|block| !block.is_cleanup);
    let result = !rustc_data_structures::graph::is_cyclic(&body.basic_blocks)
        && normal.into_iter().all(|block| match &block.terminator().kind {
            T::Goto { .. } | T::SwitchInt { .. } | T::Return | T::Unreachable => true,
            // The compiler inserts alignment and null checks for the
            // built-in dereference of an owned Box in debug builds.
            T::Assert { msg, .. } if stored && id.is_local() => {
                use rustc_middle::mir::{AssertMessage, CastKind, Rvalue, StatementKind};
                matches!(msg.as_ref(), AssertMessage::MisalignedPointerDereference { .. }
                    | AssertMessage::NullReferenceConstructed)
                    && body.basic_blocks.iter().flat_map(|bb| &bb.statements).any(|s| {
                        matches!(&s.kind, StatementKind::Assign(parts)
                            if matches!(parts.1, Rvalue::Cast(CastKind::BoxDerefTransmute, ..)))
                    })
            }
            T::Call { func, .. } => {
                let ty = instance.instantiate_mir_and_normalize_erasing_regions(
                    tcx,
                    environment(),
                    ty::EarlyBinder::bind(tcx, func.ty(body, tcx)),
                );
                let ty::FnDef(callee, args) = *ty.kind() else { return false };
                ty::Instance::try_resolve(tcx, environment(), callee, args.skip_binder())
                    .is_ok_and(|found| found.is_some_and(|callee| {
                        matches!(callee.def, ty::InstanceKind::Virtual(id, _) if formatting(tcx, id))
                            || quiet(tcx, callee, seen, stored)
                    }))
            }
            _ => false,
        });
    seen.remove(&instance);
    result
}
