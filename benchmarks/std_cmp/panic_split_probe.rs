pub fn split_panic(seed: u64) -> u64 {
    let words = ["héllo", "abc"];
    let w = words[(seed % 2) as usize];
    let mid = ((seed / 2) % 4) as usize;
    let (l, r) = w.split_at(mid);
    (l.len() * 10 + r.len()) as u64
}
