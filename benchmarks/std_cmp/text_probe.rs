pub fn reverse_vec(seed: u64) -> u64 {
    let mut v: Vec<u64> = (0..seed % 7 + 1).collect();
    v.reverse();
    let mut total = 0u64;
    for x in v { total = total * 3 + x }
    total
}

pub fn reverse_array(seed: u64) -> u64 {
    let mut a = [seed % 5, seed % 7, seed % 11, seed % 13];
    a.reverse();
    a[0] * 1000 + a[1] * 100 + a[2] * 10 + a[3]
}

pub fn reverse_slice_of(seed: u64) -> u64 {
    let mut a = [seed % 5, seed % 7, seed % 11, seed % 13, seed % 3];
    let n = (seed % 3 + 1) as usize;
    a[..n].reverse();
    let mut total = 0u64;
    for x in a { total = total * 7 + x }
    total
}

pub fn contains_probe(seed: u64) -> u64 {
    let a = [3u64, 1u64, 4u64, 1u64, 5u64];
    let mut total = 0u64;
    if a.contains(&(seed % 6)) { total += 10 }
    let v: Vec<u64> = vec![seed % 4];
    if v.contains(&(seed % 4)) { total += 100 }
    let s: &[u64] = &a[..];
    if s.contains(&4) { total += 1000 }
    total
}

pub fn find_probe(seed: u64) -> u64 {
    let s = "héllo wörld";
    let haystacks = ["héllo wörld", "abc", "", "üüü"];
    let h = haystacks[(seed % 4) as usize];
    let needles = ["llo", "wör", "x", "", "ü"];
    let n = needles[((seed / 4) % 5) as usize];
    let _ = s;
    match h.find(n) {
        Some(i) => i as u64 + 1,
        None => 0,
    }
}

pub fn split_at_probe(seed: u64) -> u64 {
    let words = ["héllo", "abc", "ab"];
    let w = words[(seed % 3) as usize];
    let mid = (seed % 5) as usize;
    if mid > w.len() { return 999 }
    if !w.is_char_boundary(mid) { return 888 }
    let (l, r) = w.split_at(mid);
    (l.len() * 10 + r.len()) as u64
}

pub fn split_at_effect_probe(n: u8) -> u32 {
    let s = "abcdef";
    let mut i = (n % 4) as usize;
    let (a, b) = s.split_at({
        i += 1;
        i
    });
    a.len() as u32 * 100 + b.len() as u32 * 10 + i as u32
}

pub fn split_at_literal_probe(n: u8) -> u32 {
    let (a, b) = "aébc".split_at(if n % 2 == 0 { 3 } else { 5 });
    a.len() as u32 * 10 + b.len() as u32
}
