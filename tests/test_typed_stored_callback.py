import os
from pathlib import Path
import tempfile
import unittest

from typed_ownership import TypedOwnershipTest


SOURCE = r'''
pub struct Buffer<T, F> {
    pub items: Vec<T>,
    pub combine: F,
}
pub fn join<T: Copy, F: Fn(T, T) -> T>(data: &Buffer<T, F>) -> T {
    (data.combine)(data.items[1], data.items[0])
}
pub fn caller<T: Copy, F: Fn(T, T) -> T>(data: &Buffer<T, F>) -> T {
    join(data)
}
pub fn captured(items: Vec<i32>, bias: i32) -> i32 {
    let b = Buffer {
        items,
        combine: move |a: i32, b: i32| a + b + bias,
    };
    join(&b)
}
pub fn mutate<T: Copy, F: FnMut(T, T) -> T>(data: &mut Buffer<T, F>) -> T {
    (data.combine)(data.items[1], data.items[0])
}
pub fn repeat<T: Copy>(value: T, count: usize) -> Vec<T> {
    vec![value; count]
}
pub fn repeated(count: usize) -> Vec<i32> {
    repeat(4, count)
}
pub fn replace<T: Copy>(v: &mut Vec<T>, values: &[T], start: usize, end: usize) {
    v[start..end].clone_from_slice(values);
}
pub fn update(v: &mut Vec<i32>, values: &[i32]) {
    replace(v, values, 1, 3);
}
'''

ORACLE = r'''
#[derive(Copy)]
struct Custom(i32);

impl Clone for Custom {
    fn clone(&self) -> Self {
        Self(self.0 + 1)
    }
    fn clone_from(&mut self, src: &Self) {
        self.0 += src.0;
    }
}

fn main() {
    let bias = 4;
    let b = Buffer {
        items: vec![3, 11],
        combine: move |x, y| x - y + bias,
    };
    assert_eq!(join(&b), 12);
    assert_eq!(caller(&b), 12);
    assert!(repeat(Custom(10), 0).is_empty());
    assert_eq!(repeat(Custom(10), 1)[0].0, 10);
    let mut values = repeat(Custom(10), 3);
    assert_eq!((values[0].0, values[1].0, values[2].0), (11, 11, 10));
    replace(&mut values, &[Custom(1), Custom(5)], 1, 3);
    assert_eq!((values[0].0, values[1].0, values[2].0), (11, 12, 15));
    let mut ints = repeated(3);
    assert_eq!(ints, [4, 4, 4]);
    replace(&mut ints, &[9, 3], 0, 2);
    assert_eq!(ints, [9, 3, 4]);
    update(&mut ints, &[7, 6]);
    assert_eq!(ints, [9, 7, 6]);
}
'''

BLOOD = r'''
struct Difference { bias: i32 }
impl BaTrait_BinaryFn<i32> for Difference {
    fn apply(callback: Self, left: i32, right: i32) -> i32 {
        left - right + callback.bias
    }
}
@derive(Copy)
struct Custom { x: i32 }
impl BaTrait_std_clone_Clone for Custom {
    fn clone_op(arg0: Self) -> Self { Custom { x: arg0.x + 1 } }
    fn clone_from(mut arg0: Self, arg1: Self) -> () { arg0.x += arg1.x }
}
test "stored callback and Copy witnesses" {
    let b = Buffer<i32, Difference> { items: [3, 11], combine: Difference { bias: 4 } }
    assert join<i32, Difference>(b) == 12
    assert caller<i32, Difference>(b) == 12
    let zero = repeat<Custom>(move Custom { x: 10 }, 0)
    assert zero.len() == 0
    let one = repeat<Custom>(move Custom { x: 10 }, 1)
    assert one.len() == 1 && one[0].x == 10
    let values = repeat<Custom>(move Custom { x: 10 }, 3)
    assert values[0].x == 11 && values[1].x == 11 && values[2].x == 10
    let src: Vec<Custom> = [Custom { x: 1 }, Custom { x: 5 }]
    replace<Custom>(mut values, src, 1, 3)
    assert values[0].x == 11 && values[1].x == 12 && values[2].x == 15
    assert repeat__i32(4, 3)[2] == 4 && repeated(3)[2] == 4
    let numbers = repeated(3)
    let first: Vec<i32> = [9, 3]
    replace__i32(mut numbers, first, 0, 2)
    assert numbers[0] == 9 && numbers[1] == 3 && numbers[2] == 4
    let last: Vec<i32> = [7, 6]
    update(mut numbers, last)
    assert numbers[0] == 9 && numbers[1] == 7 && numbers[2] == 6
}
'''

