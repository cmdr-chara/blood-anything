import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


class SortPermutationTest(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        rust = Path(tmp.name) / "sorts.rs"
        rust.write_text(source)
        port = rust.parent / "port"
        subprocess.run([*CLI, rust, port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_generic_order_and_mutable_ranges(self):
        port, report = self.translate("""
pub fn stable<T: Ord>(a: &mut [T]) { a.sort(); }
pub fn caller<T: Ord>(a: &mut [T]) { stable(a); }
pub fn bytes(a: &mut [u8]) { caller(a); }
pub fn array<T: Ord>(a: &mut [T; 4]) { a.sort_unstable(); }
pub fn part<T: Ord>(a: &mut Vec<T>, log: &mut usize) {
    a[{ *log = *log * 10 + 1; 1 }..{ *log = *log * 10 + 2; 4 }].sort();
}
pub fn wide(a: &mut [i128]) { caller(a); }
pub fn reversed(a: &mut [std::cmp::Reverse<u8>]) { stable(a); }
""")
        todos = {f["rust"]: f["todo"] for f in report["functions"]}
        for name in ("stable", "caller", "bytes", "array", "part"):
            self.assertIsNone(todos[name], name)
        for name in ("wide", "reversed"):
            self.assertIn("unsupported ordering", todos[name])
        test = port / "ordered_test.blood"
        test.write_text("""namespace baport
test "generic slice and specialized callers" {
    let data: Vec<u8> = [5, 2, 2, 0, 255]
    stable<u8>(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    caller<u8>(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    stable__u8(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    caller__u8(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    bytes(mut data)
    assert data == [0u8, 2, 2, 5, 255]
}
test "mutable range and fixed array" {
    let v: Vec<i32> = [8, 4, -3, 2, 0]
    let log = 0u64
    part<i32>(mut v, mut log)
    assert log == 12u64
    assert v == [8i32, -3, 2, 4, 0]
    let a: [i32; 4] = [3, 0, -1, 0]
    array<i32>(mut a)
    assert a[0] == -1 && a[1] == 0 && a[2] == 0 && a[3] == 3
}
""")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port.parent / "check.db"],
            cwd=port, env=env, text=True,
        )
        self.assertEqual(json.loads(check)["diagnostics"], [])
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", port.parent / "test.db", test.name],
            cwd=port, env=env, text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn("picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native)

    def test_stable_order(self):
        port, report = self.translate("""
pub fn buckets<T>(v: &mut [T], hash: impl Fn(&T) -> i32) {
    let mut cap = 16u32;
    while v.len() as f64 > cap as f64 * 0.75 { cap *= 2; }
    v.sort_by_key(|x| {
        let h = hash(x) as u32;
        (h ^ (h >> 16)) & (cap - 1)
    });
}
pub fn equal<T>(v: &mut [T]) {
    v.sort_by(|_, _| std::cmp::Ordering::Equal);
}
pub fn spread(seed: i32, count: u32) -> i32 {
    let mut v = vec![];
    for i in 0..(count % 40) {
        v.push(seed.wrapping_add((i as i32).wrapping_mul(17)));
    }
    buckets(&mut v, |x| *x);
    let mut out = 0i32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn ties(seed: u32) -> u32 {
    let mut v = [seed, 1, 6, 3, 2, 7, 9, 0];
    v.sort_by_key(|x| if *x == 0 { None } else { Some(*x % 3) });
    v.sort_by(|a, b| (a % 2).cmp(&(b % 2)));
    let mut out = 0u32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn by_length(v: &mut Vec<String>) {
    v.sort_by(|a, b| a.len().cmp(&b.len()));
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["spread", "ties"])
        self.assertEqual(report["verified_samples"], 256)
        (port / "sort_test.blood").write_text("""namespace baport
test "stable collisions and generic equal comparison" {
    let v: Vec<i32> = [20, 3, 17, 1]
    buckets<i32>(mut v, { (x: i32) -> i32 => x })
    equal<i32>(mut v)
    assert v == [17, 1, 3, 20]
}
test "no key evaluation on empty or singleton slices" {
    let v: Vec<i32> = []
    buckets<i32>(mut v, { (x: i32) -> i32 => 1 / x })
    v.push(0)
    buckets<i32>(mut v, { (x: i32) -> i32 => 1 / x })
    assert v == [0]
}
test "stable non-Copy elements" {
    let words: Vec<str> = ["ccc", "b", "a", "", "dd"]
    by_length(mut words)
    assert words == ["", "b", "a", "dd", "ccc"]
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unstable_scalar_comparators(self):
        _, report = self.translate("""
pub fn sort_probe(seed: i32, count: u32) -> i32 {
    let mut v = Vec::new();
    for i in 0..count % 64 {
        v.push(seed.wrapping_add(i as i32) % 7);
    }
    if seed < 0 {
        v.sort_unstable_by(|a, b| b.cmp(a));
    } else {
        v.sort_unstable_by(|a, b| a.cmp(b));
    }
    let mut out = 0i32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn ties(v: &mut [(u32, u32)]) { v.sort_unstable_by(|a, b| a.0.cmp(&b.0)); }
pub fn same(v: &mut [u32]) { v.sort_unstable_by(|a, _b| a.cmp(a)); }
pub fn effects(v: &mut [u32], n: &mut u32) {
    v.sort_unstable_by(|a, b| { *n += 1; a.cmp(b) });
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["verified_symbols"], ["sort_probe"])
        self.assertEqual(report["verified_samples"], 128)
        self.assertEqual(
            {f["rust"]: f["todo"] for f in report["functions"] if f["todo"]},
            dict.fromkeys(["ties", "same", "effects"], "unstable sort comparator"),
        )

    def test_rejected_callbacks(self):
        _, report = self.translate("""
pub fn stateful_key(v: &mut [u32], n: &mut u32) {
    v.sort_by_key(|x| { *n += 1; *x });
}
pub fn stateful_cmp(v: &mut [u32], n: &mut u32) {
    v.sort_by(|a, b| { *n += 1; a.cmp(b) });
}
pub fn cell_key(v: &mut [u32], n: &std::cell::Cell<u32>) {
    v.sort_by_key(|x| { n.set(n.get() + 1); *x });
}
pub fn cell_cmp(v: &mut [u32], n: &std::cell::Cell<u32>) {
    v.sort_by(|a, b| { n.set(n.get() + 1); a.cmp(b) });
}
pub fn local_cell_key(v: &mut [u32]) -> u32 {
    let n = std::cell::Cell::new(0);
    v.sort_by_key(|x| { n.set(n.get() + 1); *x });
    n.get()
}
pub fn forwarded_key(v: &mut [u32], n: &std::cell::Cell<u32>) {
    let key = |x: &u32| { n.set(n.get() + 1); *x };
    v.sort_by_key(|x| key(x));
}
pub fn forwarded_cmp(v: &mut [u32], n: &std::cell::Cell<u32>) {
    let cmp = |a: &u32, b: &u32| { n.set(n.get() + 1); a.cmp(b) };
    v.sort_by(|a, b| cmp(a, b));
}
""")
        self.assertEqual({f["rust"]: f["todo"] for f in report["functions"]}, {
            "stateful_key": "sort key",
            "stateful_cmp": "sort comparator captures",
            "cell_key": "sort key",
            "cell_cmp": "sort comparator captures",
            "local_cell_key": "sort key",
            "forwarded_key": "sort key",
            "forwarded_cmp": "sort comparator captures",
        })
