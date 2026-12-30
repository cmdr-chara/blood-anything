//! Runtime oracle for generic iterator witness bodies in itertools.
//! Run as a small Cargo binary depending on the pinned itertools crate.

use itertools::Itertools;

#[derive(Clone, Copy, Debug)]
struct ScalarProbe {
    v: [i32; 4],
    at: usize,
}

impl ScalarProbe {
    fn new(first: i32) -> Self {
        Self {
            v: [first, first + 1, first + 2, first + 3],
            at: 0,
        }
    }
}

impl Iterator for ScalarProbe {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        let out = *self.v.get(self.at)?;
        self.at += 1;
        Some(out)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = 4 - self.at;
        (left, Some(left))
    }
}

#[derive(Debug)]
struct ZipProbe {
    front: usize,
    back: usize,
    base: i32,
}

impl ZipProbe {
    fn new(base: i32) -> Self {
        Self::with_len(base, 4)
    }
    fn with_len(base: i32, len: usize) -> Self {
        Self {
            front: 0,
            back: len,
            base,
        }
    }
}

impl Iterator for ZipProbe {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        let out = self.base + self.front as i32;
        self.front += 1;
        Some(out)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.back - self.front;
        (left, Some(left))
    }
}
impl DoubleEndedIterator for ZipProbe {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back -= 1;
        Some(self.base + self.back as i32)
    }
}
impl ExactSizeIterator for ZipProbe {}

struct OnceEmptyProbe {
    state: usize,
    base: i32,
}
impl OnceEmptyProbe {
    fn new(base: i32) -> Self {
        Self { state: 0, base }
    }
}
impl Iterator for OnceEmptyProbe {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.state == 0 {
            self.state = 1;
            None
        } else if self.state == 1 {
            self.state = 2;
            Some(self.base)
        } else if self.state == 2 {
            self.state = 3;
            Some(self.base + 1)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct OptionProbe {
    at: usize,
}

impl Iterator for OptionProbe {
    type Item = Option<i32>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= 4 {
            return None;
        }
        self.at += 1;
        Some(Some(9 + self.at as i32))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = 4 - self.at;
        (left, Some(left))
    }
}

#[derive(Clone, Copy, Debug)]
struct ResultProbe {
    at: usize,
}

impl Iterator for ResultProbe {
    type Item = Result<i32, bool>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= 4 {
            return None;
        }
        self.at += 1;
        Some(Ok(self.at as i32))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = 4 - self.at;
        (left, Some(left))
    }
}

#[derive(Clone, Copy, Debug)]
struct InexactProbe {
    at: usize,
}

impl Iterator for InexactProbe {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= 4 {
            return None;
        }
        self.at += 1;
        Some(self.at as i32)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (4 - self.at, None)
    }
}

#[derive(Clone, Copy, Debug)]
struct UnfusedProbe {
    calls: usize,
}

impl UnfusedProbe {
    fn new() -> Self {
        Self { calls: 0 }
    }
}

impl Iterator for UnfusedProbe {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        self.calls += 1;
        if self.calls == 1 {
            None
        } else if self.calls <= 5 {
            Some(70 + self.calls as i32)
        } else {
            None
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = 5usize.saturating_sub(self.calls);
        (left, Some(left))
    }
}

#[derive(Copy, Clone)]
struct CollectOverrideProbe;

impl Iterator for CollectOverrideProbe {
    type Item = i32;

    fn next(&mut self) -> Option<i32> {
        None
    }

    fn collect<B: std::iter::FromIterator<i32>>(self) -> B {
        vec![99].into_iter().collect()
    }
}

