// Verbatim bodies unlocked by structural Clone repetition. Scaffolding is noted
// per type; numeric wrappers are not part of the compared bodies.
use std::cmp;
use std::ops::{Add, AddAssign, Sub, SubAssign};

pub struct FenwickTree<T>
where
    T: Add<Output = T> + AddAssign + Sub<Output = T> + SubAssign + Copy + Default,
{
    data: Vec<T>,
}

impl<T> FenwickTree<T>
where
    T: Add<Output = T> + AddAssign + Sub<Output = T> + SubAssign + Copy + Default,
{
    pub fn with_capacity(capacity: usize) -> Self {
        FenwickTree {
            data: vec![T::default(); capacity + 1],
        }
    }
}

pub fn fenwick_with_capacity_probe(seed: u64) -> u64 {
    let capacity = (seed % 17) as usize;
    let tree = FenwickTree::<u64>::with_capacity(capacity);
    tree.data.len() as u64 * 1000 + tree.data.iter().sum::<u64>()
}

struct HistSet {
    data: Vec<[u32; 256]>,
    expected_count: u32,
}

impl HistSet {
    fn new(num_channels: u8, expected_count: u32) -> HistSet {
        HistSet {
            data: vec![[0u32; 256]; num_channels.into()],
            expected_count,
        }
    }
}

pub fn histset_new_probe(seed: u64) -> u64 {
    let channels = (seed % 4 + 1) as u8;
    let expected = (seed % 977) as u32;
    let set = HistSet::new(channels, expected);
    let mut hash = set.expected_count as u64;
    for hist in set.data {
        hash = hash.wrapping_mul(257).wrapping_add(hist.len() as u64);
        for value in hist {
            hash = hash.wrapping_add(value as u64);
        }
    }
    hash
}

trait Zero {
    fn zero() -> Self;
}

impl Zero for u32 {
    fn zero() -> Self {
        0
    }
}

pub struct Array3d<T> {
    data: Vec<T>,
    lengths: [usize; 3],
}

fn data_length(lengths: [usize; 3]) -> usize {
    lengths[0] * lengths[1] * lengths[2]
}

impl<T: Zero + Clone> Array3d<T> {
    fn new(lengths: [usize; 3]) -> Array3d<T> {
        let data = vec![Zero::zero(); data_length(lengths)];
        Array3d { data, lengths }
    }
}

pub fn array3d_new_probe(seed: u64) -> u64 {
    let lengths = [
        (seed % 3 + 1) as usize,
        ((seed >> 8) % 3 + 1) as usize,
        ((seed >> 16) % 3 + 1) as usize,
    ];
    let array = Array3d::<u32>::new(lengths);
    let mut hash = array.data.len() as u64;
    for value in array.data {
        hash = hash.wrapping_mul(31).wrapping_add(value as u64);
    }
    for length in array.lengths {
        hash = hash.wrapping_mul(17).wrapping_add(length as u64);
    }
    hash
}
