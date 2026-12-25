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
class TypedProjectionIterators(unittest.TestCase):
    def test_projection_operations_hidden_fields_and_clone_witnesses_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "projection.rs"
            source.write_text(r"""
#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 1;
            Some(self.value)
        }
    }
}

pub struct C<I: Iterator> { pub item: Option<I::Item>, pub iter: I }
impl<I, A> Iterator for C<I>
where
    I: Iterator<Item = A>,
    A: Clone,
{
    type Item = A;
    fn next(&mut self) -> Option<A> { self.iter.next() }
}
pub fn c_next_n(left: u64) -> u64 {
    let mut c = C { item: None, iter: Counter::new((left % 4) as usize) };
    match c.next() { Some(x) => x, None => 0 }
}

#[derive(Clone, Copy)]
pub struct OptionCounter { pub left: usize, pub value: u64 }
impl Iterator for OptionCounter {
    type Item = Option<u64>;
    fn next(&mut self) -> Option<Option<u64>> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 2;
            Some(Some(self.value))
        }
    }
}
pub struct WhileSome<I> { pub iter: I }
impl<I, A> Iterator for WhileSome<I>
where
    I: Iterator<Item = Option<A>>,
{
    type Item = A;
    fn next(&mut self) -> Option<Self::Item> {
        match self.iter.next() {
            None | Some(None) => None,
            Some(elt) => elt,
        }
    }
}
pub fn whilesome_sum_n(left: u64) -> u64 {
    let mut it = WhileSome { iter: OptionCounter { left: (left % 4) as usize, value: 20 } };
    let mut sum = 0;
    for _ in 0..3 {
        if let Some(x) = it.next() { sum += x; }
    }
    sum
}

pub struct LazyBuffer<I: Iterator> { pub saved: Option<I::Item>, pub iter: I }
pub fn lazy_new<I: Iterator>(iter: I) -> LazyBuffer<I> {
    LazyBuffer { saved: None, iter }
}
pub fn lazy_state_n(left: u64) -> u64 {
    let lazy = lazy_new(Counter::new((left % 4) as usize));
    lazy.iter.left as u64 + lazy.iter.value + u64::from(lazy.saved.is_some())
}

pub struct HeadTail<I: Iterator> { pub head: I::Item, pub tail: I }
impl<I> Clone for HeadTail<I>
where
    I: Clone + Iterator,
    I::Item: Clone,
{
    fn clone(&self) -> Self {
        Self { head: self.head.clone(), tail: self.tail.clone() }
    }
}

pub fn clone_pair<T: Clone>(value: T) -> (T, T) {
    (value.clone(), value)
}
pub fn clone_pair_n(left: u64) -> u64 {
    let (a, b) = clone_pair(left % 5);
    a + b
}

#[derive(Copy)]
pub struct IncClone { pub value: u64, pub cloned: u64 }
impl Clone for IncClone {
    fn clone(&self) -> Self { Self { value: self.value, cloned: self.cloned + 1 } }
}
pub fn clone_pair_inc_n(left: u64) -> u64 {
    let (a, b) = clone_pair(IncClone { value: left % 5, cloned: 0 });
    a.cloned * 100 + b.cloned + a.value
}

pub fn unary_tuple<I: Iterator>(mut iter: I) -> Option<(I::Item,)> {
    match iter.next() {
        Some(x) => Some((x,)),
        None => None,
    }
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            positive = [
                "c_next_n",
                "whilesome_sum_n",
                "lazy_state_n",
                "clone_pair_n",
                "clone_pair_inc_n",
            ]
            for name in positive:
                self.assertIsNone(functions[name]["todo"], name)
            for generic in [
                "C_I__next",
                "WhileSome_I__next",
                "lazy_new",
                "clone_pair",
                "IncClone_clone",
                "HeadTail_I__clone",
            ]:
                self.assertIsNone(functions[generic]["todo"], generic)
            self.assertCountEqual(report["verified_symbols"], positive)
            self.assertEqual(report["verified_samples"], 10 * len(positive))
            self.assertEqual(
                functions["unary_tuple"]["todo"],
                "unsupported type (<I as std::iter::Iterator>::Item,)",
            )
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


    def test_std_fuse_wraps_and_forwards_iterator_state_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fuse.rs"
            source.write_text(r"""
use std::iter::Fuse;

#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 1;
            Some(self.value)
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

pub struct FuseWrap<I: Iterator> { pub iter: Fuse<I> }
impl<I: Iterator> Iterator for FuseWrap<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
    fn size_hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub fn fuse_new<I: Iterator>(iter: I) -> FuseWrap<I> {
    FuseWrap { iter: iter.fuse() }
}

pub fn fuse_values_n(left: u64) -> u64 {
    let mut f = fuse_new(Counter::new((left % 3 + 1) as usize));
    let a = f.next().unwrap_or(0);
    let hint = f.size_hint().0 as u64;
    let b = f.next().unwrap_or(0);
    a * 100 + b * 10 + hint
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "FuseWrap_I__next",
                "FuseWrap_I__size_hint",
                "fuse_new",
                "fuse_values_n",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(report["verified_symbols"], ["fuse_values_n"])
            self.assertEqual(report["verified_samples"], 10)
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_user_std_clone_path_is_not_the_lang_clone_trait(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fake_clone.rs"
            source.write_text(r"""
pub mod std {
    pub mod clone {
        pub trait Clone {
            fn clone(&self) -> Self;
        }
    }
}

pub fn fake_clone<T: crate::std::clone::Clone>(x: T) -> T {
    x.clone()
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertEqual(functions["fake_clone"]["todo"], "reserved trait operation")
            self.assertNotIn("BaTrait_std_clone_Clone", (port / "port.blood").read_text())


if __name__ == "__main__":
    unittest.main()
