"""Owned Iterator::Item and (K, V) reductions through std HashMap::entry."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = """
use std::collections::HashMap;
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn gather<I, K, V, S>(items: I, state: S) -> HashMap<K, Vec<V>, S>
where I: Iterator<Item = (K, V)>, K: Hash + Eq, S: BuildHasher {
    let mut result = HashMap::<K, Vec<V>, S>::with_hasher(state);
    items.for_each(|(k, v)| { result.entry(k).or_default().push(v); });
    result
}
pub fn forward<I, K, V, S>(items: I, state: S) -> HashMap<K, Vec<V>, S>
where I: Iterator<Item = (K, V)>, K: Hash + Eq, S: BuildHasher {
    gather(items, state)
}
pub fn tally<I, S>(items: I, state: S) -> HashMap<I::Item, usize, S>
where I: Iterator, I::Item: Eq + Hash, S: BuildHasher {
    let mut result = HashMap::with_hasher(state);
    items.for_each(|k| *result.entry(k).or_default() += 1);
    result
}
pub fn grouped(items: Vec<(u32, i32)>, state: RandomState) -> HashMap<u32, Vec<i32>> {
    gather(items.into_iter(), state)
}
pub fn counted(items: Vec<i16>, state: RandomState) -> HashMap<i16, usize> {
    tally(items.into_iter(), state)
}
pub fn classify<I, K, V, F, S>(items: I, mut f: F, state: S) -> HashMap<K, Vec<V>, S>
where I: Iterator<Item = V>, F: FnMut(&V) -> K, K: Hash + Eq, S: BuildHasher {
    gather(items.map(|v| (f(&v), v)), state)
}
pub fn classified(xs: Vec<i32>, f: fn(&i32) -> u32, state: RandomState) -> HashMap<u32, Vec<i32>> {
    classify(xs.into_iter(), f, state)
}
pub fn sign(x: &i32) -> u32 { if *x < 0 { 1 } else { 0 } }
pub fn captured(xs: Vec<i32>, mut n: u32, state: RandomState) -> HashMap<u32, Vec<i32>> {
    classify(xs.into_iter(), |v| { n += 1; sign(v) + n }, state)
}
pub fn twice<I, K, V, F, S>(items: I, mut f: F, state: S) -> HashMap<K, Vec<V>, S>
where I: Iterator<Item = V>, F: FnMut(&V) -> K, K: Hash + Eq, S: BuildHasher {
    gather(items.map(|v| { f(&v); (f(&v), v) }), state)
}

static EVENTS: AtomicUsize = AtomicUsize::new(0);
#[derive(Copy, Clone, Eq)]
pub struct Parity(pub u32);
impl PartialEq for Parity {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
impl Hash for Parity {
    fn hash<H: Hasher>(&self, h: &mut H) { (self.0 % 2).hash(h) }
}
pub fn special(xs: Vec<Parity>, state: RandomState) -> HashMap<Parity, usize> {
    tally(xs.into_iter(), state)
}
pub struct Builder;
impl BuildHasher for Builder {
    type Hasher = DefaultHasher;
    fn build_hasher(&self) -> Self::Hasher {
        EVENTS.fetch_add(1, Ordering::SeqCst);
        DefaultHasher::new()
    }
}
pub fn custom(xs: Vec<u32>, state: Builder) -> HashMap<u32, usize, Builder> {
    tally(xs.into_iter(), state)
}
pub struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { EVENTS.fetch_add(1, Ordering::SeqCst); }
}
pub fn guarded(xs: Vec<(u32, Guard)>, state: RandomState) -> HashMap<u32, Vec<Guard>> {
    gather(xs.into_iter(), state)
}
pub fn observed(xs: Vec<i16>, state: RandomState) -> HashMap<i16, usize> {
    tally(xs.into_iter().inspect(|_| { EVENTS.fetch_add(1, Ordering::SeqCst); }), state)
}
pub fn effect<I, S>(items: I, state: S) -> HashMap<I::Item, usize, S>
where I: Iterator, I::Item: Eq + Hash, S: BuildHasher {
    let mut result = HashMap::with_hasher(state);
    items.for_each(|k| {
        EVENTS.fetch_add(1, Ordering::SeqCst);
        *result.entry(k).or_default() += 1;
    });
    result
}

