pub trait IntersperseElement<Item> {
    fn generate(&mut self) -> Item;
}

#[derive(Debug, Clone)]
pub struct IntersperseElementSimple<Item>(Item);

impl<Item: Clone> IntersperseElement<Item> for IntersperseElementSimple<Item> {
    fn generate(&mut self) -> Item {
        self.0.clone()
    }
}

pub fn generate_check(seed: u64) -> u64 {
    let mut elem = IntersperseElementSimple((seed % 1000) as u32);
    let a = elem.generate();
    let b = elem.generate();
    let mut acc = (a as u64).wrapping_mul(31).wrapping_add(b as u64);
    let mut elem2 = IntersperseElementSimple(vec![1u32, 2, 3]);
    let v = elem2.generate();
    for i in 0..v.len() {
        acc = acc.wrapping_mul(31).wrapping_add(v[i] as u64);
    }
    acc
}
