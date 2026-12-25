// Shapes that must NOT hit the array-coercion interceptions.
struct Wrapper([u8; 2]);
impl Wrapper {
    // A user inherent as_slice is not the core array method: it must not be
    // rewritten to the array-to-slice coercion (and stays unsupported if
    // the body cannot translate).
    fn as_slice(&self) -> u64 { 7 }
}

#[inline(never)]
pub fn probe_user_as_slice(n: u32) -> u64 {
    let w = Wrapper([n as u8, 3]);
    w.as_slice()
}

// Mutating through a byte-string-derived reference is impossible in Rust;
// the mutable counterpart shape stays unsupported.
#[inline(never)]
pub fn probe_index_panic(n: u32) -> u64 {
    // Indexing past the end panics in Rust; the probe never triggers it
    // because n is masked into range.
    let x = b"abcd";
    x[(n & 3) as usize] as u64
}
