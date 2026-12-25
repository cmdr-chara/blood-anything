// Verbatim ziptuple macro/impl shape from itertools/src/ziptuple.rs, with the
// crate-local size_hint::min helper copied verbatim. Count is verification
// scaffolding: a Copy iterator so Blood can instantiate the generic bodies.
use std::cmp;

pub type SizeHint = (usize, Option<usize>);

/// Return the minimum
#[inline]
pub fn min(a: SizeHint, b: SizeHint) -> SizeHint {
    let (a_lower, a_upper) = a;
    let (b_lower, b_upper) = b;
    let lower = cmp::min(a_lower, b_lower);
    let upper = match (a_upper, b_upper) {
        (Some(u1), Some(u2)) => Some(cmp::min(u1, u2)),
        _ => a_upper.or(b_upper),
    };
    (lower, upper)
}

mod size_hint {
    pub(crate) use super::min;
}

pub struct Zip<T> {
    t: T,
}

macro_rules! impl_zip_iter {
    ($($B:ident),*) => (
        #[allow(non_snake_case)]
        impl<$($B: IntoIterator),*> From<($($B,)*)> for Zip<($($B::IntoIter,)*)> {
            fn from(t: ($($B,)*)) -> Self {
                let ($($B,)*) = t;
                Zip { t: ($($B.into_iter(),)*) }
            }
        }

        #[allow(non_snake_case)]
        #[allow(unused_assignments)]
        impl<$($B),*> Iterator for Zip<($($B,)*)>
            where
            $(
                $B: Iterator,
            )*
        {
            type Item = ($($B::Item,)*);

            fn next(&mut self) -> Option<Self::Item>
            {
                let ($(ref mut $B,)*) = self.t;

                // NOTE: Just like iter::Zip, we check the iterators
                // for None in order. We may finish unevenly (some
                // iterators gave n + 1 elements, some only n).
                $(
                    let $B = match $B.next() {
                        None => return None,
                        Some(elt) => elt
                    };
                )*
                Some(($($B,)*))
            }

            fn size_hint(&self) -> (usize, Option<usize>)
            {
                let sh = (usize::MAX, None);
                let ($(ref $B,)*) = self.t;
                $(
                    let sh = size_hint::min($B.size_hint(), sh);
                )*
                sh
            }
        }
    );
}

impl_zip_iter!(A, B);
impl_zip_iter!(A, B, C);
impl_zip_iter!(A, B, C, D);
impl_zip_iter!(A, B, C, D, E);
impl_zip_iter!(A, B, C, D, E, F);
impl_zip_iter!(A, B, C, D, E, F, G);
impl_zip_iter!(A, B, C, D, E, F, G, H);
impl_zip_iter!(A, B, C, D, E, F, G, H, I);
impl_zip_iter!(A, B, C, D, E, F, G, H, I, J);
impl_zip_iter!(A, B, C, D, E, F, G, H, I, J, K);
impl_zip_iter!(A, B, C, D, E, F, G, H, I, J, K, L);

#[derive(Clone, Copy)]
pub struct Count {
    at: usize,
    end: usize,
}

impl Iterator for Count {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at >= self.end {
            return None;
        }
        let out = self.at as u64;
        self.at += 1;
        Some(out)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.end - self.at;
        (len, Some(len))
    }
}

#[derive(Clone, Copy)]
pub struct Source(Count);

impl IntoIterator for Source {
    type Item = u64;
    type IntoIter = Count;
    fn into_iter(self) -> Count {
        self.0
    }
}

fn count(seed: u64, salt: u64) -> Count {
    Count { at: 0, end: ((seed.wrapping_add(salt)) % 5 + 1) as usize }
}

fn source(seed: u64, salt: u64) -> Source {
    Source(count(seed, salt))
}

fn upper(hint: (usize, Option<usize>)) -> u64 {
    match hint.1 {
        Some(x) => x as u64,
        None => 991,
    }
}

pub fn zip2_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 2),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc
}

pub fn zip3_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 3),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc
}

pub fn zip4_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 4),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc
}

pub fn zip5_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 5),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc
}

pub fn zip6_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 6),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc
}

pub fn zip7_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 7),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc
}

pub fn zip8_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),source(seed, 7),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 8),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    acc = acc.wrapping_mul(31).wrapping_add(first.7.wrapping_add(7));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc = acc.wrapping_mul(17).wrapping_add(second.7.wrapping_add(7));
    acc
}

pub fn zip9_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),source(seed, 7),source(seed, 8),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 9),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    acc = acc.wrapping_mul(31).wrapping_add(first.7.wrapping_add(7));
    acc = acc.wrapping_mul(31).wrapping_add(first.8.wrapping_add(8));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc = acc.wrapping_mul(17).wrapping_add(second.7.wrapping_add(7));
    acc = acc.wrapping_mul(17).wrapping_add(second.8.wrapping_add(8));
    acc
}

