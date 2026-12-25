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

use std::collections::HashMap as H2;

// Struct keys hash field-by-field through user-visible impls: must stay TODO
// even when Eq and Hash are derived, because Blood's native hashing does not
// reproduce the field-by-field walk.
#[derive(PartialEq, Eq, Hash)]
struct Pair(u64, u64);

pub fn struct_key(seed: u64) -> u64 {
    let mut m: H2<Pair, u64> = H2::new();
    m.insert(Pair(seed % 3, 1), 7);
    *m.get(&Pair(seed % 3, 1)).unwrap_or(&0)
}

// cloned() of interior-mutability data is not exact: must stay TODO.
pub fn copied_cell_like(seed: u64) -> u64 {
    use std::cell::RefCell;
    let cell = RefCell::new(seed % 9);
    let r = &cell;
    let opt = Some(r);
    let copied = opt.cloned();
    match copied {
        Some(c) => c.borrow().clone(),
        None => 0,
    }
}

// Indexing a map whose values are not cloneable must stay TODO.
pub fn index_noncloneable(seed: u64) -> u64 {
    let mut m: H2<u64, std::cell::RefCell<u64>> = H2::new();
    m.insert(seed % 3, std::cell::RefCell::new(5u64));
    *m[&(seed % 3)].borrow()
}

#[derive(Clone)]
pub struct Counted(pub u32);

impl PartialEq for Counted {
    fn eq(&self, other: &Counted) -> bool {
        self.0 % 10 == other.0 % 10
    }
}

pub fn map_equality_custom(seed: u32) -> bool {
    let mut a = HashMap::new();
    let mut b = HashMap::new();
    a.insert(1u8, Counted(seed));
    b.insert(1u8, Counted(seed + 10));
    a == b
}

pub struct Bumped(pub u32);

impl Clone for Bumped {
    fn clone(&self) -> Bumped {
        Bumped(self.0 + 1)
    }
}

pub fn cloned_custom(seed: u32) -> u32 {
    let mut m = HashMap::new();
    m.insert(1u8, Bumped(seed));
    match m.get(&1).cloned() {
        Some(value) => value.0,
        None => 0,
    }
}