// Exact copies of the private itertools implementation bodies under test.
fn minmax_impl<I, K, F, L>(mut it: I, mut key_for: F, mut lt: L) -> itertools::MinMaxResult<I::Item>
where
    I: Iterator,
    F: FnMut(&I::Item) -> K,
    L: FnMut(&I::Item, &I::Item, &K, &K) -> bool,
{
    let (mut min, mut max, mut min_key, mut max_key) = match it.next() {
        None => return itertools::MinMaxResult::NoElements,
        Some(x) => match it.next() {
            None => return itertools::MinMaxResult::OneElement(x),
            Some(y) => {
                let xk = key_for(&x);
                let yk = key_for(&y);
                if !lt(&y, &x, &yk, &xk) {
                    (x, y, xk, yk)
                } else {
                    (y, x, yk, xk)
                }
            }
        },
    };

    loop {
        let first = match it.next() {
            None => break,
            Some(x) => x,
        };
        let second = match it.next() {
            None => {
                let first_key = key_for(&first);
                if lt(&first, &min, &first_key, &min_key) {
                    min = first;
                } else if !lt(&first, &max, &first_key, &max_key) {
                    max = first;
                }
                break;
            }
            Some(x) => x,
        };
        let first_key = key_for(&first);
        let second_key = key_for(&second);
        if !lt(&second, &first, &second_key, &first_key) {
            if lt(&first, &min, &first_key, &min_key) {
                min = first;
                min_key = first_key;
            }
            if !lt(&second, &max, &second_key, &max_key) {
                max = second;
                max_key = second_key;
            }
        } else {
            if lt(&second, &min, &second_key, &min_key) {
                min = second;
                min_key = second_key;
            }
            if !lt(&first, &max, &first_key, &max_key) {
                max = first;
                max_key = first_key;
            }
        }
    }

    itertools::MinMaxResult::MinMax(min, max)
}

fn min_set_impl<I, K, F, Compare>(mut it: I, mut key_for: F, mut compare: Compare) -> Vec<I::Item>
where
    I: Iterator,
    F: FnMut(&I::Item) -> K,
    Compare: FnMut(&I::Item, &I::Item, &K, &K) -> std::cmp::Ordering,
{
    match it.next() {
        None => Vec::new(),
        Some(element) => {
            let mut current_key = key_for(&element);
            let mut result = vec![element];
            it.for_each(|element| {
                let key = key_for(&element);
                match compare(&element, &result[0], &key, &current_key) {
                    std::cmp::Ordering::Less => {
                        result.clear();
                        result.push(element);
                        current_key = key;
                    }
                    std::cmp::Ordering::Equal => {
                        result.push(element);
                    }
                    std::cmp::Ordering::Greater => {}
                }
            });
            result
        }
    }
}

fn max_set_impl<I, K, F, Compare>(it: I, key_for: F, mut compare: Compare) -> Vec<I::Item>
where
    I: Iterator,
    F: FnMut(&I::Item) -> K,
    Compare: FnMut(&I::Item, &I::Item, &K, &K) -> std::cmp::Ordering,
{
    min_set_impl(it, key_for, |it1, it2, key1, key2| {
        compare(it2, it1, key2, key1)
    })
}

