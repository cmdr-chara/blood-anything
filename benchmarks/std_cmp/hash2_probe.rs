use std::collections::HashMap;

// m[&k] indexing with trap on missing key
pub fn index_probe(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    for i in 0..seed % 6 + 2 {
        m.insert(i * 2, i + 100);
    }
    m[&(seed % 5 * 2)] + 1
}

// Option<&T>::copied as a value after get
pub fn copied_probe(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    m.insert(seed % 4, seed % 77);
    let hit = m.get(&(seed % 4)).copied().unwrap_or(999);
    let miss = m.get(&(seed % 4 + 100)).copied().unwrap_or(555);
    hit + miss
}

// cloned on Option<&String>
pub fn cloned_probe(seed: u64) -> u64 {
    let mut m: HashMap<u64, String> = HashMap::new();
    m.insert(seed % 3, format!("v{}", seed % 40));
    m.get(&(seed % 3)).cloned().unwrap_or_else(|| String::new()).len() as u64
}

// HashMap equality and clone
pub fn equality_probe(seed: u64) -> u64 {
    let mut a: HashMap<u64, u64> = HashMap::new();
    let n = seed % 5 + 1;
    let mut b: HashMap<u64, u64> = HashMap::new();
    for i in 0..n {
        a.insert(i, i * 3);
    }
    // reverse insertion order: same content, equal maps
    for i in 0..n {
        b.insert(n - 1 - i, (n - 1 - i) * 3);
    }
    let mut total = 0;
    if a == b { total += 10 }
    // divergent content must compare unequal
    b.insert(99, 1);
    if a != b { total += 20 }
    if a == a.clone() { total += 100 }
    let c = a.clone();
    if a == c { total += 1000 }
    total += a.len() as u64;
    total
}

#[derive(PartialEq, Eq, Hash)]
struct Pair(u64, u64);

pub fn struct_key(seed: u64) -> u64 {
    let mut m: HashMap<Pair, u64> = HashMap::new();
    m.insert(Pair(seed % 3, 1), 7);
    *m.get(&Pair(seed % 3, 1)).unwrap_or(&0)
}
