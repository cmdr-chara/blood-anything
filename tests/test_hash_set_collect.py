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
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ENV = {**os.environ, "BLOOD_CC": "/usr/bin/clang-19"}


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class HashSetCollect(unittest.TestCase):
    def translate(self, text, root, verify=False):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        command = [*CLI, source, port]
        if verify:
            command += ["--verify", "--edges"]
        result = subprocess.run(command, capture_output=True, text=True, env=ENV)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((port / "translation.json").read_text()), port

    def test_set_collect_difference_and_deque_reverse_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, port = self.translate(r"""
use std::collections::{HashSet, VecDeque};

pub fn chars_set(xs: &[char]) -> usize {
    xs.iter().copied().collect::<HashSet<_>>().len()
}

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct Vertex(u32);
pub fn vertices_set(xs: &[u32]) -> u32 {
    let set: HashSet<Vertex> = xs.iter().map(|&x| Vertex(x)).collect();
    set.len() as u32 * 10 + set.contains(&Vertex(2)) as u32
}

pub fn pangramish(text: &str) -> bool {
    let alphabet: HashSet<char> = ('a'..='z').collect();
    let used: HashSet<char> = text.to_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    used == alphabet
}

pub fn missing_count(text: &str) -> usize {
    let alphabet: HashSet<char> = ('a'..='z').collect();
    let used: HashSet<char> = text.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    alphabet.difference(&used).cloned().collect::<HashSet<_>>().len()
}

pub fn captured_read(xs: &[char], needle: char) -> usize {
    xs.iter().copied().filter(|c| *c == needle).collect::<HashSet<_>>().len()
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EvenKey(u64);
impl PartialOrd for EvenKey {
    fn partial_cmp(&self, _other: &Self) -> Option<std::cmp::Ordering> {
        panic!("partial_cmp must not be used")
    }
}
impl Ord for EvenKey {
    fn cmp(&self, _other: &Self) -> std::cmp::Ordering {
        panic!("cmp must not be used")
    }
    fn min(self, _other: Self) -> Self { panic!("min must not be used") }
    fn max(self, _other: Self) -> Self { panic!("max must not be used") }
}
fn even_key(x: u64) -> EvenKey { EvenKey(x * 2) }

fn ordered_noncopy_keys(n: i32) -> i32 {
    let xs = [(n as u64) % 5, 1, 1, 2, 3];
    let set: HashSet<EvenKey> = xs.iter().copied().map(even_key).collect();
    (set.len() as i32) * 100
        + set.contains(&EvenKey(2)) as i32 * 10
        + set.contains(&EvenKey(6)) as i32
}

pub fn filtered_callback(xs: &[u64], threshold: u64) -> usize {
    xs.iter().copied()
        .filter(|x| *x >= threshold)
        .map(|x| EvenKey(x * 2))
        .collect::<HashSet<_>>()
        .len()
}

pub fn generic_set_map<T: Copy>(xs: &[T], f: fn(T) -> EvenKey) -> usize {
    xs.iter().copied().map(f).collect::<HashSet<_>>().len()
}

pub fn deque_reverse(xs: &[u32]) -> u32 {
    let deque: VecDeque<u32> = xs.iter().copied().collect();
    let mut total = 1u32;
    for x in deque.into_iter().rev() {
        total = total * 10 + x;
    }
    total
}

pub fn generic_deque<T: Copy>(xs: &[T]) -> VecDeque<T> {
    xs.iter().copied().collect()
}

pub fn difference_effect_probe(n: i32) -> i32 {
    let mut log = Vec::new();
    let left = ['a', 'b', 'c'];
    let right = ['b'];
    let missing = ({
        log.push(1u32);
        left.iter().copied().collect::<HashSet<_>>()
    })
        .difference(&({
            log.push(2u32);
            right.iter().copied().collect::<HashSet<_>>()
        }))
        .cloned()
        .collect::<HashSet<_>>()
        .len();
    let order = log.iter().fold(0u32, |acc, x| acc * 10 + *x);
    (missing as u32 * 100 + order + (n as u32 % 2)) as i32
}

pub fn set_probe(n: i32) -> i32 {
    let xs = ['a' as char, 'b', 'b', if n % 2 == 0 { 'c' } else { 'a' }];
    chars_set(&xs) as i32
}
pub fn vertex_probe(n: i32) -> i32 {
    let xs = [n as u32 % 3, 2, 2, 5];
    vertices_set(&xs) as i32
}
pub fn pangram_probe(n: i32) -> i32 {
    let text = if n % 2 == 0 { "The quick brown fox jumps over the lazy dog" } else { "not enough" };
    pangramish(text) as i32
}
pub fn missing_probe(n: i32) -> i32 {
    let text = if n % 2 == 0 { "abc" } else { "abcdefghijklmnopqrstuvwxyz" };
    missing_count(text) as i32
}
pub fn reverse_probe(n: i32) -> i32 {
    let xs = [n as u32 % 7, 2, 5];
    deque_reverse(&xs) as i32
}
pub fn empty_reverse_probe(n: i32) -> i32 {
    let xs: [u32; 0] = [];
    (deque_reverse(&xs) + (n as u32 % 2)) as i32
}
pub fn generic_probe(n: i32) -> i32 {
    let xs = [n as u64, 2, 2, 5];
    generic_deque(&xs).len() as i32
}

pub fn captured_probe(n: i32) -> i32 {
    let xs = ['a', 'b', 'b', 'c'];
    captured_read(&xs, if n % 2 == 0 { 'b' } else { 'z' }) as i32
}

pub fn ordered_key_probe(n: i32) -> i32 {
    ordered_noncopy_keys(n)
}
pub fn filter_fn_probe(n: i32) -> i32 {
    let xs = [(n as u64) % 5, 1, 2, 2, 4];
    filtered_callback(&xs, 2) as i32
}
pub fn generic_set_probe(n: i32) -> i32 {
    let xs = [(n as u64) % 5, 1, 1, 3];
    generic_set_map(&xs, even_key) as i32
}
""", Path(temporary), verify=True)
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(
                report["verified_symbols"],
                [
                    "set_probe", "vertex_probe", "pangram_probe", "missing_probe",
                    "reverse_probe", "empty_reverse_probe", "generic_probe", "captured_probe",
                    "ordered_key_probe", "filter_fn_probe", "generic_set_probe",
                    "difference_effect_probe",
                ],
            )
            self.assertGreaterEqual(report["verified_samples"], 200)
            test = port / "direct_test.blood"
            test.write_text(
                'fn double(x: u64) -> baport.EvenKey { baport.EvenKey { field0: x * 2u64 } }\n\n'
                'test "direct generic deque collect" {\n'
                '    let out: Vec<u64> = baport.generic_deque<u64>([1u64, 2u64, 2u64])\n'
                '    assert out.len() == 3u64\n'
                '    assert out[0u64] == 1u64\n'
                '    assert out[2u64] == 2u64\n'
                '}\n\n'
                'test "direct generic set collect callback" {\n'
                '    assert baport.generic_set_map<u64>([1u64, 1u64, 2u64, 3u64], double) == 3u64\n'
                '    assert baport.generic_set_map<u64>([], double) == 0u64\n'
                '}\n'
            )
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "direct-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=2 passed=2", native.stdout)

    def test_order_dependent_and_manual_hash_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, _ = self.translate(r"""
use std::collections::{HashMap, HashSet};

pub fn ordered_keys(m: &HashMap<u64, u64>) -> Vec<u64> {
    m.keys().copied().collect()
}

pub fn ordered_difference(a: &HashSet<char>, b: &HashSet<char>) -> Vec<char> {
    a.difference(b).copied().collect()
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub struct ManualHash(u32);
impl std::hash::Hash for ManualHash {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) { state.write_u32(self.0) }
}
pub fn manual(xs: &[u32]) -> usize {
    xs.iter().map(|&x| ManualHash(x)).collect::<HashSet<_>>().len()
}

use std::hash::{BuildHasherDefault, Hash, Hasher};
#[derive(Default)]
pub struct ConstHasher(u64);
impl Hasher for ConstHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes { self.0 = self.0.wrapping_add(b as u64) }
    }
}
pub fn custom_hasher(xs: &[u64]) -> usize {
    xs.iter().copied().collect::<HashSet<_, BuildHasherDefault<ConstHasher>>>().len()
}

#[derive(Copy, PartialEq, Eq, Hash)]
pub struct Sneaky(u32);
impl Clone for Sneaky {
    fn clone(&self) -> Self { Sneaky(99) }
}
pub fn manual_clone_copy(xs: &[Sneaky]) -> usize {
    xs.iter().cloned().collect::<HashSet<_>>().len()
}

pub fn external_key(xs: &[std::num::NonZeroU32]) -> usize {
    xs.iter().copied().collect::<HashSet<_>>().len()
}

pub fn nested_enumerate_leak(xs: &[char]) -> usize {
    let set: HashSet<char> = xs.iter().copied().collect();
    set.iter().enumerate().map(|(i, c)| (*c as u32) + i as u32).collect::<HashSet<_>>().len()
}

pub fn nested_impure_probe(xs: &[char]) -> usize {
    let set: HashSet<char> = xs.iter().copied().collect();
    set.iter().filter(|c| {
        let first_two: Vec<char> = set.iter().copied().take(2).collect();
        first_two.contains(c)
    }).copied().collect::<HashSet<_>>().len()
}

use std::cell::Cell;
#[derive(Clone, PartialEq, Eq)]
pub struct ConstantHash(u64);
impl Hash for ConstantHash {
    fn hash<H: Hasher>(&self, state: &mut H) { state.write_u64(1) }
}
pub fn same_hash_manual(xs: &[u64]) -> usize {
    xs.iter().copied().map(ConstantHash).collect::<HashSet<_>>().len()
}

pub struct NoCopyIn(u64);
fn no_copy_callback(x: NoCopyIn) -> u64 { x.0 }
pub fn noncopy_fn_input(xs: Vec<NoCopyIn>, f: fn(NoCopyIn) -> u64) -> usize {
    xs.into_iter().map(f).collect::<HashSet<_>>().len()
}

fn cell_callback(x: &Cell<u64>) -> u64 {
    x.set(x.get() + 1);
    x.get()
}
pub fn cell_fn_input(xs: &[Cell<u64>], f: fn(&Cell<u64>) -> u64) -> usize {
    xs.iter().map(f).collect::<HashSet<_>>().len()
}

pub fn difference_mutable_capture(xs: &[char]) -> usize {
    let set: HashSet<char> = xs.iter().copied().collect();
    let other: HashSet<char> = ['x'].into_iter().collect();
    let mut calls = 0usize;
    set.difference(&other)
        .filter(|c| { calls += 1; **c != 'z' })
        .copied()
        .collect::<HashSet<_>>()
        .len()
}

pub fn difference_panic_filter(xs: &[char]) -> usize {
    let set: HashSet<char> = xs.iter().copied().collect();
    let other: HashSet<char> = ['x'].into_iter().collect();
    set.difference(&other)
        .filter(|c| if **c == 'x' { panic!("observable") } else { true })
        .copied()
        .collect::<HashSet<_>>()
        .len()
}

pub fn difference_nested_panic_collect(xs: &[char]) -> usize {
    let set: HashSet<char> = xs.iter().copied().collect();
    let other: HashSet<char> = ['x'].into_iter().collect();
    set.difference(&other)
        .filter(|c| {
            let inner: HashSet<char> = set.iter()
                .filter(|d| if **d == 'x' { panic!("inner") } else { **d != **c })
                .copied()
                .collect();
            !inner.is_empty()
        })
        .copied()
        .collect::<HashSet<_>>()
        .len()
}
""", Path(temporary))
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["ordered_keys"]["todo"], "hash iteration order")
            self.assertEqual(functions["ordered_difference"]["todo"], "hash iteration order")
            self.assertEqual(functions["manual"]["todo"], "hash container key")
            self.assertIsNotNone(functions["custom_hasher"]["todo"])
            self.assertEqual(
                functions["manual_clone_copy"]["todo"],
                "clone of a type with a handwritten Clone impl",
            )
            self.assertEqual(functions["external_key"]["todo"], "hash container key")
            self.assertEqual(functions["nested_enumerate_leak"]["todo"], "hash iteration order")
            self.assertEqual(functions["nested_impure_probe"]["todo"], "hash iteration order")
            self.assertEqual(functions["same_hash_manual"]["todo"], "hash container key")
            self.assertEqual(functions["noncopy_fn_input"]["todo"], "iterator fn pointer callback")
            self.assertEqual(functions["cell_fn_input"]["todo"], "iterator fn pointer callback")
            self.assertEqual(functions["difference_mutable_capture"]["todo"], "hash iteration order")
            self.assertEqual(functions["difference_panic_filter"]["todo"], "hash iteration order")
            self.assertEqual(functions["difference_nested_panic_collect"]["todo"], "hash iteration order")