fn main() {
    let mut fused_all = (1..5).fuse();
    let fused_all_out = fused_all.all(|x| x < 2);
    assert!(!fused_all_out);
    assert_eq!(fused_all.next(), Some(3));
    let mut fused_any = (1..5).fuse();
    let fused_any_out = fused_any.any(|x| x > 1);
    assert!(fused_any_out);
    assert_eq!(fused_any.next(), Some(3));
    assert_eq!(
        ScalarProbe::new(10).map_into::<i64>().size_hint(),
        (4, Some(4))
    );

    let mut interleave = ScalarProbe::new(10).interleave_shortest(ScalarProbe::new(20));
    assert_eq!(interleave.next(), Some(10));
    assert_eq!(interleave.next(), Some(20));
    assert_eq!(interleave.next(), Some(11));
    assert_eq!(interleave.size_hint(), (5, Some(5)));
    assert_eq!(interleave.collect::<Vec<_>>(), vec![21, 12, 22, 13, 23]);

    assert_eq!(
        itertools::put_back(ScalarProbe::new(10)).size_hint(),
        (4, Some(4))
    );
    assert_eq!(itertools::put_back(ScalarProbe::new(10)).count(), 4);
    let mut put_back = itertools::put_back(ScalarProbe::new(10));
    assert_eq!(put_back.put_back(9), None);
    assert_eq!(put_back.size_hint(), (5, Some(5)));
    assert_eq!(put_back.count(), 5);

    assert_eq!(
        ScalarProbe::new(10)
            .cartesian_product(ScalarProbe::new(20))
            .size_hint(),
        (16, Some(16))
    );

    let mut cartesian = ScalarProbe::new(10).cartesian_product(ScalarProbe::new(20));
    assert_eq!(cartesian.next(), Some((10, 20)));
    assert_eq!(cartesian.next(), Some((10, 21)));
    assert_eq!(cartesian.next(), Some((10, 22)));
    assert_eq!(cartesian.next(), Some((10, 23)));
    assert_eq!(cartesian.next(), Some((11, 20)));
    assert_eq!(cartesian.by_ref().count(), 11);

    let mut parts_source = itertools::put_back(ScalarProbe::new(30));
    assert_eq!(parts_source.put_back(29), None);
    let (top, mut inner) = parts_source.into_parts();
    assert_eq!(top, Some(29));
    assert_eq!(inner.next(), Some(30));

    use itertools::EitherOrBoth::{Both, Left, Right};
    assert_eq!(Left::<i32, i32>(3).left_and_right(), (Some(3), None));
    assert_eq!(Right::<i32, i32>(4).left_and_right(), (None, Some(4)));
    assert_eq!(Both(5, 6).left_and_right(), (Some(5), Some(6)));

    assert_eq!(
        itertools::sorted(vec![4, 1, 3, 2].into_iter()).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    assert_eq!(
        itertools::sorted_unstable(vec![4, 1, 3, 2].into_iter()).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    assert_eq!(OptionProbe { at: 0 }.while_some().size_hint(), (0, Some(4)));
    let mut some = OptionProbe { at: 0 }.while_some();
    assert_eq!(some.next(), Some(10));
    assert_eq!(some.next(), Some(11));
    assert_eq!(some.next(), Some(12));
    assert_eq!(some.next(), Some(13));
    assert_eq!(some.next(), None);

    let mut peeks = ScalarProbe::new(10).multipeek();
    assert_eq!(peeks.size_hint(), (4, Some(4)));
    assert_eq!(
        itertools::multipeek(ScalarProbe::new(10)).size_hint(),
        (4, Some(4))
    );
    assert_eq!(
        (peeks.peek().copied(), peeks.peek().copied()),
        (Some(10), Some(11))
    );
    assert_eq!(peeks.size_hint(), (4, Some(4)));
    peeks.reset_peek();
    assert_eq!(
        (peeks.peek().copied(), peeks.size_hint()),
        (Some(10), (4, Some(4)))
    );
    let mut nth = itertools::peek_nth(ScalarProbe::new(10));
    assert_eq!(nth.size_hint(), (4, Some(4)));
    assert_eq!(
        (nth.peek_nth(1).copied(), nth.size_hint()),
        (Some(11), (4, Some(4)))
    );
    let tuple1 = ScalarProbe::new(10).tuple_combinations::<(i32,)>();
    assert_eq!(tuple1.size_hint(), (4, Some(4)));
    assert_eq!(tuple1.count(), 4);

    let t2 = ScalarProbe::new(10).tuple_combinations::<(i32, i32)>();
    assert_eq!(t2.size_hint(), (6, Some(6)));
    assert_eq!(t2.count(), 6);
    let t3 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32)>();
    assert_eq!(t3.size_hint(), (4, Some(4)));
    assert_eq!(t3.count(), 4);
    let t4 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32)>();
    assert_eq!(t4.size_hint(), (1, Some(1)));
    assert_eq!(t4.count(), 1);
    let t5 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32, i32)>();
    assert_eq!(t5.size_hint(), (0, Some(0)));
    assert_eq!(t5.count(), 0);
    let t6 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t6.size_hint(), (0, Some(0)));
    assert_eq!(t6.count(), 0);
    let t7 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t7.size_hint(), (0, Some(0)));
    assert_eq!(t7.count(), 0);
    let t8 = ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t8.size_hint(), (0, Some(0)));
    assert_eq!(t8.count(), 0);
    let t9 =
        ScalarProbe::new(10).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t9.size_hint(), (0, Some(0)));
    assert_eq!(t9.count(), 0);
    let t10 = ScalarProbe::new(10)
        .tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t10.size_hint(), (0, Some(0)));
    assert_eq!(t10.count(), 0);
    let t11 = ScalarProbe::new(10)
        .tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t11.size_hint(), (0, Some(0)));
    assert_eq!(t11.count(), 0);
    let t12 = ScalarProbe::new(10)
        .tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(t12.size_hint(), (0, Some(0)));
    assert_eq!(t12.count(), 0);

    assert_eq!(
        ResultProbe { at: 0 }.filter_ok(|_| true).size_hint(),
        (0, Some(4))
    );
    assert_eq!(
        ResultProbe { at: 0 }.filter_map_ok(|x| Some(x)).size_hint(),
        (0, Some(4))
    );

    let mut err = ScalarProbe::new(10).exactly_one().unwrap_err();
    assert_eq!(err.size_hint(), (4, Some(4)));
    assert_eq!(
        err.to_string(),
        "got at least 2 elements when exactly one was expected"
    );
    assert_eq!(err.next(), Some(10));
    assert_eq!(err.size_hint(), (3, Some(3)));
    assert_eq!(err.count(), 3);

    let empty = ScalarProbe { v: [0; 4], at: 4 };
    let empty_err = empty.exactly_one().unwrap_err();
    assert_eq!(empty_err.size_hint(), (0, Some(0)));
    assert_eq!(
        empty_err.to_string(),
        "got zero elements when exactly one was expected"
    );
    assert_eq!(empty_err.count(), 0);

    let merged = vec![ScalarProbe::new(10)].into_iter().kmerge();
    assert_eq!(merged.size_hint(), (4, Some(4)));

    let mut put_back_n = itertools::put_back_n(ScalarProbe::new(10));
    put_back_n.put_back(9);
    assert_eq!(put_back_n.size_hint(), (5, Some(5)));

    assert_eq!(
        ScalarProbe::new(10)
            .take_while_inclusive(|_| true)
            .size_hint(),
        (0, Some(4))
    );
    assert_eq!(
        ScalarProbe::new(10)
            .zip_eq(ScalarProbe::new(20))
            .size_hint(),
        (4, Some(4))
    );

    macro_rules! zip_size {
        ($name:ident, $($value:expr),+) => {
            let $name = itertools::Zip::from(($($value,)+));
            assert_eq!($name.size_hint(), (4, Some(4)));
        };
    }
    zip_size!(z2, ScalarProbe::new(30), ScalarProbe::new(40));
    zip_size!(
        z3,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50)
    );
    zip_size!(
        z4,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60)
    );
    zip_size!(
        z5,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70)
    );
    zip_size!(
        z6,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80)
    );
    zip_size!(
        z7,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90)
    );
    zip_size!(
        z8,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90),
        ScalarProbe::new(100)
    );
    zip_size!(
        z9,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90),
        ScalarProbe::new(100),
        ScalarProbe::new(110)
    );
    zip_size!(
        z10,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90),
        ScalarProbe::new(100),
        ScalarProbe::new(110),
        ScalarProbe::new(120)
    );
    zip_size!(
        z11,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90),
        ScalarProbe::new(100),
        ScalarProbe::new(110),
        ScalarProbe::new(120),
        ScalarProbe::new(130)
    );
    zip_size!(
        z12,
        ScalarProbe::new(30),
        ScalarProbe::new(40),
        ScalarProbe::new(50),
        ScalarProbe::new(60),
        ScalarProbe::new(70),
        ScalarProbe::new(80),
        ScalarProbe::new(90),
        ScalarProbe::new(100),
        ScalarProbe::new(110),
        ScalarProbe::new(120),
        ScalarProbe::new(130),
        ScalarProbe::new(140)
    );

    macro_rules! zip_roundtrip {
        ($name:ident, $($base:expr),+) => {{
            let mut $name = itertools::Zip::from(($(ZipProbe::new($base),)+));
            assert_eq!($name.next(), Some(($($base,)+)));
            assert_eq!($name.next_back(), Some(($(($base + 3),)+)));
            assert_eq!($name.next(), Some(($(($base + 1),)+)));
            assert_eq!($name.next_back(), Some(($(($base + 2),)+)));
            assert_eq!($name.next(), None);
            assert_eq!($name.next_back(), None);
        }};
    }
    zip_roundtrip!(zr2, 30, 40);
    zip_roundtrip!(zr3, 30, 40, 50);
    zip_roundtrip!(zr4, 30, 40, 50, 60);
    zip_roundtrip!(zr5, 30, 40, 50, 60, 70);
    zip_roundtrip!(zr6, 30, 40, 50, 60, 70, 80);
    zip_roundtrip!(zr7, 30, 40, 50, 60, 70, 80, 90);
    zip_roundtrip!(zr8, 30, 40, 50, 60, 70, 80, 90, 100);
    zip_roundtrip!(zr9, 30, 40, 50, 60, 70, 80, 90, 100, 110);
    zip_roundtrip!(zr10, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120);
    zip_roundtrip!(zr11, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130);
    zip_roundtrip!(zr12, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140);

    let mut uneven = itertools::Zip::from((ZipProbe::with_len(30, 4), ZipProbe::with_len(40, 2)));
    assert_eq!(uneven.next_back(), Some((31, 41)));
    assert_eq!(uneven.next_back(), Some((30, 40)));
    assert_eq!(uneven.next_back(), None);
    let mut short_right =
        itertools::Zip::from((ZipProbe::with_len(30, 1), ZipProbe::with_len(40, 0)));
    assert_eq!(short_right.next_back(), None);
    assert_eq!(short_right.next(), None);

    let units: () = itertools::MultiUnzip::multiunzip(vec![(), (), ()].into_iter());
    assert_eq!(units, ());

    let mut short_circuit = itertools::Zip::from((
        ZipProbe::with_len(30, 2),
        OnceEmptyProbe::new(40),
        ZipProbe::with_len(50, 2),
    ));
    assert_eq!(short_circuit.next(), None);
    assert_eq!(short_circuit.next(), Some((31, 40, 50)));

    let mut backward = itertools::repeat_n(7, 2);
    assert_eq!(backward.next_back(), Some(7));
    assert_eq!(backward.next_back(), Some(7));
    assert_eq!(backward.next_back(), None);
    let mut peeking = itertools::repeat_n(7, 2);
    assert_eq!(
        itertools::PeekingNext::peeking_next(&mut peeking, |x| *x == 7),
        Some(7)
    );
    assert_eq!(
        itertools::PeekingNext::peeking_next(&mut peeking, |x| *x == 8),
        None
    );

    let mut dropped = ScalarProbe::new(10).dropping(2);
    assert_eq!(dropped.next(), Some(12));
    assert_eq!(dropped.next(), Some(13));
    assert_eq!(dropped.next(), None);
    assert_eq!(ScalarProbe::new(10).try_len(), Ok(4));
    assert!(InexactProbe { at: 0 }.try_len().is_err());

    let mut fused_interleave = ScalarProbe::new(10).interleave(ScalarProbe::new(20));
    assert_eq!(fused_interleave.size_hint(), (8, Some(8)));
    assert_eq!(fused_interleave.next(), Some(10));
    assert_eq!(fused_interleave.next(), Some(20));
    assert_eq!(fused_interleave.next(), Some(11));
    assert_eq!(fused_interleave.size_hint(), (5, Some(5)));
    assert_eq!(
        fused_interleave.collect::<Vec<_>>(),
        vec![21, 12, 22, 13, 23]
    );

    let noncopy_fused = ZipProbe::new(30).interleave(ZipProbe::new(40));
    assert_eq!(noncopy_fused.size_hint(), (8, Some(8)));

    let mut sparsely_fused = UnfusedProbe::new().interleave(ScalarProbe::new(20));
    assert_eq!(sparsely_fused.next(), Some(20));
    assert_eq!(sparsely_fused.next(), Some(21));
    assert_eq!(sparsely_fused.next(), Some(22));
    assert_eq!(sparsely_fused.size_hint(), (1, Some(1)));
    assert_eq!(sparsely_fused.next(), Some(23));
    assert_eq!(sparsely_fused.next(), None);

    let interspersed = ScalarProbe::new(10).intersperse_with(|| 0);
    assert_eq!(interspersed.size_hint(), (7, Some(7)));
    let interspersed_fixed = ScalarProbe::new(10).intersperse(0);
    assert_eq!(interspersed_fixed.size_hint(), (7, Some(7)));
    let padded = ScalarProbe::new(10).pad_using(6, |_| 0);
    assert_eq!(padded.size_hint(), (6, Some(6)));
    let longest = ScalarProbe::new(10).zip_longest(ScalarProbe::new(20));
    assert_eq!(longest.size_hint(), (4, Some(4)));

    let tuples = ScalarProbe::new(10).tuples::<(i32, i32)>();
    assert_eq!(tuples.size_hint(), (2, Some(2)));
    let windows = ScalarProbe::new(10).tuple_windows::<(i32, i32)>();
    assert_eq!(windows.size_hint(), (3, Some(3)));

    assert_eq!(
        ScalarProbe::new(10).get(1..3).collect::<Vec<_>>(),
        vec![11, 12]
    );
    assert_eq!(
        ScalarProbe::new(10).get(1..=2).collect::<Vec<_>>(),
        vec![11, 12]
    );
    assert!(std::panic::catch_unwind(|| {
        let _ = ScalarProbe::new(10).get(0..=usize::MAX);
    })
    .is_err());
    assert_eq!(
        ScalarProbe::new(10).get(..2).collect::<Vec<_>>(),
        vec![10, 11]
    );
    assert_eq!(
        ScalarProbe::new(10).get(..=1).collect::<Vec<_>>(),
        vec![10, 11]
    );
    assert_eq!(
        ScalarProbe::new(10).get(1..).collect::<Vec<_>>(),
        vec![11, 12, 13]
    );

    // unary zip conversion next back and size hint oracle
    let mut pb_last = itertools::put_back(10..12);
    pb_last.put_back(99);
    assert_eq!(pb_last.last(), Some(11));
    let mut pb_top = itertools::put_back(10..10);
    pb_top.put_back(99);
    assert_eq!(pb_top.last(), Some(99));

    // tuple combinations next oracle
    let combos: Vec<(i32, i32)> = (10..14).tuple_combinations::<(i32, i32)>().collect();
    assert_eq!(
        combos,
        vec![(10, 11), (10, 12), (10, 13), (11, 12), (11, 13), (12, 13)]
    );
    let triples: Vec<(i32, i32, i32)> = (10..14).tuple_combinations::<(i32, i32, i32)>().collect();
    assert_eq!(
        triples,
        vec![(10, 11, 12), (10, 11, 13), (10, 12, 13), (11, 12, 13)]
    );

    let mut mp_next = itertools::multipeek(10..12);
    assert_eq!(mp_next.next(), Some(10));
    assert_eq!(mp_next.next(), Some(11));
    assert_eq!(mp_next.next(), None);
    let mut pn_next = itertools::peek_nth(20..22);
    assert_eq!(pn_next.next(), Some(20));
    assert_eq!(pn_next.next(), Some(21));
    assert_eq!(pn_next.next(), None);
    let mut pbn_next = itertools::put_back_n(30..31);
    pbn_next.put_back(28);
    pbn_next.put_back(29);
    assert_eq!(pbn_next.next(), Some(29));
    assert_eq!(pbn_next.next(), Some(28));
    assert_eq!(pbn_next.next(), Some(30));
    assert_eq!(pbn_next.next(), None);

    let mut z1 = itertools::Zip::from((10..13,));
    assert_eq!(z1.size_hint(), (3, Some(3)));
    assert_eq!(z1.next(), Some((10,)));
    assert_eq!(z1.next(), Some((11,)));
    let mut z1b = itertools::Zip::from((ZipProbe::with_len(20, 3),));
    assert_eq!(z1b.next_back(), Some((22,)));
    assert_eq!(z1b.next_back(), Some((21,)));
    let mut tc_oracle1 = (0..15).tuple_combinations::<(i32,)>();
    assert_eq!(tc_oracle1.next(), Some((0,)));
    assert_eq!(tc_oracle1.next(), Some((1,)));
    let mut tc_oracle2 = (0..15).tuple_combinations::<(i32, i32)>();
    assert_eq!(tc_oracle2.next(), Some((0, 1)));
    assert_eq!(tc_oracle2.next(), Some((0, 2)));
    let mut tc_oracle3 = (0..15).tuple_combinations::<(i32, i32, i32)>();
    assert_eq!(tc_oracle3.next(), Some((0, 1, 2)));
    assert_eq!(tc_oracle3.next(), Some((0, 1, 3)));
    let mut tc_oracle4 = (0..15).tuple_combinations::<(i32, i32, i32, i32)>();
    assert_eq!(tc_oracle4.next(), Some((0, 1, 2, 3)));
    assert_eq!(tc_oracle4.next(), Some((0, 1, 2, 4)));
    let mut tc_oracle5 = (0..15).tuple_combinations::<(i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle5.next(), Some((0, 1, 2, 3, 4)));
    assert_eq!(tc_oracle5.next(), Some((0, 1, 2, 3, 5)));
    let mut tc_oracle6 = (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle6.next(), Some((0, 1, 2, 3, 4, 5)));
    assert_eq!(tc_oracle6.next(), Some((0, 1, 2, 3, 4, 6)));
    let mut tc_oracle7 = (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle7.next(), Some((0, 1, 2, 3, 4, 5, 6)));
    assert_eq!(tc_oracle7.next(), Some((0, 1, 2, 3, 4, 5, 7)));
    let mut tc_oracle8 = (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle8.next(), Some((0, 1, 2, 3, 4, 5, 6, 7)));
    assert_eq!(tc_oracle8.next(), Some((0, 1, 2, 3, 4, 5, 6, 8)));
    let mut tc_oracle9 =
        (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle9.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 8)));
    assert_eq!(tc_oracle9.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 9)));
    let mut tc_oracle10 =
        (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle10.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 9)));
    assert_eq!(tc_oracle10.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 10)));
    let mut tc_oracle11 =
        (0..15).tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(tc_oracle11.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10)));
    assert_eq!(tc_oracle11.next(), Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11)));
    let mut tc_oracle12 = (0..15)
        .tuple_combinations::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)>();
    assert_eq!(
        tc_oracle12.next(),
        Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11))
    );
    assert_eq!(
        tc_oracle12.next(),
        Some((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12))
    );
    let fused_collect: Vec<_> = CollectOverrideProbe.fuse().collect();
    assert!(fused_collect.is_empty());

    // PutBack mutation, iteration, nth and peeking-next oracle.
    let mut pb_exact = itertools::put_back(10..14);
    assert_eq!(pb_exact.put_back(9), None);
    assert_eq!(pb_exact.put_back(8), Some(9));
    assert_eq!(pb_exact.next(), Some(8));
    assert_eq!(pb_exact.next(), Some(10));
    let pb_builder = itertools::put_back(20..24).with_value(7);
    assert_eq!(pb_builder.into_parts().0, Some(7));
    let mut pb_nth = itertools::put_back(40..44).with_value(30);
    assert_eq!(pb_nth.nth(0), Some(30));
    let mut pb_nth_two = itertools::put_back(40..44).with_value(30);
    assert_eq!(pb_nth_two.nth(2), Some(41));
    let mut pb_peek = itertools::put_back(10..14).with_value(7);
    use itertools::PeekingNext;
    assert_eq!(pb_peek.peeking_next(|x| *x > 8), None);
    assert_eq!(pb_peek.peeking_next(|x| *x < 8), Some(7));
    assert_eq!(pb_peek.peeking_next(|x| *x < 11), Some(10));
    let mut pbn_peek = itertools::put_back_n(10..14);
    pbn_peek.put_back(8);
    assert_eq!(pbn_peek.peeking_next(|x| *x > 9), None);
    assert_eq!(pbn_peek.peeking_next(|x| *x < 9), Some(8));

    // diff_with oracle, including preservation of mismatching heads.
    assert!(itertools::diff_with(10..14, 10..14, |a, b| a == b).is_none());
    let mismatch = itertools::diff_with(10..14, [10, 99, 21, 22], |a, b| a == b).unwrap();
    match mismatch {
        itertools::Diff::FirstMismatch(idx, mut ri, mut rj) => {
            assert_eq!(idx, 1);
            assert_eq!(ri.next(), Some(11));
            assert_eq!(ri.next(), Some(12));
            assert_eq!(ri.next(), Some(13));
            assert_eq!(ri.next(), None);
            assert_eq!(rj.next(), Some(99));
            assert_eq!(rj.next(), Some(21));
            assert_eq!(rj.next(), Some(22));
            assert_eq!(rj.next(), None);
        }
        _ => panic!("unexpected diff"),
    }
    assert!(matches!(
        itertools::diff_with(10..14, std::iter::empty::<i32>(), |a, b| a == b),
        Some(itertools::Diff::Shorter(0, _))
    ));
    assert!(matches!(
        itertools::diff_with(std::iter::empty::<i32>(), 20..24, |a, b| a == b),
        Some(itertools::Diff::Longer(0, _))
    ));

    // Exact private implementation copies and their public wrappers.
    let direct_minmax = minmax_impl([4, 2, 9, 1].into_iter(), |x| *x, |_, _, ka, kb| ka < kb);
    assert!(matches!(
        direct_minmax,
        itertools::MinMaxResult::MinMax(1, 9)
    ));
    let direct_one = minmax_impl([1].into_iter(), |x| *x, |_, _, ka, kb| ka < kb);
    assert!(matches!(direct_one, itertools::MinMaxResult::OneElement(1)));
    let direct_empty = minmax_impl(std::iter::empty::<i32>(), |x| *x, |_, _, ka, kb| ka < kb);
    assert!(matches!(direct_empty, itertools::MinMaxResult::NoElements));
    let mut key_calls = 0usize;
    let keyed = minmax_impl(
        10..14,
        |x| {
            key_calls += 1;
            *x
        },
        |_, _, ka, kb| ka < kb,
    );
    assert!(matches!(keyed, itertools::MinMaxResult::MinMax(10, 13)));
    assert_eq!(key_calls, 4);

    let direct_min = min_set_impl([3, 1, 1, 2].into_iter(), |x| *x, |_, _, ka, kb| ka.cmp(kb));
    assert_eq!(direct_min, vec![1, 1]);
    let direct_max = max_set_impl([3, 1, 3, 2].into_iter(), |x| *x, |_, _, ka, kb| ka.cmp(kb));
    assert_eq!(direct_max, vec![3, 3]);
    let mut set_key_calls = 0usize;
    let mut compare_calls = 0usize;
    let set_copy = min_set_impl(
        10..14,
        |x| {
            set_key_calls += 1;
            *x
        },
        |_, _, ka, kb| {
            compare_calls += 1;
            ka.cmp(kb)
        },
    );
    assert_eq!(set_copy, vec![10]);
    assert_eq!(set_key_calls, 4);
    assert_eq!(compare_calls, 3);

    assert_eq!([3, 1, 1, 2].into_iter().min_set(), vec![1, 1]);
    assert_eq!(
        [3, 1, 1, 2].into_iter().min_set_by(|a, b| b.cmp(a)),
        vec![3]
    );
    assert_eq!([3, 1, 1, 2].into_iter().min_set_by_key(|x| -x), vec![3]);
    assert_eq!([3, 1, 3, 2].into_iter().max_set(), vec![3, 3]);
    assert_eq!(
        [3, 1, 3, 2].into_iter().max_set_by(|a, b| b.cmp(a)),
        vec![1]
    );
    assert_eq!([3, 1, 3, 2].into_iter().max_set_by_key(|x| -x), vec![1]);
    assert!(matches!(
        (10..14).minmax(),
        itertools::MinMaxResult::MinMax(10, 13)
    ));
    assert!(matches!(
        (10..14).minmax_by_key(|x| -x),
        itertools::MinMaxResult::MinMax(13, 10)
    ));
    assert!(matches!(
        (10..14).minmax_by(|a, b| b.cmp(a)),
        itertools::MinMaxResult::MinMax(13, 10)
    ));
}
