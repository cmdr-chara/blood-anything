use crate::types::Types;
use rustc_middle::ty;

// Admit a single output allocation. A scalar (or a Copy record of
// scalars) cannot carry a second pointer or a callback into the writer.
pub(super) fn writer_input<'tcx>(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<usize> {
    let [value, pointer] = sig.inputs() else {
        return None;
    };
    if !matches!(pointer.kind(), ty::RawPtr(byte, hir::Mutability::Mut) if *byte == types.tcx.types.u8)
        || !(sig.output().is_unit() || sig.output().is_usize())
    {
        return None;
    }
    let scalar = |ty: ty::Ty<'tcx>| ty.is_integral() || ty.is_floating_point();
    if scalar(*value)
        || matches!(*value.kind(), ty::Adt(def, args)
        if def.is_struct() && args.is_empty() && types.is_copy(*value)
            && def.all_fields().all(|field| scalar(field.ty(types.tcx, args).skip_normalization())))
    {
        Some(1)
    } else {
        None
    }
}
