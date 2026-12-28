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
class TypedCustomIterators(unittest.TestCase):
    def test_local_iterator_loops_and_direct_impl_calls_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "custom.rs"
            source.write_text(r"""
#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64, pub tick: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10, tick: 0 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.tick += 1;
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 2;
            Some(self.value)
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
    fn count(mut self) -> usize {
        let mut count = 0;
        while self.next().is_some() { count += 1; }
        count
    }
}
pub fn consume_sum(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it { sum += x; }
    sum
}
pub fn control_flow(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it {
        if x == 14 { continue; }
        if x == 18 { break; }
        sum += x;
    }
    sum
}
pub fn early_return(it: Counter) -> u64 {
    for x in it {
        if x == 14 { return 99; }
    }
    7
}
pub fn copy_reuse(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it { sum += x; }
    sum + it.left as u64 + it.tick
}
pub fn fail_inside(it: Counter) -> Result<u64, &'static str> {
    for x in it {
        if x == 14 { return Err("hit"); }
    }
    Ok(5)
}
pub fn manual_next(it: Counter) -> u64 {
    let mut it = it;
    match it.next() {
        Some(x) => x + it.tick as u64,
        None => 0,
    }
}
pub fn direct_count(it: Counter) -> u64 { it.count() as u64 }
pub fn direct_size_hint(it: Counter) -> u64 {
    let (low, high) = it.size_hint();
    low as u64 + high.unwrap_or(1000) as u64
}
pub fn consume_sum_n(left: u64) -> u64 { consume_sum(Counter::new((left % 5) as usize)) }
pub fn control_flow_n(left: u64) -> u64 { control_flow(Counter::new((left % 5) as usize)) }
pub fn early_return_n(left: u64) -> u64 { early_return(Counter::new((left % 5) as usize)) }
pub fn copy_reuse_n(left: u64) -> u64 { copy_reuse(Counter::new((left % 5) as usize)) }
pub fn fail_inside_n(left: u64) -> u64 {
    match fail_inside(Counter::new((left % 5) as usize)) {
        Ok(value) => value,
        Err(_) => 77,
    }
}
pub fn manual_next_n(left: u64) -> u64 { manual_next(Counter::new((left % 5) as usize)) }
pub fn direct_count_n(left: u64) -> u64 { direct_count(Counter::new((left % 5) as usize)) }
pub fn direct_size_hint_n(left: u64) -> u64 { direct_size_hint(Counter::new((left % 5) as usize)) }

pub struct PairCounter { pub left: usize }
impl Iterator for PairCounter {
    type Item = (u64, u64);
    fn next(&mut self) -> Option<(u64, u64)> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            Some((self.left as u64 + 10, self.left as u64 + 20))
        }
    }
}
pub fn pair_loop_n(left: u64) -> u64 {
    let mut sum = 0;
    for (a, b) in (PairCounter { left: (left % 5) as usize }) { sum += a + b; }
    sum
}

pub struct Payload(pub u64);
pub struct PayloadCounter { pub left: usize }
impl Iterator for PayloadCounter {
    type Item = Payload;
    fn next(&mut self) -> Option<Payload> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            Some(Payload(self.left as u64 + 30))
        }
    }
}
pub fn payload_loop_n(left: u64) -> u64 {
    let mut sum = 0;
    for payload in (PayloadCounter { left: (left % 5) as usize }) { sum += payload.0; }
    sum
}

pub struct DefaultCounter { pub left: usize }
impl Iterator for DefaultCounter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 { None } else { self.left -= 1; Some(self.left as u64) }
    }
}
pub fn default_count_n(left: u64) -> u64 {
    DefaultCounter { left: (left % 5) as usize }.count() as u64
}
pub fn borrowed_loop_n(left: u64) -> u64 {
    let mut it = Counter::new((left % 5) as usize);
    let mut sum = 0;
    for x in &mut it { sum += x; }
    sum
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "40"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            positive = [
                "consume_sum_n",
                "control_flow_n",
                "early_return_n",
                "copy_reuse_n",
                "fail_inside_n",
                "manual_next_n",
                "direct_count_n",
                "default_count_n",
                "direct_size_hint_n",
                "pair_loop_n",
                "payload_loop_n",
            ]
            for name in positive:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertCountEqual(report["verified_symbols"], positive)
            self.assertEqual(report["verified_samples"], 40 * len(positive))
            self.assertTrue(functions["borrowed_loop_n"]["todo"])
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


    def test_iterator_sources_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sources.rs"
            source.write_text(r"""
use std::ops::{Deref, DerefMut};

pub struct Buffer<T> { pub data: Vec<T> }
impl<T> Deref for Buffer<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data }
}
impl<T> DerefMut for Buffer<T> {
    fn deref_mut(&mut self) -> &mut [T] { &mut self.data }
}
pub fn edit(xs: &mut Buffer<u32>) {
    for x in xs.iter_mut() { *x = x.wrapping_add(1); }
}
pub fn read(xs: &Buffer<u32>) -> u32 {
    let mut acc = 0u32;
    for &x in xs.iter() { acc = acc.wrapping_mul(33).wrapping_add(x); }
    acc
}
pub fn wrapped(n: u32) -> u32 {
    let mut xs = Buffer { data: vec![n; (n % 8) as usize] };
    edit(&mut xs);
    read(&xs)
}
pub fn change(xs: &mut [u32]) { xs[0] = xs[0].wrapping_add(xs.len() as u32); }
pub fn chunk(xs: &mut [u32], width: usize, limit: usize) {
    let mut calls = 0;
    for (i, part) in xs.chunks_mut({ calls += 1; width }).take({ calls *= 2; limit }).enumerate() {
        change(part);
        if i == 1 { continue; }
        part[part.len() - 1] = 9;
        if i == 2 && width == 1 { break; }
        if i == 3 { return; }
    }
    if !xs.is_empty() { xs[0] ^= calls; }
}
pub fn chunks(n: u32) -> u32 {
    let mut xs = vec![n; (n % 25) as usize];
    chunk(&mut xs, (n % 6 + 1) as usize, (n % 7) as usize);
    let mut acc = 0u32;
    for x in xs { acc = acc.wrapping_mul(31).wrapping_add(x); }
    acc
}
pub fn repeated(n: u32) -> u32 {
    let mut calls = 0u32;
    let mut acc = 0u32;
    for x in std::iter::repeat_n({ calls += 1; n }, { calls *= 2; (n % 6) as usize }) {
        acc = acc.wrapping_add(x);
    }
    acc ^ calls
}
pub fn repeated_infinite(n: u32) -> u32 {
    let mut calls = 0u32;
    let mut acc = 0u32;
    for x in std::iter::repeat({ calls += 1; n }).take({ calls *= 2; (n % 6) as usize }) {
        acc = acc.wrapping_add(x);
    }
    acc ^ calls
}
pub fn repeated_infinite_literal() -> u32 {
    std::iter::repeat(4u32).take(3).sum()
}
pub fn repeated_infinite_wide() -> u128 {
    std::iter::repeat(1u128).take(2).sum()
}
#[derive(Clone)]
pub struct RepeatOwned(pub u32);
pub fn repeated_infinite_owned(n: u32) -> u32 {
    let mut calls = 0u32;
    let mut acc = 0u32;
    for x in std::iter::repeat(RepeatOwned({ calls += 1; n })).take({ calls *= 2; (n % 6) as usize }) {
        acc = acc.wrapping_add(x.0);
    }
    acc ^ calls
}
pub fn repeated_n_owned(n: u32) -> u32 {
    let mut calls = 0u32;
    let mut acc = 0u32;
    for x in std::iter::repeat_n(RepeatOwned({ calls += 1; n }), { calls *= 2; (n % 6) as usize }) {
        acc = acc.wrapping_add(x.0);
    }
    acc ^ calls
}
pub struct OddClone(pub u32);
impl Clone for OddClone {
    fn clone(&self) -> OddClone { OddClone(self.0.wrapping_add(1)) }
}
pub fn repeated_infinite_odd_clone(value: OddClone) -> usize {
    std::iter::repeat(value).take(3).count()
}
#[derive(Clone)]
pub struct RepeatDrop(pub u32);
impl Drop for RepeatDrop {
    fn drop(&mut self) {}
}
pub fn repeated_infinite_drop(value: RepeatDrop) -> usize {
    std::iter::repeat(value).take(3).count()
}
pub fn repeated_infinite_cell(value: std::cell::Cell<u32>) -> usize {
    std::iter::repeat(value).take(3).count()
}
pub struct Repeat(pub u32);
pub fn repeat(value: u32) -> Repeat { Repeat(value) }
impl Repeat {
    pub fn take(self, count: usize) -> Vec<u32> { vec![self.0.wrapping_add(count as u32)] }
}
pub fn custom_repeat_take(n: u32) -> u32 {
    let mut calls = 0u32;
    let out: u32 = repeat({ calls += 1; n }).take({ calls *= 2; 3 }).into_iter().sum();
    out ^ calls
}
pub fn optional(n: u32) -> u32 {
    let mut item = if n % 2 == 0 { Some(n) } else { None };
    let mut xs = vec![7u32];
    xs.extend(item.take());
    xs.extend(item.take());
    let mut acc = 0u32;
    for x in xs { acc = acc.wrapping_mul(31).wrapping_add(x); }
    acc
}
pub fn prefix(n: u32) -> u32 {
    let data = [1u8, 1, 0, 1, 1];
    let mut calls = 0;
    let size = data.iter().take_while(|&&v| {
        calls += 1;
        assert!(calls <= 3);
        v == 1
    }).skip((n % 3) as usize).take((n % 5) as usize).count();
    calls * 10 + size as u32
}
pub fn interior(data: &[std::cell::Cell<u8>]) -> usize {
    data.iter().take_while(|v| { v.set(0); true }).count()
}
pub fn remaining(data: &[u8]) -> usize {
    let mut it = data.iter();
    it.by_ref().take_while(|&&v| v == 1).count();
    it.len()
}
pub fn offsets(n: u32) -> u32 {
    let mut acc = n;
    for (i, c) in "aé中𐍈z".char_indices() {
        if c == 'é' { continue; }
        acc = acc.wrapping_mul(31).wrapping_add(i as u32).wrapping_add(c as u32);
    }
    acc
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "40"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(
                report["verified_symbols"],
                ["wrapped", "chunks", "repeated", "repeated_infinite", "repeated_infinite_literal", "repeated_infinite_owned", "repeated_n_owned", "custom_repeat_take", "optional", "prefix", "offsets"],
            )
            self.assertEqual(report["verified_samples"], 440)
            functions = {item["name"]: item for item in report["functions"]}
            self.assertEqual(functions["interior"]["todo"], "take_while item")
            self.assertIn("borrowed slice cursor", functions["remaining"]["todo"])
            for name in ["repeated_infinite_wide", "repeated_infinite_odd_clone", "repeated_infinite_drop", "repeated_infinite_cell"]:
                self.assertTrue(functions[name]["todo"], name)

    def test_chunks_mut_zero_width_panics_before_take(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "zero.rs"
            source.write_text("""
pub fn zero_width() {
    let mut xs = [1u8, 2];
    for part in xs.chunks_mut(0).take(0) { part[0] = 3; }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], capture_output=True, check=True)
            (port / "panic_test.blood").write_text("""namespace baport
test "zero chunk width" { zero_width() }
""")
            blood = subprocess.run(
                ["blood", "test", "--engine", "vm"], cwd=port, capture_output=True, text=True
            )
            self.assertNotEqual(blood.returncode, 0)
            self.assertIn("failed=1", blood.stdout + blood.stderr)
            source.write_text(source.read_text() + "\nfn main() { zero_width(); }\n")
            binary = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", source, "-o", binary],
                check=True, capture_output=True,
            )
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertNotEqual(rust.returncode, 0)
            self.assertIn("panicked", rust.stderr)

    def test_generic_iterator_sources_and_rejected_views(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "generic.rs"
            source.write_text(r"""
use std::ops::{Deref, DerefMut};
pub struct Lazy<I: Iterator> { pub it: std::iter::Fuse<I>, pub buf: Vec<I::Item> }
impl<I: Iterator> Lazy<I> {
    pub fn fill(&mut self, n: usize) { self.buf.extend(self.it.by_ref().take(n)); }
}
pub fn sum<I: IntoIterator<Item = u32>>(source: I) -> u32 {
    let mut total = 0;
    for item in source {
        if item == 2 { continue; }
        total += item;
    }
    total
}

pub struct View { data: Vec<u32>, calls: u32 }
impl Deref for View {
    type Target = [u32];
    fn deref(&self) -> &[u32] { &self.data[1..] }
}
impl DerefMut for View {
    fn deref_mut(&mut self) -> &mut [u32] {
        self.calls += 1;
        &mut self.data
    }
}
pub fn subslice(v: &View) -> u32 { v.iter().copied().sum() }
pub fn side_effect(v: &mut View) { for x in v.iter_mut() { *x = 5; } }
pub fn rebound(xs: &mut [u32]) {
    for mut part in xs.chunks_mut(2) {
        part = &mut part[1..];
        part.fill(0);
    }
}
#[derive(Clone)]
pub struct NotCopy { pub data: Vec<u32> }
pub fn repeat_owned(value: NotCopy) -> usize { std::iter::repeat_n(value, 3).count() }
pub fn repeat_owned_sum(value: NotCopy) -> u32 {
    let mut acc = 0u32;
    for x in std::iter::repeat_n(value, 3) {
        acc = acc.wrapping_add(x.data[0]).wrapping_add(x.data.len() as u32);
    }
    acc
}
""")
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["subslice", "side_effect", "rebound"]:
                self.assertTrue(functions[name]["todo"], name)
            with (port / "port.blood").open("a") as out:
                out.write(r"""
struct Stream { index: u32 }
impl BaTrait_std_iter_Iterator<u32> for Stream {
    fn next(mut arg0: Self) -> Option<u32> {
        arg0.index += 1
        if arg0.index == 4 { .None } else { .Some(arg0.index) }
    }
}
struct Source { start: u32 }
impl BaTrait_std_iter_IntoIterator<u32, Stream> for Source {
    fn into_iter(move arg0: Self) -> Stream { Stream { index: arg0.start } }
    fn into_iter_next(mut arg0: Stream) -> Option<u32> {
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
}
test "generic into_iter and bounded Fuse reborrow" {
    assert sum<Stream, Source>(Source { start: 0 }) == 4
    assert sum<Stream, Source>(Source { start: 3 }) == 0
    let it: Ext_std__iter__Fuse<Stream> = Ext_std__iter__Fuse { iter: .Some(Stream { index: 0 }) }
    let state: Lazy<Stream, u32> = Lazy { it: it, buf: [] }
    Lazy_I__fill<u32, Stream>(mut state, 0)
    assert state.buf.len() == 0
    Lazy_I__fill<u32, Stream>(mut state, 2)
    assert state.buf.len() == 2
    assert state.buf[1] == 2
    Lazy_I__fill<u32, Stream>(mut state, 4)
    assert state.buf.len() == 3
    assert state.buf[2] == 3
    assert state.it.iter.is_none()
    Lazy_I__fill<u32, Stream>(mut state, 1)
    assert state.buf.len() == 3
    assert repeat_owned(NotCopy { data: [2, 3] }) == 3
    assert repeat_owned_sum(NotCopy { data: [2, 3] }) == 12
}
""")
            runtime = subprocess.run(
                ["blood", "test", "--engine", "vm"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
