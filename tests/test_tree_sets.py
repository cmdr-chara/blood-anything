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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TreeSets(unittest.TestCase):
    def test_sorted_set_edits_and_owned_cursor(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sets.rs"
            source.write_text(r"""
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;

mod rand {
    use std::ops::Range;
    pub trait RngExt {
        fn random_range(&mut self, range: Range<usize>) -> usize;
    }
}

pub fn mexish(a: u64, b: u64, c: u64) -> u64 {
    let mut set = BTreeSet::new();
    set.insert(a);
    set.insert(b);
    set.insert(c);
    let mut candidate = 0u64;
    while set.remove(&candidate) {
        candidate += 1;
    }
    candidate
}

pub fn edits(a: u64, b: u64) -> u64 {
    let mut set = BTreeSet::new();
    let mut score = 0u64;
    if set.insert(a) { score += 1; }
    if set.insert(b) { score += 2; }
    if set.insert(a) { score += 4; }
    score += set.len() as u64 * 8;
    if set.remove(&b) { score += 16; }
    if set.remove(&b) { score += 32; }
    if set.is_empty() { score += 64; }
    set.clear();
    score + set.len() as u64
}

pub fn first_after_insert(a: u64, b: u64, c: u64) -> u64 {
    let mut set = BTreeSet::new();
    set.insert(b);
    set.insert(c);
    set.insert(a);
    set.into_iter().next().unwrap()
}

pub fn last_after_insert(a: u64, b: u64, c: u64) -> u64 {
    let mut set = BTreeSet::new();
    set.insert(b);
    set.insert(c);
    set.insert(a);
    set.into_iter().next_back().unwrap()
}

// Tournament::select and its immediate trait context copied from
// TheAlgorithms/Rust general::genetic, with a deterministic local RngExt
// implementation so rustc can oracle the same body.
pub trait Chromosome<Rng: rand::RngExt, Eval> {
    fn mutate(&mut self, rng: &mut Rng);
    fn crossover(&self, other: &Self, rng: &mut Rng) -> Self;
    fn fitness(&self) -> Eval;
}

pub trait SelectionStrategy<Rng: rand::RngExt> {
    fn new(rng: Rng) -> Self;
    fn select<'a, Eval: Into<f64>, C: Chromosome<Rng, Eval>>(
        &mut self,
        population: &'a [C],
    ) -> (&'a C, &'a C);
}

#[allow(dead_code)]
pub struct Tournament<const K: usize, Rng: rand::RngExt> {
    rng: Rng,
}
impl<const K: usize, Rng: rand::RngExt> SelectionStrategy<Rng> for Tournament<K, Rng> {
    fn new(rng: Rng) -> Self {
        Self { rng }
    }

    fn select<'a, Eval, C: Chromosome<Rng, Eval>>(
        &mut self,
        population: &'a [C],
    ) -> (&'a C, &'a C) {
        if K < 2 {
            panic!("K must be > 2");
        }
        let mut picked_indices = BTreeSet::new();
        while picked_indices.len() < K {
            picked_indices.insert(self.rng.random_range(0..population.len()));
        }
        let mut iter = picked_indices.into_iter();
        (
            &population[iter.next().unwrap()],
            &population[iter.next().unwrap()],
        )
    }
}

#[derive(Copy, Clone)]
pub struct ScriptRng {
    next: usize,
}
impl rand::RngExt for ScriptRng {
    fn random_range(&mut self, range: Range<usize>) -> usize {
        let width = range.end - range.start;
        let value = range.start + self.next % width;
        self.next = (self.next * 3 + 1) % 251;
        value
    }
}

#[derive(Copy, Clone)]
pub struct TestChromosome(pub usize);
impl Chromosome<ScriptRng, u32> for TestChromosome {
    fn mutate(&mut self, _rng: &mut ScriptRng) {}
    fn crossover(&self, _other: &Self, _rng: &mut ScriptRng) -> Self {
        TestChromosome(self.0)
    }
    fn fitness(&self) -> u32 {
        self.0 as u32
    }
}

pub fn tournament_probe(n: u64) -> u64 {
    let population = [
        TestChromosome(0), TestChromosome(1), TestChromosome(2),
        TestChromosome(3), TestChromosome(4),
    ];
    let mut tournament = Tournament::<3, ScriptRng> { rng: ScriptRng { next: (n as usize) % 251 } };
    let (first, second) = tournament.select(&population);
    first.0 as u64 * 10 + second.0 as u64
}

// Exact body copied from TheAlgorithms/Rust general::mex.
pub fn mex_using_set(arr: &[i64]) -> i64 {
    let mut s: BTreeSet<i64> = BTreeSet::new();
    for i in 0..=arr.len() {
        s.insert(i as i64);
    }
    for x in arr {
        s.remove(x);
    }
    if let Some(x) = s.into_iter().next() {
        x
    } else {
        panic!("Some unknown error in mex_using_set")
    }
}

pub fn mex_real(a: i64, b: i64, c: i64) -> i64 {
    mex_using_set(&[a, b, c])
}

pub fn contains_generic<T: Copy + Ord>(a: T, b: T, needle: T) -> bool {
    let mut set = BTreeSet::new();
    set.insert(b);
    set.insert(a);
    set.contains(&needle)
}

pub fn contains_generic_u64(a: u64, b: u64, needle: u64) -> bool {
    contains_generic(a, b, needle)
}

pub fn contains_effect(a: u64, needle: u64, log: &mut u64) -> bool {
    let mut set = BTreeSet::new();
    set.insert(a);
    set.contains(&{ *log = *log * 10 + needle; needle })
}

pub fn generic_first<T: Copy + Ord>(a: T, b: T, c: T) -> T {
    let mut set = BTreeSet::new();
    set.insert(b);
    set.insert(c);
    set.insert(a);
    set.into_iter().next().unwrap()
}

pub fn generic_first_u64(a: u64, b: u64, c: u64) -> u64 {
    generic_first(a, b, c)
}

pub fn generic_first_wide(a: u128, b: u128, c: u128) -> u128 {
    generic_first(a, b, c)
}

pub fn generic_first_signed_wide(a: i128, b: i128, c: i128) -> i128 {
    generic_first(a, b, c)
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd)]
pub struct ReverseKey(pub u64);
impl Ord for ReverseKey {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.cmp(&self.0)
    }
}

pub fn reversed_first(a: u64, b: u64, c: u64) -> u64 {
    let mut set = BTreeSet::new();
    set.insert(ReverseKey(b));
    set.insert(ReverseKey(c));
    set.insert(ReverseKey(a));
    set.into_iter().next().unwrap().0
}

pub fn tuple_first(a: u64, b: u64) -> (u64, u64) {
    let mut set = BTreeSet::new();
    set.insert((b, a));
    set.insert((a, b));
    set.into_iter().next().unwrap()
}

pub fn pop_generic<T: Copy + Ord>(a: T, b: T, c: T) -> (Vec<T>, u8) {
    let mut set = BTreeSet::new();
    set.insert(a);
    set.insert(c);
    set.insert(b);
    let mut out = Vec::new();
    let mut count = 0u8;
    while let Some(item) = set.pop_first() {
        out.push(item);
        count += 1;
    }
    (out, count)
}

pub fn pop_generic_u64(a: u64, b: u64, c: u64) -> (Vec<u64>, u8) {
    pop_generic(a, b, c)
}

pub fn pop_pairs<T: Copy + Ord>(small: T, large: T) -> (Vec<(T, T)>, u8) {
    let mut set = BTreeSet::new();
    set.insert((large, small));
    set.insert((small, large));
    set.insert((small, small));
    let mut out = Vec::new();
    let mut count = 0u8;
    while let Some(item) = set.pop_first() {
        out.push(item);
        count += 1;
    }
    (out, count)
}

pub fn pop_empty<T: Copy + Ord>() -> bool {
    let mut set = BTreeSet::<T>::new();
    set.pop_first().is_none() && set.is_empty()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert_eq!(pop_generic(5u64, 9, 1), (vec![1, 5, 9], 3));
    assert_eq!(pop_generic(7u64, 7, 1), (vec![1, 7], 2));
    assert_eq!(pop_generic(9u64, 9, 9), (vec![9], 1));
    assert_eq!(pop_pairs(5u64, 9), (vec![(5, 5), (5, 9), (9, 5)], 3));
    assert!(pop_empty::<u64>());
}
""")
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)

            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "mexish", "edits", "first_after_insert", "last_after_insert",
                "generic_first", "generic_first_u64", "contains_generic", "contains_generic_u64",
                "contains_effect", "mex_using_set", "mex_real", "pop_generic",
                "pop_generic_u64", "pop_pairs", "pop_empty",
                "Tournament_K__Rng__new", "Tournament_K__Rng__select", "tournament_probe",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertGreater(report["verified_samples"], 0)
            for name in ["mexish", "edits", "first_after_insert", "last_after_insert", "generic_first_u64", "mex_real", "tournament_probe"]:
                self.assertIn(name, report["verified_symbols"])
            self.assertTrue(items["reversed_first"]["todo"])
            self.assertTrue(items["generic_first_wide"]["todo"])
            self.assertTrue(items["generic_first_signed_wide"]["todo"])
            self.assertIsNone(items["tuple_first"]["todo"])

            (port / "generic_test.blood").write_text("""namespace baport
test "direct generic ordered set" {
    assert tuple_first(9, 2) == (2u64, 9u64)
    assert tuple_first(2, 9) == (2u64, 9u64)
    assert tuple_first(7, 7) == (7u64, 7u64)
    assert generic_first<u64>(5, 9, 1) == 1
    assert generic_first<u16>(5u16, 9u16, 1u16) == 1u16
    assert generic_first<i32>(5, -9, 1) == -9
    assert generic_first__u64(5, 9, 1) == 1
    assert generic_first_u64(5, 9, 1) == 1
    assert contains_generic<u64>(5, 9, 5)
    assert !contains_generic<u64>(5, 9, 1)
    assert contains_generic__u64(5, 9, 9)
    assert contains_generic_u64(5, 9, 5)
    let log: u64 = 2
    assert contains_effect(7, 7, mut log)
    assert log == 27
    assert !contains_effect(7, 3, mut log)
    assert log == 273
    assert mexish(0, 1, 3) == 2
    assert mexish(7, 0, 1) == 2
    assert mex_real(-1, 0, 1) == 2
    assert mex_real(2, 0, 1) == 3
    assert edits(3, 7) == 35
    assert first_after_insert(5, 9, 1) == 1
    assert last_after_insert(5, 9, 1) == 9
    let population: [TestChromosome; 5] = [TestChromosome { field0: 0 }, TestChromosome { field0: 1 }, TestChromosome { field0: 2 }, TestChromosome { field0: 3 }, TestChromosome { field0: 4 }]
    let tournament: Tournament<BaConst_usize_3, ScriptRng> = Tournament<BaConst_usize_3, ScriptRng> { rng: ScriptRng { next: 0 } }
    let pair: (TestChromosome, TestChromosome) = Tournament_K__Rng__select<BaConst_usize_3, ScriptRng, u32, TestChromosome>(mut tournament, population)
    assert pair.0.field0 == 0
    assert pair.1.field0 == 1
    let other = Tournament<BaConst_usize_3, ScriptRng> { rng: ScriptRng { next: 0 } }
    let specialized = Tournament_K__Rng__select__3_ScriptRng_u32_TestChromosome(mut other, population)
    assert specialized.0.field0 == 0
    assert specialized.1.field0 == 1
    assert tournament_probe(0) == 1
    let pop_result: (Vec<u64>, u8) = pop_generic<u64>(5, 9, 1)
    assert pop_result.0 == [1, 5, 9]
    assert pop_result.1 == 3
    let pop_result2: (Vec<u64>, u8) = pop_generic__u64(5, 9, 1)
    assert pop_result2.0 == [1, 5, 9]
    assert pop_result2.1 == 3
    let pop_result3: (Vec<u64>, u8) = pop_generic_u64(5, 9, 1)
    assert pop_result3.0 == [1, 5, 9]
    assert pop_result3.1 == 3
    let pair_result: (Vec<(u64, u64)>, u8) = pop_pairs<u64>(5, 9)
    assert pair_result.0 == [(5, 5), (5, 9), (9, 5)]
    assert pair_result.1 == 3
    assert pop_empty<u64>()
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "blood-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
