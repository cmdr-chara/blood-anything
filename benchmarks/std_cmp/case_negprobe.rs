pub fn char_upper_must_stay_todo(seed: u64) -> u64 {
    let c = char::from_u32(97 + (seed % 26) as u32).unwrap_or('x');
    // char::to_uppercase returns an iterator in Rust — different semantics, stays TODO
    c.to_uppercase().count() as u64
}
pub fn char_lower_must_stay_todo(seed: u64) -> u64 {
    let c = char::from_u32(65 + (seed % 26) as u32).unwrap_or('X');
    c.to_lowercase().count() as u64
}