TREE_ORACLE = r'''
#[path = "ALGO_ROOT/src/data_structures/fenwick_tree.rs"]
mod fenwick;
#[path = "ALGO_ROOT/src/data_structures/segment_tree.rs"]
mod iterative;
#[path = "ALGO_ROOT/src/data_structures/segment_tree_recursive.rs"]
mod recursive;
#[path = "ALGO_ROOT/src/data_structures/veb_tree.rs"]
mod veb;

fn main() {
    let bias = 3;
    let merge = move |a, b| a + b + bias;
    let mut a = recursive::SegmentTree::from_vec(&[4, -2, 7, 1, 8], merge);
    assert_eq!(a.query(0..5), Ok(Some(30)));
    assert_eq!(a.query(1..4), Ok(Some(12)));
    assert_eq!(a.update(2, 5), Ok(()));
    assert_eq!(a.query(0..5), Ok(Some(28)));
    assert_eq!(a.query(2..2), Ok(None));
    assert_eq!(
        a.query(0..6),
        Err(recursive::SegmentTreeError::InvalidRange)
    );
    assert_eq!(
        a.update(5, 99),
        Err(recursive::SegmentTreeError::IndexOutOfBounds)
    );
    assert_eq!(a.query(0..5), Ok(Some(28)));
    let mut b = iterative::SegmentTree::from_vec(&[4, -2, 7, 1], merge);
    assert_eq!(b.query(1..4), Ok(Some(12)));
    assert_eq!(b.update(2, 5), Ok(()));
    assert_eq!(b.query(0..4), Ok(Some(17)));
    assert_eq!(b.query(2..2), Ok(None));
    assert_eq!(
        b.query(0..5),
        Err(iterative::SegmentTreeError::InvalidRange)
    );
    assert_eq!(
        b.update(4, 99),
        Err(iterative::SegmentTreeError::IndexOutOfBounds)
    );
    assert_eq!(b.query(0..4), Ok(Some(17)));
    assert!(
        recursive::SegmentTree::<i32, _>::from_vec(&[], merge)
            .query(0..0)
            .is_err()
    );
    assert!(
        iterative::SegmentTree::<i32, _>::from_vec(&[], merge)
            .query(0..0)
            .is_err()
    );
    let t = fenwick::FenwickTree::<i32>::with_capacity(4);
    assert_eq!(t.prefix_query(3).unwrap(), 0);

    let mut tree = veb::VebTree::new(64);
    assert!(tree.empty());
    for value in [5, 32, 2, 7, 4, 33, 42, 17, 7] {
        tree.insert(value);
    }
    assert!(tree.search(17));
    assert!(!tree.search(18));
    assert_eq!((tree.min(), tree.max()), (2, 42));
    assert_eq!(tree.pred(32), Some(17));
    assert_eq!(tree.succ(7), Some(17));
    assert_eq!(tree.iter().collect::<Vec<_>>(), [2, 4, 5, 7, 17, 32, 33, 42]);
}
'''

