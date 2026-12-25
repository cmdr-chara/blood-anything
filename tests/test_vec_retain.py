import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = """
pub fn remove(v: &mut Vec<u32>, id: u32) {
    v.retain(|&x| x != id);
}

pub struct Row { pub slot: u32, pub weights: Vec<u32> }
pub struct Table { pub rows: Vec<Row> }
pub fn prune(t: &mut Table, limit: u32) {
    t.rows.retain(|r| r.slot < limit && !r.weights.is_empty());
}

pub fn alternating<T: Copy>(v: &mut Vec<T>) {
    let mut keep = true;
    v.retain(|_| { keep = !keep; keep });
}

pub fn moving(v: &mut Vec<u32>, mut flag: bool) -> bool {
    v.retain(move |_| { flag = !flag; flag });
    flag
}

pub fn log_items(v: &mut Vec<u32>, log: &mut Vec<u32>) {
    v.retain(|x| { log.push(*x); *x % 2 == 0 });
}

pub fn probe(a: u32, b: u32, c: u32) -> u32 {
    let mut v = vec![a, b, c, b, a];
    let mut hash = 1u32;
    v.retain(|x| {
        hash = hash.wrapping_mul(31).wrapping_add(*x);
        hash & 1 == 0
    });
    remove(&mut v, c);
    for x in &v { hash = hash.wrapping_mul(13).wrapping_add(*x); }
    alternating(&mut v);
    hash.wrapping_add(v.len() as u32)
}
"""

BEHAVIOR = """namespace baport

test "visit each original item once and preserve survivor order" {
    let v: Vec<u32> = [3, 4, 1, 4, 2, 7]
    let log: Vec<u32> = []
    log_items(mut v, mut log)
    assert log.len() == 6
    assert log[0] == 3 && log[1] == 4 && log[2] == 1
    assert log[3] == 4 && log[4] == 2 && log[5] == 7
    assert v.len() == 3 && v[0] == 4 && v[1] == 4 && v[2] == 2
    remove(mut v, 9)
    assert v.len() == 3 && v[0] == 4 && v[1] == 4 && v[2] == 2
    remove(mut v, 4)
    remove(mut v, 2)
    log_items(mut v, mut log)
    assert v.is_empty() && log.len() == 6
}

test "generic predicate state persists across rejected elements" {
    let v: Vec<u32> = [3, 4, 5, 6, 7]
    alternating<u32>(mut v)
    assert v.len() == 2 && v[0] == 4 && v[1] == 6
    alternating__u32(mut v)
    assert v.len() == 1 && v[0] == 6
}

test "move captures a private copy once" {
    let v: Vec<u32> = [3, 4, 5]
    let original = moving(mut v, false)
    assert !original
    assert v.len() == 2 && v[0] == 3 && v[1] == 5
}

test "move owned rows into holes in a vector field" {
    let table = Table { rows: [
        Row { slot: 1, weights: [] },
        Row { slot: 3, weights: [7] },
        Row { slot: 9, weights: [2] },
        Row { slot: 2, weights: [5, 6] },
    ] }
    prune(mut table, 5)
    assert table.rows.len() == 2
    assert table.rows[0].slot == 3 && table.rows[0].weights[0] == 7
    assert table.rows[1].slot == 2 && table.rows[1].weights[1] == 6
}
"""

NEGATIVE = """
pub fn panics(v: &mut Vec<u32>) {
    v.retain(|&x| { assert!(x != 3); x != 0 });
}
pub fn fails(v: &mut Vec<u32>, maybe: Result<u32, u32>) {
    v.retain(|&x| x != maybe.unwrap());
}
pub fn divides(v: &mut Vec<u32>, d: u32) {
    v.retain(|&x| x % d == 0);
}
pub fn lookup(v: &mut Vec<u32>, ids: &[u32]) {
    v.retain(|&x| ids[x as usize] != 0);
}
pub fn overflow(v: &mut Vec<u32>) {
    v.retain(|&x| x + 1 > 5);
}
pub struct Shared { pub items: Vec<u32>, pub seen: Vec<u32> }
pub fn alias(s: &mut Shared) {
    s.items.retain(|x| { s.seen.push(*x); true });
}
pub fn views(v: &mut Vec<&u32>) {
    v.retain(|x| **x != 1);
}
pub fn mutable(v: &mut Vec<u32>) {
    v.retain_mut(|x| *x != 1);
}
pub fn deque(v: &mut std::collections::VecDeque<u32>) {
    v.retain(|x| *x != 1);
}
"""


class VecRetainTest(unittest.TestCase):
    def translate(self, code, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        source = Path(tmp.name) / "retain.rs"
        source.write_text(code)
        port = source.parent / "port"
        subprocess.run([*CLI, source, port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_order_and_effects(self):
        port, report = self.translate(SOURCE, "--verify", "--edges", "--count", "64")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 64)
        (port / "behavior.blood").write_text(BEHAVIOR)
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unsupported_predicates_and_receivers(self):
        _, report = self.translate(NEGATIVE)
        todos = {f["rust"]: f["todo"] for f in report["functions"]}
        for name in ("panics", "fails", "divides", "lookup", "overflow"):
            self.assertEqual(todos[name], "Vec::retain predicate")
        self.assertEqual(todos["alias"], "Vec::retain capture")
        self.assertEqual(todos["views"], "Vec::retain element")
        self.assertIn("retain_mut", todos["mutable"])
        self.assertIn("VecDeque", todos["deque"])


if __name__ == "__main__":
    unittest.main()
