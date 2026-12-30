import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
ORDERING_SOURCE = r'''
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub fn reverse_probe(n: i32) -> i64 {
    let mut heap: BinaryHeap<(Reverse<i64>, u64, u64)> = BinaryHeap::new();
    let mut calls = 0i64;
    let a = (n % 7) as i64;
    heap.push((Reverse({ calls += 1; a }), 2, 0));
    heap.push((Reverse({ calls += 1; -a }), 1, 1));
    heap.push((Reverse({ calls += 1; a }), 0, 2));
    heap.push((Reverse({ calls += 1; 3 }), 1, 0));
    let mut out = calls;
    while let Some((Reverse(v), x, y)) = heap.pop() {
        out = out * 1000 + v * 100 + (x * 10 + y) as i64;
    }
    out
}

pub fn nested_reverse_probe(n: i32) -> i64 {
    let mut heap: BinaryHeap<Reverse<Reverse<(i64, u8)>>> = BinaryHeap::new();
    let a = (n % 5) as i64;
    heap.push(Reverse(Reverse((a, 2))));
    heap.push(Reverse(Reverse((-a, 1))));
    heap.push(Reverse(Reverse((a, 1))));
    let mut out = 0i64;
    while let Some(Reverse(Reverse((v, tag)))) = heap.pop() {
        out = out * 100 + v * 10 + tag as i64;
    }
    out
}

pub fn plain_tuple_probe(n: i32) -> i64 {
    let mut heap: BinaryHeap<(u8, bool, char)> = BinaryHeap::new();
    let a = (n % 4) as u8;
    heap.push((a, false, 'b'));
    heap.push((a, true, 'a'));
    heap.push((a.wrapping_add(1), false, 'a'));
    let mut out = 0i64;
    while let Some((x, y, z)) = heap.pop() {
        out = out * 1000 + x as i64 * 100 + y as i64 * 10 + z as i64 % 10;
    }
    out
}


pub fn unary_tuple_probe(n: i32) -> i64 {
    let mut heap: BinaryHeap<(Reverse<u8>,)> = BinaryHeap::new();
    heap.push((Reverse((n % 5) as u8),));
    heap.push((Reverse(2),));
    heap.push((Reverse(7),));
    let mut out = 0i64;
    while let Some((Reverse(v),)) = heap.pop() {
        out = out * 10 + v as i64;
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub u64);
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn custom_order_probe(n: i32) -> i64 {
    let mut heap: BinaryHeap<Reverse<Key>> = BinaryHeap::new();
    heap.push(Reverse(Key((n % 4) as u64)));
    if let Some(Reverse(Key(v))) = heap.pop() { v as i64 } else { -1 }
}
'''

GENERIC_SOURCE = r'''
use std::collections::BinaryHeap;

pub fn drain_generic<V: Ord + Copy>(values: Vec<V>) -> Vec<V> {
    let mut heap = BinaryHeap::new();
    for value in values { heap.push(value); }
    let mut out = Vec::new();
    while let Some(value) = heap.pop() { out.push(value); }
    out
}
pub fn drain_u8(values: Vec<u8>) -> Vec<u8> { drain_generic(values) }
'''

REF_SOURCE = r'''
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub fn drain_refs_generic<V: Ord + Copy>(a: &V, b: &V, c: &V) -> Vec<(u8, V, u8)> {
    let mut heap = BinaryHeap::new();
    heap.push(Reverse((7u8, b, 1u8)));
    heap.push(Reverse((7u8, a, 2u8)));
    heap.push(Reverse((6u8, c, 3u8)));
    let mut out = Vec::new();
    while let Some(Reverse((cost, vertex, tag))) = heap.pop() {
        out.push((cost, *vertex, tag));
    }
    out
}

pub fn drain_refs_u8(a: &u8, b: &u8, c: &u8) -> Vec<(u8, u8, u8)> {
    drain_refs_generic(a, b, c)
}

pub fn noncopy_refs<V: Ord>(a: &V, b: &V) -> u8 {
    let mut heap = BinaryHeap::new();
    heap.push(Reverse((a, 1u8)));
    heap.push(Reverse((b, 2u8)));
    let mut out = 0;
    while let Some(Reverse((_, tag))) = heap.pop() { out += tag; }
    out
}
'''

FROM_SOURCE = r'''
use std::collections::BinaryHeap;

pub fn drain_from(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::from(values);
    let mut out = Vec::new();
    while let Some(value) = heap.pop() { out.push(value); }
    out
}
pub fn drain_from_generic<V: Ord + Copy>(values: Vec<V>) -> Vec<V> {
    let mut heap = BinaryHeap::from(values);
    let mut out = Vec::new();
    while let Some(value) = heap.pop() { out.push(value); }
    out
}
pub fn drain_from_u8(values: Vec<u8>) -> Vec<u8> { drain_from_generic(values) }
pub fn interleaved_from(values: Vec<u8>, extra: u8) -> Vec<u8> {
    let mut heap = BinaryHeap::from(values);
    heap.push(extra);
    let mut out = Vec::new();
    if let Some(first) = heap.pop() { out.push(first); }
    heap.push(0);
    while let Some(value) = heap.pop() { out.push(value); }
    out
}
pub fn array_from() -> u8 {
    let mut heap = BinaryHeap::from([3u8, 1, 4]);
    heap.pop().unwrap()
}
'''