TREE_BLOOD = r'''
impl BaTrait_std_default_Default for i32 { fn default() -> i32 { 0 } }
struct Combine { bias: i32 }
impl BaTrait_BinaryFn<i32> for Combine {
    fn apply(callback: Self, left: i32, right: i32) -> i32 {
        left + right + callback.bias
    }
}
test "recursive segment tree" {
    let values: Vec<i32> = [4, -2, 7, 1, 8]
    let empty: Vec<i32> = []
    let e = data_structures__segment_tree_recursive__SegmentTree_T__F__from_vec<i32, Combine>(empty, move Combine { bias: 3 })
    assert (try data_structures__segment_tree_recursive__SegmentTree_T__F__query<i32, Combine>(e, move (0u64, 0u64))).is_err()
    let tree = data_structures__segment_tree_recursive__SegmentTree_T__F__from_vec<i32, Combine>(values, move Combine { bias: 3 })
    assert tree.nodes[1] == 30
    assert match (try data_structures__segment_tree_recursive__SegmentTree_T__F__query<i32, Combine>(tree, move (1u64,4u64))) { .Ok(v) => v == Option<i32>.Some(12), .Err(_) => false }
    assert (try data_structures__segment_tree_recursive__SegmentTree_T__F__update<i32, Combine>(mut tree, 2, move 5i32)).is_ok()
    assert tree.nodes[1] == 28
    assert match (try data_structures__segment_tree_recursive__SegmentTree_T__F__query<i32, Combine>(tree, move (0u64,5u64))) { .Ok(v) => v == Option<i32>.Some(28), .Err(_) => false }
    assert match (try data_structures__segment_tree_recursive__SegmentTree_T__F__query<i32, Combine>(tree, move (2u64,2u64))) { .Ok(v) => v == Option<i32>.None, .Err(_) => false }
    assert (try data_structures__segment_tree_recursive__SegmentTree_T__F__query<i32, Combine>(tree, move (0u64,6u64))).is_err()
    assert (try data_structures__segment_tree_recursive__SegmentTree_T__F__update<i32, Combine>(mut tree, 5, move 99i32)).is_err()
    assert tree.nodes[1] == 28
}
test "iterative segment tree" {
    let values: Vec<i32> = [4, -2, 7, 1]
    let empty: Vec<i32> = []
    let e = data_structures__segment_tree__SegmentTree_T__F__from_vec<i32, Combine>(empty, move Combine { bias: 3 })
    assert (try data_structures__segment_tree__SegmentTree_T__F__query<i32, Combine>(e, move (0u64, 0u64))).is_err()
    let tree = data_structures__segment_tree__SegmentTree_T__F__from_vec<i32, Combine>(values, move Combine { bias: 3 })
    assert match (try data_structures__segment_tree__SegmentTree_T__F__query<i32, Combine>(tree, move (1u64,4u64))) { .Ok(v) => v == Option<i32>.Some(12), .Err(_) => false }
    assert (try data_structures__segment_tree__SegmentTree_T__F__update<i32, Combine>(mut tree, 2, move 5i32)).is_ok()
    assert tree.nodes[1] == 17
    assert match (try data_structures__segment_tree__SegmentTree_T__F__query<i32, Combine>(tree, move (0u64,4u64))) { .Ok(v) => v == Option<i32>.Some(17), .Err(_) => false }
    assert match (try data_structures__segment_tree__SegmentTree_T__F__query<i32, Combine>(tree, move (2u64,2u64))) { .Ok(v) => v == Option<i32>.None, .Err(_) => false }
    assert (try data_structures__segment_tree__SegmentTree_T__F__query<i32, Combine>(tree, move (0u64,5u64))).is_err()
    assert (try data_structures__segment_tree__SegmentTree_T__F__update<i32, Combine>(mut tree, 4, move 99i32)).is_err()
    assert tree.nodes[1] == 17
}
test "copy repetition" {
    let t = data_structures__fenwick_tree__FenwickTree_T__with_capacity<i32>(4)
    assert t.data.len() == 5 && t.data[0] == 0 && t.data[4] == 0
}
test "recursive clusters and boxed summary" {
    let t = data_structures__veb_tree__VebTree_new(64)
    assert data_structures__veb_tree__VebTree_empty(t)
    let values: Vec<u32> = [5, 32, 2, 7, 4, 33, 42, 17, 7]
    for value in values {
        data_structures__veb_tree__VebTree_insert(mut t, value)
    }
    assert data_structures__veb_tree__VebTree_search(t, 17)
    assert !data_structures__veb_tree__VebTree_search(t, 18)
    assert data_structures__veb_tree__VebTree_min(t) == 2
    assert data_structures__veb_tree__VebTree_max(t) == 42
    assert data_structures__veb_tree__VebTree_pred(t, 32) == Option<u32>.Some(17)
    assert data_structures__veb_tree__VebTree_succ(t, 7) == Option<u32>.Some(17)
    let expected: Vec<u32> = [2, 4, 5, 7, 17, 32, 33, 42]
    let iter = data_structures__veb_tree__VebTree_iter(t)
    for v in expected {
        assert data_structures__veb_tree__VebTreeIter_____next(mut iter) == Option<u32>.Some(v)
    }
    assert data_structures__veb_tree__VebTreeIter_____next(mut iter) == Option<u32>.None
}
'''


class StoredCallback(TypedOwnershipTest):
    def test_stored_fn_and_clone_effects(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.run_oracle(root, SOURCE + ORACLE)
            src = root / "input.rs"
            src.write_text(SOURCE)
            todos = self.port(root, src, BLOOD)
            for name in ("join", "caller", "repeat", "repeated", "replace", "update"):
                self.assertIsNone(todos[name], name)
            for name in ("mutate", "captured"):
                self.assertIsNotNone(todos[name], name)

    @unittest.skipUnless(os.getenv("BA_ALGORITHMS_SOURCE"), "requires the pinned TheAlgorithms/Rust checkout")
    def test_full_segment_trees(self):
        source = self.algorithms_source()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.run_oracle(root, TREE_ORACLE.replace("ALGO_ROOT", source.as_posix()))
            self.port(root, source / "Cargo.toml", TREE_BLOOD, count=4)
