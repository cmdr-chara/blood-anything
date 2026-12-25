pub fn upper_probe(seed: u64) -> u64 {
    let words = ["Grüße, Welt!", "ﬀ ﬁ ﬂ", "ǅǄǆ", "ΣΊΣΥΦΟΣ", "naïve café"];
    let w = words[(seed % 5) as usize];
    let up = w.to_uppercase();
    let mut h = 0u64;
    for b in up.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h
}

pub fn lower_probe(seed: u64) -> u64 {
    let words = ["ΣΑΣ ΣΑΣ. ΟΣΑ", "İSTANBUL", "Ǆǅǆ ABC", "ΑΒΓΔΕ"];
    let w = words[(seed % 4) as usize];
    let lo = w.to_lowercase();
    let mut h = 0u64;
    for b in lo.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h + lo.len() as u64
}

pub fn sigma_probe(seed: u64) -> u64 {
    // final-sigma contexts driven by seed
    let mut s = String::from("AΣ");
    if seed % 2 == 0 { s.push('\u{301}'); }
    if seed % 3 == 0 { s.push('B'); }
    let lo = s.to_lowercase();
    let mut h = 0u64;
    for b in lo.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h
}

pub fn effect_probe(seed: u64) -> u64 {
    let mut order = 0u64;
    // receiver with a side effect: must evaluate exactly once
    let r = { order += 1; if seed % 2 == 0 { "aBc" } else { "ÄöÜ" } }.to_uppercase();
    let mut h = order;
    for b in r.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h
}
