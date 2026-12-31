//! Owned f64 arrays from ndarray 0.17.2. The input holds the logical
//! elements, in index order. Keep the 1-D stride because it selects
//! between two floating-point reduction orders in dot.
use super::*;

pub(crate) fn rank<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<usize> {
    let ty::Adt(def, args) = *ty.kind() else {
        return None;
    };
    let id = def.did();
    if id.is_local()
        || tcx.crate_name(id.krate).as_str() != "ndarray"
        || tcx.item_name(id).as_str() != "ArrayBase"
        || !crate::lower::verified_definition(
            tcx,
            id,
            "BA_VERIFIED_NDARRAY",
            "md5=cf400a348b90d8f58a0c14b95729cd43",
            "sha256=9f473d6aa29c71228cd4e3ea35e15c8d6193b6a9a9d0cca5bcd7bf8495ad02e8",
        )
    {
        return None;
    }
    let ty::Adt(storage, values) = *args.type_at(0).kind() else {
        return None;
    };
    let ty::Adt(dim, dims) = *args.type_at(1).kind() else {
        return None;
    };
    if storage.did().krate != id.krate
        || tcx.item_name(storage.did()).as_str() != "OwnedRepr"
        || dim.did().krate != id.krate
        || tcx.item_name(dim.did()).as_str() != "Dim"
        || values.type_at(0) != tcx.types.f64
        || ty.has_non_region_param()
        || tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::fully_monomorphized(),
                ty::Unnormalized::new_wip(args.type_at(2)),
            )
            .ok()?
            != tcx.types.f64
    {
        return None;
    }
    let ty::Array(index, size) = *dims.type_at(0).kind() else {
        return None;
    };
    let n = array_len(tcx, size)?;
    (index == tcx.types.usize && matches!(n, 1 | 2)).then_some(n as usize)
}

pub(crate) fn declare(types: &Types<'_>, rank: usize) -> String {
    let name = format!("BaArray{rank}F64");
    types
        .witness_declarations
        .borrow_mut()
        .entry(name.clone())
        .or_insert_with(|| {
            if rank == 1 {
                include_str!("../helpers/array1.blood").into()
            } else {
                include_str!("../helpers/array2.blood").into()
            }
        });
    name
}
