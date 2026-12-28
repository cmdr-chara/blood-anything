import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumVariantIndexedLoan(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "chained.rs"
        self.port = Path(tmp.name) / "port"

    def verify(self, source, samples=32):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], samples)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_chained_indexed_loan(self):
        todos = self.verify("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn arr_get_mut(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

fn replace(v: &mut Val, i: usize, with: u32) -> u32 {
    match arr_get_mut(v, i) {
        Some(x) => *x = Val::N(with),
        None => (),
    }
    match v {
        Val::Arr(items) => items.iter().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let pick = (x % 3) as usize;
    let mut v = Val::Arr(vec![Val::N(1), Val::N(2), Val::N(3)]);
    let first = replace(&mut v, pick, x % 17);
    // A second loan on the same map observes the writeback of the first.
    let second = replace(&mut v, (pick + 1) % 3, x % 7);
    // Out of bounds and wrong variant keep the owner untouched.
    let missed = match arr_get_mut(&mut v, 9) { Some(_) => 100, None => 7 };
    let mut scalar = Val::N(x % 5);
    let wrong = match arr_get_mut(&mut scalar, 0) { Some(_) => 100, None => 7 };
    first * 1000 + second * 100 + missed * 10 + wrong
}
""")
        self.assertIsNone(todos["arr_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_negative_index_not_param(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn shifted(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(i + 1),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    x
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertEqual(todos["shifted"], "mutable loan projection")

    def test_negative_nonrecursive_element(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<u32>), N(u32) }

pub fn elem_get_mut(v: &mut Val, i: usize) -> Option<&mut u32> {
    match v {
        Val::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    x
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNotNone(todos["elem_get_mut"])


if __name__ == "__main__":
    unittest.main()
