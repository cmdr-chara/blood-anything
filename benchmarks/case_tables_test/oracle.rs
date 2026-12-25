use std::fmt::Write as _;
fn fnv(s: &str, mut h: u64) -> u64 {
    for b in s.bytes() { h = (h * 31 + b as u64) % 9007199254740992; }
    h
}
fn main() {
    // smoke strings
    for s in ["Grüße, Welt!", "ΣΑΣ ΣΑΣ. ΟΣΑ", "İstanbulςΣ", "ﬀ ﬁ ﬂ", "ǅǄǆ"] {
        println!("{:?} up={:?} lo={:?}", s, s.to_uppercase(), s.to_lowercase());
    }
    // exhaustive: all valid scalar values
    let mut all = String::new();
    for cp in 0u32..0x110000 {
        if let Some(c) = char::from_u32(cp) { all.push(c); }
    }
    let up = all.to_uppercase();
    let lo = all.to_lowercase();
    println!("all-up-len {} hash {:x}", up.len(), fnv(&up, 0));
    println!("all-lo-len {} hash {:x}", lo.len(), fnv(&lo, 0));
    // sigma edge cases: per-position hashes for a battery of contexts
    let mut acc = String::new();
    let tests = [
        "Σ", "AΣ", "ΣA", "AΣB", "AΣ ", "AΣ́", "AΣ́B", "ΣΣ", "AΣ ΣB", "ὈΣΣ", "ΜΆΪΣ",
        "AΣ'", "AΣ\u{035E}B", "xΣ\u{0301}", "\u{0301}Σ",
    ];
    for t in tests { write!(acc, "{}", t.to_lowercase()).unwrap(); }
    println!("sigma-battery hash {:x}", fnv(&acc, 0));
    println!("sigma-battery {:?}", acc);
}
