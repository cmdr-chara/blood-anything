// Byte-string literals in varied positions, compared bitwise with Rust.
fn consume(s: &[u8]) -> u64 {
    s.iter().map(|b| *b as u64).sum::<u64>() + s.len() as u64
}

#[inline(never)]
pub fn probe_direct(n: u32) -> u64 {
    if n & 1 == 0 { consume(b"null") } else { consume(b"true") }
}

#[inline(never)]
pub fn probe_branches(n: u32) -> u64 {
    // Branches yield different lengths: [u8; 1] vs [u8; 2] coercion.
    let x = if n & 1 == 0 { b",".as_slice() } else { b",\n".as_slice() };
    consume(x)
}

#[inline(never)]
pub fn probe_nonutf8(n: u32) -> u64 {
    if n & 1 == 0 { consume(b"\xff\xfe\x00") } else { consume(b"\x00\x01\x02") }
}

#[inline(never)]
pub fn probe_empty(n: u32) -> u64 {
    if n & 1 == 0 { consume(b"") } else { consume(b"x") }
}

#[inline(never)]
pub fn probe_cast(n: u32) -> u64 {
    let x: &[u8] = if n & 1 == 0 { b"true" as &[u8] } else { b"false" as &[u8] };
    consume(x)
}

#[inline(never)]
pub fn probe_local(n: u32) -> u64 {
    let x = if n & 1 == 0 { b"abc" } else { b"abd" };
    consume(x) + x[0] as u64
}

#[inline(never)]
pub fn probe_fx(n: u32) -> u64 {
    // Literal selected by an effectful condition, length read back.
    let pick = n.count_ones() & 1;
    let x: &[u8] = if pick == 0 { b"ab" as &[u8] } else { b"abcdef" as &[u8] };
    consume(x) * 100 + x.len() as u64
}
