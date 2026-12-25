#[derive(Clone)]
struct MultiProductIter<I>
where
    I: Iterator + Clone,
    I::Item: Clone,
{
    iter: I,
    iter_orig: I,
}

impl<I> MultiProductIter<I>
where
    I: Iterator + Clone,
    I::Item: Clone,
{
    fn new(iter: I) -> Self {
        Self {
            iter: iter.clone(),
            iter_orig: iter,
        }
    }
}

pub fn multi_product_new_check(seed: u64) -> u64 {
    let n = (seed % 50) as u32;
    let iter = 0u32..n;
    let mpi = MultiProductIter::new(iter);
    let mut cloned = mpi.iter.clone();
    let mut acc = 0u64;
    loop {
        match cloned.next() {
            Some(v) => acc = acc.wrapping_mul(31).wrapping_add(v as u64),
            None => break,
        }
    }
    let mut orig = mpi.iter_orig;
    loop {
        match orig.next() {
            Some(v) => acc = acc.wrapping_mul(31).wrapping_add(v as u64),
            None => break,
        }
    }
    acc
}
