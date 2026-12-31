"""Bounded collection and a consuming fold over a borrowed Skip<Fuse<I>>."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

PRELUDE = r'''
use std::collections::{VecDeque, vec_deque::IntoIter as VecDequeIntoIter};
pub trait Sequences: Iterator {
'''

SOURCE = r'''
}
impl<I: Iterator + ?Sized> Sequences for I {}

pub struct Cursor { pub at: usize, pub end: usize }
impl Iterator for Cursor {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        self.at += 1;
        if self.at == self.end + 1 || self.at > self.end + 2 { None } else { Some(self.at) }
    }
}

pub fn suffix(it: Cursor, n: usize) -> VecDequeIntoIter<usize> {
    it.tail(n)
}

pub fn bounded<I: Iterator>(it: I, skip: usize, limit: usize) -> usize {
    let mut cursor = it.fuse().skip(skip);
    let prefix: Vec<_> = cursor.by_ref().take(limit).collect();
    let initial = prefix.len();
    cursor.fold(initial, |acc, _item| acc + 100)
}

pub fn rest(it: Cursor, skip: usize, limit: usize) -> usize {
    bounded(it, skip, limit)
}

pub struct Override { pub n: usize }
impl Iterator for Override {
    type Item = usize;
    fn next(&mut self) -> Option<usize> { self.n += 1; None }
    fn nth(&mut self, _: usize) -> Option<usize> { panic!("custom nth") }
}
pub fn custom(it: Override) -> usize { bounded(it, 1, 2) }
pub fn indirect(it: Override) -> usize { custom(it) }

pub struct Marker { pub n: usize }
impl Iterator for Marker {
    type Item = usize;
    fn next(&mut self) -> Option<usize> { self.n += 1; None }
}
impl std::iter::FusedIterator for Marker {}
pub fn specialized(it: Marker) -> usize { bounded(it, 1, 2) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \"bounded cursors\" {{");
    for end in [0, 1, 4, 8, 11] {
        let input = format!("Cursor {{ at: 0u64, end: {end}u64 }}");
        for n in [0, 1, 2, 3, 5, 12] {
            let items = suffix(Cursor { at: 0, end }, n).collect::<Vec<_>>();
            println!("    {{");
            println!("        let items = suffix(move {input}, {n}u64)");
            println!("        assert items.len() == {}u64", items.len());
            for (i, v) in items.iter().enumerate() {
                println!("        assert items[{i}] == {v}u64");
            }
            println!("    }}");
        }
        for (skip, limit) in [(0, 0), (1, 0), (2, 1), (12, 0), (3, 9), (0, 7)] {
            let answer = rest(Cursor { at: 0, end }, skip, limit);
            println!("    assert rest(move {input}, {skip}u64, {limit}u64) == {answer}u64");
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup") and (ITERTOOLS / "src/lib.rs").is_file(),
    "requires Blood, rustup and an itertools checkout",
)
class SkipFuse(unittest.TestCase):
    def test_tail_and_bounded_fold(self):
        library = (ITERTOOLS / "src/lib.rs").read_text()
        start = library.index("    fn tail(self, n: usize)")
        method = library[start:library.index("\n    }", start) + 6]
        source = PRELUDE + method + SOURCE
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "reference.rs").write_text(source + ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition=2024", "reference.rs", "-o", "reference"],
                cwd=root, check=True,
            )
            expected = subprocess.check_output([root / "reference"], text=True)
            src = root / "bounded.rs"
            src.write_text(source)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", src, port],
                check=True, stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            reasons = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["tail", "suffix", "bounded", "rest"]:
                self.assertIsNone(reasons[name], reasons)
            self.assertEqual(reasons["custom"], "concrete trait witness")
            self.assertIn("custom", reasons["indirect"])
            self.assertEqual(reasons["specialized"], "concrete trait witness")
            (port / "bounded_test.blood").write_text(expected)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
