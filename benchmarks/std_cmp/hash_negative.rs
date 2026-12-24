use std::collections::HashMap;
use std::collections::hash_map::RandomState;

// Non-default hasher must stay TODO: observable iteration order and behavior
// depend on the hasher, which Blood's Map does not model.
pub fn custom_hasher(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64, RandomState> = HashMap::with_hasher(RandomState::new());
    m.insert(seed % 5, 1);
    *m.get(&(seed % 5)).unwrap_or(&0)
}

// Values behind references that outlive the map must stay TODO.
pub fn borrowed_value(seed: u64) -> u64 {
    let v = seed % 9;
    let mut m: HashMap<u64, &u64> = HashMap::new();
    m.insert(1, &v);
    **m.get(&1).unwrap_or(&&0)
}

// Iteration over a HashMap must stay TODO: order is not observable in Rust
// but Blood cannot reproduce it, so any use of the order is rejected.
pub fn iterate_map(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    m.insert(seed % 3, seed % 7);
    let mut total = 0;
    for (k, v) in &m {
        total += k + v;
    }
    total
}

// Entry API is not yet supported and must stay TODO.
pub fn entry_api(seed: u64) -> u64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    *m.entry(seed % 4).or_insert(0)
}

// Blood cannot see a key's own Rust equality, so nominal keys stay TODO.
#[derive(Clone, Copy)]
pub struct LastDigit(pub u32);
impl PartialEq for LastDigit {
    fn eq(&self, other: &Self) -> bool {
        self.0 % 10 == other.0 % 10
    }
}
impl Eq for LastDigit {}
impl std::hash::Hash for LastDigit {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.0 % 10).hash(state)
    }
}
pub fn custom_key(seed: u32) -> u64 {
    let mut m: HashMap<LastDigit, u64> = HashMap::new();
    m.insert(LastDigit(seed), 1);
    m.len() as u64
}