REAL_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/greedy/smallest_range.rs")) + r''']
mod smallest_range;
pub use smallest_range::smallest_range;
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StructuralHeap(unittest.TestCase):
    def translate(self, source, target, *extra):
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def test_reverse_tuple_ordering_and_custom_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "heap.rs"
            fixture.write_text(ORDERING_SOURCE)
            port = root / "heap-port"
            self.translate(fixture, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                report["verified_symbols"],
                ["reverse_probe", "nested_reverse_probe", "plain_tuple_probe", "unary_tuple_probe"],
            )
            self.assertEqual(report["verified_samples"], 128)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["reverse_probe"]["todo"])
            self.assertIsNone(functions["nested_reverse_probe"]["todo"])
            self.assertIsNone(functions["plain_tuple_probe"]["todo"])
            self.assertIsNone(functions["unary_tuple_probe"]["todo"])
            self.assertIn("BinaryHeap", functions["custom_order_probe"]["todo"])


    def test_generic_heap_direct_specialization_and_custom_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "heap_generic.rs"
            fixture.write_text(GENERIC_SOURCE)
            port = root / "heap-generic-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["drain_generic"]["todo"])
            self.assertIsNone(functions["drain_u8"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(GENERIC_SOURCE + r'''
fn main() {
    println!("{:?}", drain_generic::<u8>(vec![3, 1, 4, 1, 5, 9, 2, 6, 5]));
    println!("{:?}", drain_u8(vec![7, 7, 0, 2]));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                ["[9, 6, 5, 5, 4, 3, 2, 1, 1]", "[7, 7, 2, 0]"],
            )
            self.native(
                port,
                "generic_heap_test.blood",
                '''test "generic heap" {
    assert baport.drain_generic<u8>([3u8, 1u8, 4u8, 1u8, 5u8, 9u8, 2u8, 6u8, 5u8]) == [9u8, 6u8, 5u8, 5u8, 4u8, 3u8, 2u8, 1u8, 1u8]
    assert baport.drain_generic__u8([7u8, 7u8, 0u8, 2u8]) == [7u8, 7u8, 2u8, 0u8]
    assert baport.drain_u8([7u8, 7u8, 0u8, 2u8]) == [7u8, 7u8, 2u8, 0u8]
}
''',
            )



    def test_referenced_heap_elements_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "heap_refs.rs"
            fixture.write_text(REF_SOURCE)
            port = root / "heap-refs-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["drain_refs_generic"]["todo"])
            self.assertIsNone(functions["drain_refs_u8"]["todo"])
            self.assertIn("borrowed generic argument", functions["noncopy_refs"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(REF_SOURCE + r'''
fn main() {
    println!("{:?}", drain_refs_generic::<u8>(&1, &2, &3));
    println!("{:?}", drain_refs_u8(&1, &2, &3));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "[(6, 3, 3), (7, 1, 2), (7, 2, 1)]",
                    "[(6, 3, 3), (7, 1, 2), (7, 2, 1)]",
                ],
            )
            self.native(
                port,
                "heap_refs_test.blood",
                '''test "referenced heap elements" {
    assert baport.drain_refs_generic<u8>(1u8, 2u8, 3u8) == [(6u8, 3u8, 3u8), (7u8, 1u8, 2u8), (7u8, 2u8, 1u8)]
    assert baport.drain_refs_generic__u8(1u8, 2u8, 3u8) == [(6u8, 3u8, 3u8), (7u8, 1u8, 2u8), (7u8, 2u8, 1u8)]
    assert baport.drain_refs_u8(1u8, 2u8, 3u8) == [(6u8, 3u8, 3u8), (7u8, 1u8, 2u8), (7u8, 2u8, 1u8)]
}
''',
            )

    def test_heap_from_vec_direct_generic_and_negative_array(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "heap_from.rs"
            fixture.write_text(FROM_SOURCE)
            port = root / "heap-from-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["drain_from"]["todo"])
            self.assertIsNone(functions["drain_from_generic"]["todo"])
            self.assertIsNone(functions["drain_from_u8"]["todo"])
            self.assertIsNone(functions["interleaved_from"]["todo"])
            self.assertIn("heap source", functions["array_from"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(FROM_SOURCE + r'''
fn main() {
    println!("{:?}", drain_from(vec![3, 1, 4, 1, 5, 9, 2, 6, 5]));
    println!("{:?}", drain_from(Vec::<u8>::new()));
    println!("{:?}", drain_from_generic::<u8>(vec![7, 7, 0, 2]));
    println!("{:?}", interleaved_from(vec![3, 1, 4, 1, 5], 2));
    println!("{:?}", interleaved_from(vec![3, 1, 4, 1, 5], 9));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "[9, 6, 5, 5, 4, 3, 2, 1, 1]",
                    "[]",
                    "[7, 7, 2, 0]",
                    "[5, 4, 3, 2, 1, 1, 0]",
                    "[9, 5, 4, 3, 1, 1, 0]",
                ],
            )
            self.native(
                port,
                "heap_from_test.blood",
                '''test "heap from vec" {
    assert baport.drain_from([3u8, 1u8, 4u8, 1u8, 5u8, 9u8, 2u8, 6u8, 5u8]) == [9u8, 6u8, 5u8, 5u8, 4u8, 3u8, 2u8, 1u8, 1u8]
    assert baport.drain_from([]) == []
    assert baport.drain_from_generic<u8>([7u8, 7u8, 0u8, 2u8]) == [7u8, 7u8, 2u8, 0u8]
    assert baport.drain_from_generic__u8([7u8, 7u8, 0u8, 2u8]) == [7u8, 7u8, 2u8, 0u8]
    assert baport.drain_from_u8([7u8, 7u8, 0u8, 2u8]) == [7u8, 7u8, 2u8, 0u8]
    assert baport.interleaved_from([3u8, 1u8, 4u8, 1u8, 5u8], 2u8) == [5u8, 4u8, 3u8, 2u8, 1u8, 1u8, 0u8]
    assert baport.interleaved_from([3u8, 1u8, 4u8, 1u8, 5u8], 9u8) == [9u8, 5u8, 4u8, 3u8, 1u8, 1u8, 0u8]
}
''',
            )

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
    def test_real_smallest_range_oracle_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(REAL_SOURCE)
            port = root / "range-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["smallest_range::smallest_range"]["todo"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "range-check.db"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_SOURCE + r'''
fn main() {
    let cases: Vec<Vec<Vec<i64>>> = vec![
        vec![vec![4, 10, 15, 24, 26], vec![0, 9, 12, 20], vec![5, 18, 22, 30]],
        vec![vec![1, 2, 3], vec![1, 2, 3], vec![1, 2, 3]],
        vec![vec![-3, -2, -1], vec![0, 0, 0], vec![1, 2, 3]],
        vec![vec![1, 2, 3], vec![4, 5, 6], vec![7, 8, 9]],
        vec![vec![0, 0, 0], vec![0, 0, 0], vec![0, 0, 0]],
        vec![vec![], vec![], vec![]],
        vec![vec![5], vec![3], vec![9]],
        vec![vec![1, 2, 3]],
        vec![vec![1, 2], vec![], vec![3, 4]],
    ];
    for case in cases {
        let refs: Vec<&[i64]> = case.iter().map(|x| x.as_slice()).collect();
        println!("{:?}", smallest_range(&refs));
    }
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "Some([20, 24])",
                    "Some([1, 1])",
                    "Some([-1, 1])",
                    "Some([3, 7])",
                    "Some([0, 0])",
                    "None",
                    "Some([3, 9])",
                    "Some([1, 1])",
                    "None",
                ],
            )
            self.native(
                port,
                "smallest_range_test.blood",
                '''test "real smallest_range cases" {
    assert baport.smallest_range([[4, 10, 15, 24, 26], [0, 9, 12, 20], [5, 18, 22, 30]]) == Option<[i64; 2]>.Some([20, 24])
    assert baport.smallest_range([[1, 2, 3], [1, 2, 3], [1, 2, 3]]) == Option<[i64; 2]>.Some([1, 1])
    assert baport.smallest_range([[-3, -2, -1], [0, 0, 0], [1, 2, 3]]) == Option<[i64; 2]>.Some([-1, 1])
    assert baport.smallest_range([[1, 2, 3], [4, 5, 6], [7, 8, 9]]) == Option<[i64; 2]>.Some([3, 7])
    assert baport.smallest_range([[0, 0, 0], [0, 0, 0], [0, 0, 0]]) == Option<[i64; 2]>.Some([0, 0])
    assert baport.smallest_range([[], [], []]) == Option<[i64; 2]>.None
    assert baport.smallest_range([[5], [3], [9]]) == Option<[i64; 2]>.Some([3, 9])
    assert baport.smallest_range([[1, 2, 3]]) == Option<[i64; 2]>.Some([1, 1])
    assert baport.smallest_range([[1, 2], [], [3, 4]]) == Option<[i64; 2]>.None
}
''',
            )


if __name__ == "__main__":
    unittest.main()
