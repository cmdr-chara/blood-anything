#[derive(Clone)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

pub struct Counter {
    pub value: u32,
}

impl Clone for Counter {
    fn clone(&self) -> Self {
        Counter { value: self.value.wrapping_add(1) }
    }
}

pub fn clone_derived(seed: u64) -> u64 {
    let p = Point { x: seed as u32, y: 7 };
    let q = p.clone();
    (q.x.wrapping_add(q.y)) as u64
}

pub fn clone_handwritten(seed: u64) -> u64 {
    let c = Counter { value: seed as u32 };
    let d = c.clone();
    d.value as u64
}

pub fn clone_vec(seed: u64) -> u64 {
    let v = vec![seed as u32, 2, 3];
    let w = v.clone();
    w.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
