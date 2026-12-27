import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


SOURCE = r'''
use std::cmp::Ordering;

pub fn order<T: Ord>(values: &mut [T], i: usize, j: usize, ascending: bool) {
    let cmp: fn(&T, &T) -> Ordering = if ascending {
        |a, b| a.cmp(b)
    } else {
        |a, b| b.cmp(a)
    };
    if cmp(&values[i], &values[j]) == Ordering::Greater {
        values.swap(i, j);
    }
}
pub fn reverse(values: &mut [i32]) {
    order(values, 0, 1, false);
}
pub fn late_index<T>(xs: &[T], cmp: fn(&T, &T) -> Ordering, i: &mut usize) -> Ordering {
    cmp(&xs[0], &xs[{ *i += 1; *i }])
}

pub struct Buffer<T> {
    pub items: Vec<T>,
    pub cmp: fn(&T, &T) -> bool,
}
pub fn reorder<T>(b: &mut Buffer<T>, i: usize, j: usize) -> bool {
    if (b.cmp)(&b.items[i], &b.items[j]) {
        b.items.swap(i, j);
        return true;
    }
    false
}
pub fn caller(b: &mut Buffer<u32>) -> bool {
    reorder(b, 0, 1)
}
pub fn late<T>(b: &mut Buffer<T>, i: &mut usize) -> bool {
    (b.cmp)(
        &b.items[0],
        &b.items[{
            *i += 1;
            *i
        }],
    )
}
pub fn concrete(b: &Buffer<std::cell::Cell<u32>>) -> bool {
    (b.cmp)(&b.items[0], &b.items[1])
}
pub struct Track {
    pub value: u32,
}
impl Drop for Track {
    fn drop(&mut self) {
        println!("drop {}", self.value);
    }
}
pub fn nontrivial(b: &mut Buffer<Track>) -> bool {
    reorder(b, 0, 1)
}
'''

ORACLE = r'''
fn main() {
    let mut values = [1, 7];
    reverse(&mut values);
    assert_eq!(values, [7, 1]);
    order(&mut values, 0, 1, true);
    assert_eq!(values, [1, 7]);
    let mut strings = [String::from("z"), String::from("a")];
    order(&mut strings, 0, 1, true);
    assert_eq!(strings, ["a", "z"]);
    let mut i = 0;
    assert_eq!(late_index(&values, Ord::cmp, &mut i), Ordering::Less);
    assert_eq!(i, 1);
    let mut b = Buffer {
        items: vec![1, 4],
        cmp: |a, b| a < b,
    };
    assert!(reorder(&mut b, 0, 1));
    assert_eq!(b.items, [4, 1]);
    assert!(reorder(&mut b, 1, 0));
    assert!(caller(&mut b));
    assert!(!caller(&mut b));
    assert_eq!(b.items, [4, 1]);
    let mut words = Buffer {
        items: vec![String::from("a"), String::from("abc")],
        cmp: |a, b| a.len() < b.len(),
    };
    assert!(reorder(&mut words, 0, 1));
    assert!(!reorder(&mut words, 0, 0));
    assert_eq!(words.items, ["abc", "a"]);
    let mut trace = 0;
    assert!(!late(&mut b, &mut trace));
    assert_eq!(trace, 1);
    let mut tracked = Buffer {
        items: vec![Track { value: 1 }, Track { value: 4 }],
        cmp: |a, b| a.value < b.value,
    };
    assert!(nontrivial(&mut tracked));
    println!("end");
}
'''

BLOOD = '''
fn desc(a: u32, b: u32) -> bool { a < b }
fn shorter(a: str, b: str) -> bool { a.len() < b.len() }
test "generic borrowed input, specialization and caller" {
    let values: Vec<i32> = [1, 7]
    reverse(mut values)
    assert values == [7, 1]
    order__i32(mut values, 0, 1, true)
    assert values == [1, 7]
    let strings: Vec<str> = ["z", "a"]
    order<str>(mut strings, 0, 1, true)
    assert strings == ["a", "z"]
    let b = Buffer<u32> { items: [1, 4], cmp: desc }
    assert reorder<u32>(mut b, 0, 1)
    assert b.items[0] == 4 && b.items[1] == 1
    assert reorder__u32(mut b, 1, 0)
    assert caller(mut b)
    assert !caller(mut b)
    assert b.items[0] == 4 && b.items[1] == 1
    let words = Buffer<str> { items: ["a", "abc"], cmp: shorter }
    assert reorder<str>(mut words, 0, 1)
    assert !reorder<str>(mut words, 0, 0)
    assert words.items[0] == "abc" && words.items[1] == "a"
}
'''

