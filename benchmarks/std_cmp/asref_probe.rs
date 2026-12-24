use std::collections::HashMap;

pub fn asref_probe(seed: u64) -> u64 {
    let mut m: HashMap<u64, Vec<u64>> = HashMap::new();
    m.insert(seed % 3, vec![seed % 9, seed % 5]);
    // as_ref chain on Option<Vec> — non-Copy payload
    let total = m.get(&(seed % 3)).as_ref().map(|v| v.len()).unwrap_or(0);
    let direct = match m.get(&(seed % 4 + 10)).as_ref() {
        Some(v) => v.len() + 100,
        None => 7,
    };
    (total + direct) as u64
}

pub fn asref_string(seed: u64) -> u64 {
    let opt = Some(format!("x{}", seed % 30));
    let len = opt.as_ref().map(|s| s.len()).unwrap_or(0);
    // original still usable afterwards in both languages
    let again = opt.map(|s| s.len()).unwrap_or(0);
    (len + again) as u64
}
