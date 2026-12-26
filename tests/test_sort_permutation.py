import json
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
pub fn text_key(v: &mut [String]) { v.sort_by_key(|x| x.clone()); }
""")
        self.assertEqual({f["rust"]: f["todo"] for f in report["functions"]}, {
            "stateful_key": "sort key",
            "stateful_cmp": "sort comparator captures",
            "cell_key": "sort key",
            "cell_cmp": "sort comparator captures",
            "local_cell_key": "sort key",
            "forwarded_key": "sort key",
            "forwarded_cmp": "sort comparator captures",
            "text_key": "sort key",
        })