HEAP_ORACLE = r'''
#[path = "ALGO_ROOT/src/data_structures/heap.rs"]
mod heap;
mod data_structures {
    pub use crate::heap::Heap;
}
#[path = "ALGO_ROOT/src/searching/kth_smallest_heap.rs"]
mod kth;
#[path = "ALGO_ROOT/src/sorting/heap_sort.rs"]
mod sort;
fn main() {
    use heap::Heap;
    let mut values = [5, -2, 5, 0, 8, 3];
    sort::heap_sort(&mut values, true);
    assert_eq!(values, [-2, 0, 3, 5, 5, 8]);
    sort::heap_sort(&mut values, false);
    assert_eq!(values, [8, 5, 5, 3, 0, -2]);
    sort::heap_sort::<i32>(&mut [], true);
    let mut words = [String::from("x"), String::from("b"), String::from("e")];
    sort::heap_sort(&mut words, true);
    assert_eq!(words, ["b", "e", "x"]);
    let mut h = Heap::from_vec_min(vec![7, 9, 4, 4, 12, 2]);
    h.add(1);
    for x in [1, 2, 4, 4, 7, 9, 12] {
        assert_eq!(h.pop(), Some(x))
    }
    assert_eq!(h.pop(), None);
    let mut m = Heap::from_vec_max(vec![8, 3, 4, 2]);
    assert_eq!(m.pop(), Some(8));
    m.add(12);
    assert_eq!(m.pop(), Some(12));
    assert_eq!(kth::kth_smallest_heap(&[8, 3, 4, 2], 3), Some(4));
    assert_eq!(kth::kth_smallest_heap(&[8, 3, 4, 2], 8), None);
}
'''

HEAP_BLOOD = '''
test "heap operations" {
    let data: Vec<i32> = [5, -2, 5, 0, 8, 3]
    heap_sort<i32>(mut data, true)
    assert data == [-2, 0, 3, 5, 5, 8]
    heap_sort<i32>(mut data, false)
    assert data == [8, 5, 5, 3, 0, -2]
    let empty: Vec<i32> = []
    heap_sort<i32>(mut empty, true)
    assert empty.is_empty()
    let words: Vec<str> = ["x", "b", "e"]
    heap_sort<str>(mut words, true)
    assert words == ["b", "e", "x"]
    let h = data_structures__heap__Heap_T__from_vec_min<i32>([7,9,4,4,12,2])
    data_structures__heap__Heap_T__add<i32>(mut h, 1)
    let expected: Vec<i32> = [1,2,4,4,7,9,12]
    for x in expected {
        assert data_structures__heap__Heap_T__pop<i32>(mut h) == Option<i32>.Some(x)
    }
    assert data_structures__heap__Heap_T__pop<i32>(mut h) == Option<i32>.None
    let m = data_structures__heap__Heap_T__from_vec_max<i32>([8,3,4,2])
    assert data_structures__heap__Heap_T__pop<i32>(mut m) == Option<i32>.Some(8)
    data_structures__heap__Heap_T__add<i32>(mut m, 12)
    assert data_structures__heap__Heap_T__pop<i32>(mut m) == Option<i32>.Some(12)
    let values: Vec<i32> = [8,3,4,2]
    assert kth_smallest_heap<i32>(values,3) == Option<i32>.Some(4)
    assert kth_smallest_heap<i32>(values,8) == Option<i32>.None
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BorrowedIndexCall(unittest.TestCase):
    def run_oracle(self, root, source):
        src = root / "oracle.rs"
        src.write_text(source)
        binary = root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", src, "-o", binary], check=True)
        return subprocess.check_output([binary], text=True)

    def port(self, root, source, assertions):
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
        with (port / "port.blood").open("a") as output:
            output.write(assertions)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors"], cwd=port, env=env, text=True,
        )
        self.assertTrue(json.loads(check)["ok"])
        tested = subprocess.check_output(
            ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env, text=True,
        )
        self.assertIn("executed=1 passed=1", tested)
        report = json.loads((port / "translation.json").read_text())
        return {v["name"]: v["todo"] for v in report["functions"]}

    def test_borrow_and_swap(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = self.run_oracle(root, SOURCE + ORACLE)
            self.assertEqual(output.splitlines(), ["end", "drop 4", "drop 1"])
            src = root / "input.rs"
            src.write_text(SOURCE)
            todos = self.port(root, src, BLOOD)
            for name in ("reorder", "caller", "order", "reverse"):
                self.assertIsNone(todos[name], name)
            for name in ("late", "concrete", "nontrivial", "late_index"):
                self.assertIsNotNone(todos[name], name)

    @unittest.skipUnless(os.getenv("BA_ALGORITHMS_SOURCE"), "requires the pinned TheAlgorithms/Rust checkout")
    def test_full_heap(self):
        source = Path(os.environ["BA_ALGORITHMS_SOURCE"]).resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pin)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.run_oracle(root, HEAP_ORACLE.replace("ALGO_ROOT", source.as_posix()))
            self.port(root, source / "Cargo.toml", HEAP_BLOOD)
