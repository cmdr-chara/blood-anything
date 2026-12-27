// Check the boundary between element comparisons and in-place movement.

pub struct Wrap(pub u64);
impl PartialEq for Wrap {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
impl Eq for Wrap {}

// contains on a type with handwritten PartialEq: blood native equality is
// bitwise, the handwritten one is not — must stay TODO.
pub fn contains_handwritten(seed: u64) -> u64 {
    let a = [Wrap(seed % 4), Wrap(7)];
    if a.contains(&Wrap(2)) { 1 } else { 0 }
}

// Reversal swaps the records without calling their equality implementation.
pub fn reverse_struct(seed: u64) -> u64 {
    let mut a = [Wrap(seed % 3), Wrap(1)];
    a.reverse();
    a[0].0 * 10 + a[1].0
}

// Reversal moves both words together.
pub fn reverse_wide(seed: u64) -> u64 {
    let mut a = [(seed as u128) << 64, 3u128];
    a.reverse();
    (a[0] as u64) ^ ((a[1] >> 64) as u64)
}

// A char pattern matches its UTF-8 encoding.
pub fn find_char(seed: u64) -> u64 {
    match "abc".find(if seed % 2 == 0 { 'b' } else { 'z' }) {
        Some(i) => i as u64,
        None => 9,
    }
}

// split_at on a slice is slice machinery, not text — separate support.
pub fn split_at_slice(seed: u64) -> u64 {
    let a = [1u64, 2, 3];
    let (l, r) = a.split_at((seed % 3 + 1) as usize);
    (l.len() + r.len()) as u64
}