pub fn zip10_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),source(seed, 7),source(seed, 8),source(seed, 9),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 10),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    acc = acc.wrapping_mul(31).wrapping_add(first.7.wrapping_add(7));
    acc = acc.wrapping_mul(31).wrapping_add(first.8.wrapping_add(8));
    acc = acc.wrapping_mul(31).wrapping_add(first.9.wrapping_add(9));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc = acc.wrapping_mul(17).wrapping_add(second.7.wrapping_add(7));
    acc = acc.wrapping_mul(17).wrapping_add(second.8.wrapping_add(8));
    acc = acc.wrapping_mul(17).wrapping_add(second.9.wrapping_add(9));
    acc
}

pub fn zip11_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),source(seed, 7),source(seed, 8),source(seed, 9),source(seed, 10),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 11),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    acc = acc.wrapping_mul(31).wrapping_add(first.7.wrapping_add(7));
    acc = acc.wrapping_mul(31).wrapping_add(first.8.wrapping_add(8));
    acc = acc.wrapping_mul(31).wrapping_add(first.9.wrapping_add(9));
    acc = acc.wrapping_mul(31).wrapping_add(first.10.wrapping_add(10));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc = acc.wrapping_mul(17).wrapping_add(second.7.wrapping_add(7));
    acc = acc.wrapping_mul(17).wrapping_add(second.8.wrapping_add(8));
    acc = acc.wrapping_mul(17).wrapping_add(second.9.wrapping_add(9));
    acc = acc.wrapping_mul(17).wrapping_add(second.10.wrapping_add(10));
    acc
}

pub fn zip12_probe(seed: u64) -> u64 {
    let mut z = Zip::from((source(seed, 0),source(seed, 1),source(seed, 2),source(seed, 3),source(seed, 4),source(seed, 5),source(seed, 6),source(seed, 7),source(seed, 8),source(seed, 9),source(seed, 10),source(seed, 11),));
    let hint = z.size_hint();
    let mut acc = (hint.0 as u64).wrapping_mul(977).wrapping_add(upper(hint));
    let first = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(70000 + 12),
    };
    acc = acc.wrapping_mul(31).wrapping_add(first.0.wrapping_add(0));
    acc = acc.wrapping_mul(31).wrapping_add(first.1.wrapping_add(1));
    acc = acc.wrapping_mul(31).wrapping_add(first.2.wrapping_add(2));
    acc = acc.wrapping_mul(31).wrapping_add(first.3.wrapping_add(3));
    acc = acc.wrapping_mul(31).wrapping_add(first.4.wrapping_add(4));
    acc = acc.wrapping_mul(31).wrapping_add(first.5.wrapping_add(5));
    acc = acc.wrapping_mul(31).wrapping_add(first.6.wrapping_add(6));
    acc = acc.wrapping_mul(31).wrapping_add(first.7.wrapping_add(7));
    acc = acc.wrapping_mul(31).wrapping_add(first.8.wrapping_add(8));
    acc = acc.wrapping_mul(31).wrapping_add(first.9.wrapping_add(9));
    acc = acc.wrapping_mul(31).wrapping_add(first.10.wrapping_add(10));
    acc = acc.wrapping_mul(31).wrapping_add(first.11.wrapping_add(11));
    let second = match z.next() {
        Some(value) => value,
        None => return acc.wrapping_add(80000),
    };
    acc = acc.wrapping_mul(17).wrapping_add(second.0.wrapping_add(0));
    acc = acc.wrapping_mul(17).wrapping_add(second.1.wrapping_add(1));
    acc = acc.wrapping_mul(17).wrapping_add(second.2.wrapping_add(2));
    acc = acc.wrapping_mul(17).wrapping_add(second.3.wrapping_add(3));
    acc = acc.wrapping_mul(17).wrapping_add(second.4.wrapping_add(4));
    acc = acc.wrapping_mul(17).wrapping_add(second.5.wrapping_add(5));
    acc = acc.wrapping_mul(17).wrapping_add(second.6.wrapping_add(6));
    acc = acc.wrapping_mul(17).wrapping_add(second.7.wrapping_add(7));
    acc = acc.wrapping_mul(17).wrapping_add(second.8.wrapping_add(8));
    acc = acc.wrapping_mul(17).wrapping_add(second.9.wrapping_add(9));
    acc = acc.wrapping_mul(17).wrapping_add(second.10.wrapping_add(10));
    acc = acc.wrapping_mul(17).wrapping_add(second.11.wrapping_add(11));
    acc
}
