import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTraitArgsIndexing(unittest.TestCase):
    def test_impl_trait_projection_default_some_and_overloaded_index_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "trait_args.rs"
            source.write_text(r"""
use std::ops::{Index, IndexMut};

pub struct Word(pub u64);
impl From<Word> for String {
    fn from(value: Word) -> Self {
        if value.0 == 0 { "zero".to_string() } else { "word".to_string() }
    }
}
fn anonymous_into(name: impl Into<String>, extra: u64) -> u64 {
    name.into().len() as u64 + extra
}
pub fn destructure_owned_n(input: u64) -> u64 {
    let (bytes, extra) = (vec![input as u8, 2], (input % 7) + 1);
    bytes.len() as u64 + extra
}

pub trait Total {
    fn total(self) -> u64;
}
impl Total for u64 {
    fn total(self) -> u64 { self + 1 }
}
pub struct Counter { pub left: u64 }
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            Some(self.left + 10)
        }
    }
}
fn projection_bound<I: Iterator>(mut iter: I) -> u64
where
    I::Item: Total,
{
    match iter.next() {
        Some(item) => item.total(),
        None => 0,
    }
}
pub fn option_default_n(input: u64) -> u64 {
    let value: Option<u64> = Default::default();
    value.unwrap_or(input % 11)
}

pub enum OwnedBytes { One(Vec<u8>), Empty }
fn owned_bytes(input: u64) -> OwnedBytes {
    OwnedBytes::One(vec![input as u8, 2])
}
pub fn match_owned_temporary_n(input: u64) -> u64 {
    match owned_bytes(input) {
        OwnedBytes::One(bytes) => bytes.len() as u64,
        OwnedBytes::Empty => 0,
    }
}

pub struct Lane { pub data: Vec<u64> }
impl Index<usize> for Lane {
    type Output = u64;
    fn index(&self, index: usize) -> &Self::Output {
        &self.data[index]
    }
}
impl IndexMut<usize> for Lane {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.data[index]
    }
}
fn lane_index(input: u64) -> usize {
    (input % 3) as usize
}
pub fn overloaded_index_n(input: u64) -> u64 {
    let mut lane = Lane { data: vec![input % 20, 10, 20] };
    lane[lane_index(input)] = lane[0] + 5;
    lane[lane_index(input)]
}

pub fn overloaded_index_order_n(input: u64) -> u64 {
    let mut lane = Lane { data: vec![input % 20, 10, 20] };
    let mut order = 0u64;
    lane[{
        order = order * 10 + 2;
        (lane_index(input) + (order % 2) as usize) % 3
    }] = {
        order = order * 10 + 1;
        lane[0] + 5
    };
    lane[lane_index(input)] + lane[(lane_index(input) + 1) % 3] * 100 + order
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "8"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            positive = [
                "destructure_owned_n",
                "option_default_n",
                "overloaded_index_n",
                "match_owned_temporary_n",
                "overloaded_index_order_n",
            ]
            for name in positive:
                self.assertIsNone(functions[name]["todo"], name)
            for generic in [
                "anonymous_into",
                "projection_bound",
                "Lane_index",
                "Lane_index_mut",
            ]:
                self.assertIsNone(functions[generic]["todo"], generic)
            self.assertCountEqual(report["verified_symbols"], positive)
            self.assertEqual(report["verified_samples"], 8 * len(positive))
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


if __name__ == "__main__":
    unittest.main()
