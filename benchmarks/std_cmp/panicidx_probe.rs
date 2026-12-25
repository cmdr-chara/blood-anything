use std::collections::HashMap;

// key presence depends on parity: odd seeds hit a missing key and must panic
pub fn index_trap_probe(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    m.insert(0, 10);
    m.insert(2, 20);
    let key = seed % 4;
    m[&key] + 1
}
