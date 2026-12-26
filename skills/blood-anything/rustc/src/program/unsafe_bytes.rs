use rustc_middle::ty::{self, Ty};

fn contains_raw_pointer(ty: Ty<'_>) -> bool {
    ty.walk().any(|arg| {
        arg.as_type()
            .is_some_and(|inner| matches!(inner.kind(), ty::RawPtr(..)))
    })
}

// The byte-writer ABI is limited to a function whose only raw-pointer
// interface is one trailing `*mut u8`. Making it trailing keeps every other
// Rust parameter at the same Blood parameter position when the compiler adds
// the cursor parameter after the buffer. Nested or additional raw pointers
// are outside this model rather than being erased silently.
pub fn writer_input<'tcx>(sig: ty::FnSig<'tcx>) -> Option<usize> {
    let inputs = sig.inputs();
    let mut found = None;
    for (index, input) in inputs.iter().enumerate() {
        if matches!(input.kind(), ty::RawPtr(pointee, hir::Mutability::Mut) if matches!(pointee.kind(), ty::Uint(ty::UintTy::U8))) {
            if found.is_some() || index + 1 != inputs.len() {
                return None;
            }
            found = Some(index);
        } else if contains_raw_pointer(*input) {
            return None;
        }
    }
    if contains_raw_pointer(sig.output()) {
        return None;
    }
    found
}