pub fn growth<S: BuildHasher, K: Hash + Eq, I: IntoIterator<Item = K>>(
    mut seen: HashMap<K, (), S>, input: I
) -> usize {
    let keys = input.into_iter();
    let before = seen.len();
    seen.extend(keys.map(|k| (k, ())));
    seen.len() - before
}
pub fn population<I, T, S>(mut table: HashMap<T, (), S>, input: I) -> usize
where I: IntoIterator<Item = T>, T: Hash + Eq, S: BuildHasher {
    let pairs = input.into_iter().map(|key| (key, ()));
    table.extend(pairs);
    let after = table.len();
    after
}
pub fn union_size(seen: HashMap<i16, ()>, items: Vec<i16>) -> usize {
    population(seen, items)
}
pub fn suffix(seen: HashMap<i16, ()>, mut keys: std::vec::IntoIter<i16>) -> usize {
    keys.next();
    growth(seen, keys)
}
fn seed(order: &mut u32) -> HashMap<i16, ()> {
    *order = *order * 10 + 1;
    let mut map = HashMap::new();
    map.insert(-1, ());
    map
}
fn stream(order: &mut u32, items: Vec<i16>) -> Vec<i16> {
    *order = *order * 10 + 2;
    items
}
pub fn ordered(items: Vec<i16>) -> (usize, u32) {
    let mut order = 0;
    let n = growth(seed(&mut order), stream(&mut order, items).into_iter());
    (n, order)
}
pub fn parity_keys(items: Vec<Parity>) -> usize {
    growth(HashMap::new(), items)
}
pub fn custom_state(items: Vec<u32>) -> usize {
    growth(HashMap::with_hasher(Builder), items)
}
#[derive(Hash, PartialEq, Eq)]
pub struct Token(u32);
impl Drop for Token {
    fn drop(&mut self) { EVENTS.fetch_add(1, Ordering::SeqCst); }
}
pub fn drop_keys(items: Vec<Token>) -> usize {
    growth(HashMap::new(), items)
}
pub fn inspect_keys(items: Vec<u32>) -> usize {
    growth(HashMap::new(), items.into_iter().inspect(|_| { EVENTS.fetch_add(1, Ordering::SeqCst); }))
}
pub fn backwards<K: Eq + Hash, S: BuildHasher, I: IntoIterator<Item = K>>(
    mut map: HashMap<K, (), S>, input: I
) -> usize {
    let start = map.len();
    map.extend(input.into_iter().map(|x| (x, ())));
    start - map.len()
}
pub fn side_effect<K: Eq + Hash, S: BuildHasher, I: IntoIterator<Item = K>>(
    mut map: HashMap<K, (), S>, input: I
) -> usize {
    map.extend(input.into_iter().map(|x| { EVENTS.fetch_add(1, Ordering::SeqCst); (x, ()) }));
    map.len()
}
"""

ORACLE = """
fn main() {
    let state = RandomState::new;
    let pairs = vec![(0, 3), (1, 2), (0, -7), (0, 9)];
    let a = gather(pairs.clone().into_iter(), state());
    assert_eq!(a, forward(pairs.clone().into_iter(), state()));
    assert_eq!(a, grouped(pairs, state()));
    assert_eq!(a.len(), 2);
    assert_eq!(a[&0], [3, -7, 9]);
    assert_eq!(a[&1], [2]);
    let data = vec![-1, 0, -1, 3, -1];
    let b = tally(data.clone().into_iter(), state());
    assert_eq!(b, counted(data, state()));
    assert_eq!(b.len(), 3);
    assert_eq!(b[&-1], 3);
    assert_eq!(b[&0], 1);
    assert_eq!(b[&3], 1);
    assert!(counted(vec![], state()).is_empty());
    let items = vec![3, -7, 0, -2, 2];
    let by = classified(items.clone(), sign, state());
    assert_eq!(by, classify(items.clone().into_iter(), sign as fn(&i32) -> u32, state()));
    assert_eq!(by[&0], [3, 0, 2]);
    assert_eq!(by[&1], [-7, -2]);
    assert_eq!(captured(items.clone(), 0, state())[&3], [-7, 0]);
    let mut calls = 0;
    let twice_by = twice(items.into_iter(), |v| { calls += 1; sign(v) }, state());
    assert_eq!(twice_by, by);
    assert_eq!(calls, 10);
    assert_eq!(special(vec![Parity(1), Parity(3)], state())[&Parity(5)], 2);
    drop(custom(vec![4, 4], Builder));
    assert!(EVENTS.swap(0, Ordering::SeqCst) > 0);
    let map = guarded(vec![(0, Guard), (0, Guard)], state());
    assert_eq!(EVENTS.load(Ordering::SeqCst), 0);
    drop(map);
    assert_eq!(EVENTS.swap(0, Ordering::SeqCst), 2);
    drop(observed(vec![0, 1], state()));
    assert_eq!(EVENTS.swap(0, Ordering::SeqCst), 2);
    drop(effect(vec![1].into_iter(), state()));
    assert_eq!(EVENTS.swap(0, Ordering::SeqCst), 1);
    let known = || HashMap::from([(-1i16, ()), (9, ())]);
    let input = || vec![-1i16, 3, 3, 9, 0, -1];
    assert_eq!(growth(known(), input().into_iter()), 2);
    assert_eq!(growth(known(), Vec::new()), 0);
    assert_eq!(growth(HashMap::new(), vec![true, false, true]), 2);
    assert_eq!(population(known(), input()), 4);
    assert_eq!(union_size(known(), input()), 4);
    assert_eq!(suffix(known(), vec![77, 3, 3, 9, 0, -1].into_iter()), 2);
    assert_eq!(suffix(known(), vec![77].into_iter()), 0);
    assert_eq!(ordered(input()), (3, 12));
    assert_eq!(parity_keys(vec![Parity(1), Parity(3)]), 1);
    assert_eq!(custom_state(vec![4, 4]), 1);
    assert!(EVENTS.swap(0, Ordering::SeqCst) > 0);
    assert_eq!(drop_keys(vec![Token(1), Token(1)]), 1);
    assert_eq!(EVENTS.swap(0, Ordering::SeqCst), 2);
    assert_eq!(inspect_keys(vec![8, 8, 8]), 1);
    assert_eq!(EVENTS.swap(0, Ordering::SeqCst), 3);
    assert_eq!(side_effect(known(), input()), 4);
    assert_eq!(EVENTS.load(Ordering::SeqCst), 6);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let underflow = std::panic::catch_unwind(|| backwards(known(), input()));
    std::panic::set_hook(hook);
    assert!(underflow.is_err());
}
"""

GROUP = """
test "group LABEL" {
    let data: Vec<(u32, i32)> = [(0, 3), (1, 2), (0, -7), (0, 9)]
    let result = FUNCTION(move data, Ext_std__hash__RandomState { k0: 7, k1: 8 })
    assert result.len() == 2
    let a = (try result.get(0u32)).ok().unwrap_or([])
    let b = (try result.get(1u32)).ok().unwrap_or([])
    assert a.len() == 3
    assert a[0] == 3 && a[1] == -7 && a[2] == 9
    assert b.len() == 1 && b[0] == 2
}
"""

COUNT = """
test "count LABEL" {
    let data: Vec<i16> = [-1, 0, -1, 3, -1]
    let result = FUNCTION(move data, Ext_std__hash__RandomState { k0: 1, k1: 2 })
    assert result.len() == 3
    assert (try result.get(-1i16)).ok().unwrap_or(0) == 3
    assert (try result.get(0i16)).ok().unwrap_or(0) == 1
    assert (try result.get(3i16)).ok().unwrap_or(0) == 1
    let empty: Vec<i16> = []
    assert FUNCTION(move empty, Ext_std__hash__RandomState { k0: 2, k1: 3 }).len() == 0
}
"""

PROJECT = """
test "project LABEL" {
    let data: Vec<i32> = [3, -7, 0, -2, 2]
    let result = FUNCTION(move data, sign, Ext_std__hash__RandomState { k0: 1, k1: 2 })
    assert result.len() == 2
    let a = (try result.get(0u32)).ok().unwrap_or([])
    let b = (try result.get(1u32)).ok().unwrap_or([])
    assert a.len() == 3 && a[0] == 3 && a[1] == 0 && a[2] == 2
    assert b.len() == 2 && b[0] == -7 && b[1] == -2
}
"""

EXTEND = """
test "extend LABEL" {
    let known: Map<i16, ()> = Map.new()
    known.insert(-1, ())
    known.insert(9, ())
    let data: Vec<i16> = [-1, 3, 3, 9, 0, -1]
    assert FUNCTION(move known, move data) == EXPECTED
    let empty: Vec<i16> = []
    assert FUNCTION(move Map.new(), move empty) == 0
}
"""

CURSOR = """
test "remaining keys and argument order" {
    let known: Map<i16, ()> = Map.new()
    known.insert(-1, ())
    known.insert(9, ())
    assert suffix(move known, [77, 3, 3, 9, 0, -1]) == 2
    assert suffix(move Map.new(), [77]) == 0
    assert ordered([-1, 3, 3, 9, 0, -1]) == (3u64, 12u32)
    assert growth<bool>(move Map.new(), [true, false, true]) == 2
}
"""

UNWITNESSED = """
namespace baport
@derive(Copy, Eq, Hash)
pub struct Foreign { x: u32 }
test "unwitnessed key" {
    let table: Map<Foreign, ()> = Map.new()
    assert growth<Foreign>(move table, [Foreign { x: 1 }]) == 1
}
"""


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class EntryFoldTest(unittest.TestCase):
    def test_primitive_entries_and_rejected_effects(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname="entry_probe"\nversion="0.1.0"\nedition="2021"\n')
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(SOURCE + ORACLE)
            subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, check=True)
            out = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", manifest, out],
                check=True, stdout=subprocess.PIPE,
            )
            report = json.loads((out / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in (
                "special", "guarded", "custom", "observed", "effect", "captured", "twice",
                "parity_keys", "custom_state", "drop_keys", "inspect_keys", "backwards", "side_effect",
            ):
                self.assertTrue(todos[name], name)
            for name in (
                "gather", "forward", "tally", "grouped", "counted", "classify", "classified",
                "growth", "population", "union_size", "suffix", "ordered",
            ):
                self.assertIsNone(todos[name], todos)
            port = out / "port.blood"
            text = port.read_text()
            for generic, case, names in [
                ("gather", GROUP, ["gather", "forward", "grouped"]),
                ("tally", COUNT, ["tally", "counted"]),
                ("classify", PROJECT, ["classify", "classified"]),
                ("growth", EXTEND.replace("EXPECTED", "2"), ["growth"]),
                ("population", EXTEND.replace("EXPECTED", "4"), ["population", "union_size"]),
            ]:
                instances = re.findall(rf"^pub fn ({generic}__\w+)\(", text, re.MULTILINE)
                self.assertEqual(len(instances), 1, instances)
                for index, name in enumerate(names + instances):
                    text += case.replace("LABEL", f"{generic} {index}").replace("FUNCTION", name)
            port.write_text(text + CURSOR)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=out, env=env, check=True,
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", "port.blood"],
                cwd=out, env=env, text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(run.returncode, 0, run.stdout)
            self.assertIn("listed=0 picked=16 executed=16 passed=16 failed=0 skipped=0 refused=0", run.stdout)

            # Blood Eq + Hash alone does not establish primitive Rust semantics.
            (out / "unwitnessed.blood").write_text(UNWITNESSED)
            rejected = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "negative-check"],
                cwd=out, env=env, text=True, capture_output=True,
            )
            self.assertFalse(json.loads(rejected.stdout)["ok"])
            self.assertIn("BaEntryKey", rejected.stdout)
            refused = subprocess.run(
                ["blood", "test", "unwitnessed.blood", "--engine", "native", "--db", root / "negative-test"],
                cwd=out, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("BaEntryKey", refused.stdout)
            self.assertIn("listed=0 picked=1 executed=0 passed=0 failed=0 skipped=0 refused=1", refused.stdout)
