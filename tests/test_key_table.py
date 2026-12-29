"""Cardinality of stateful hash tables, including the pinned itertools adaptors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

SOURCE = """
use std::collections::HashMap;
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState};

pub struct Store<T, K, S> {
    pub tag: T,
    pub cache: HashMap<K, (), S>,
}

pub fn assemble<T, K: Hash + Eq, S: BuildHasher>(tag: T, state: S) -> Store<T, K, S> {
    Store { tag, cache: HashMap::with_hasher(state) }
}
pub fn inspect<T, K, S>(s: &Store<T, K, S>) -> (usize, bool) {
    (s.cache.len(), s.cache.is_empty())
}

#[derive(Clone, Copy)]
pub struct Seed(pub u32);
impl BuildHasher for Seed {
    type Hasher = DefaultHasher;
    fn build_hasher(&self) -> DefaultHasher { panic!("builder invoked") }
}

pub fn touch(n: &mut u32, x: u32) -> u32 { *n = *n * 10 + x; *n }
pub fn direct(n: &mut u32) -> Store<u32, i32, Seed> {
    Store { tag: touch(n, 1), cache: HashMap::with_hasher(Seed(touch(n, 2))) }
}
pub fn ordered(n: &mut u32) -> Store<u32, i32, Seed> {
    assemble(touch(n, 1), Seed(touch(n, 2)))
}
pub fn show(s: &Store<u32, i32, Seed>) -> (usize, bool) { inspect(s) }
pub fn effect(n: &mut u32) -> bool { direct(n).cache.is_empty() }

pub struct Parity(pub u32);
impl PartialEq for Parity {
    fn eq(&self, rhs: &Self) -> bool { self.0 % 2 == rhs.0 % 2 }
}
impl Eq for Parity {}
impl Hash for Parity {
    fn hash<H: Hasher>(&self, h: &mut H) { (self.0 % 2).hash(h) }
}
pub fn custom(s: &Store<u32, Parity, Seed>) -> (usize, bool) { inspect(s) }
pub fn change(s: &mut Store<u32, Parity, RandomState>, k: Parity) -> bool {
    s.cache.insert(k, ()).is_none()
}
pub fn insert<K: Eq + Hash, S: BuildHasher>(s: &mut Store<u32, K, S>, k: K) -> bool {
    s.cache.insert(k, ()).is_none()
}
pub fn entry(s: &mut Store<u32, i32, Seed>, k: i32) { s.cache.entry(k).or_insert(()); }
type Concrete = Store<u32, i32, RandomState>;
pub fn leak(y: Concrete) -> HashMap<i32, ()> { let Store { cache, .. } = y; cache }
pub fn replace(y: &mut Concrete) { y.cache = HashMap::new() }
pub fn rebuild(y: Concrete) -> Concrete { Store { cache: HashMap::new(), ..y } }
pub fn inherited(y: Concrete) -> Concrete { Store { tag: 4, ..y } }
pub fn closure(y: &Concrete) -> usize { (|| usize::from(y.cache.contains_key(&1)))() }
pub fn concrete_insert(y: &mut Concrete, k: i32) -> bool { insert(y, k) }
pub fn lookup(y: &Concrete) -> bool { y.cache.contains_key(&1) }
pub fn alias(y: &Concrete) -> usize { let t = &y.cache; t.len() }
#[derive(Default)]
pub struct Derived<S> { pub map: HashMap<i32, (), S> }
pub fn from_default() -> Derived<RandomState> { Derived::default() }

pub struct Other;
impl Other {
    pub fn with_hasher<S>(_: S) -> HashMap<i32, (), S> { panic!("different constructor") }
}
pub fn fake<S>(s: S) -> Store<u32, i32, S> { Store { tag: 1, cache: Other::with_hasher(s) } }
"""

ORACLE = """
fn main() {
    let mut n = 0;
    let result = ordered(&mut n);
    assert_eq!(show(&result), (0, true));
    let mut again = 0;
    let second = direct(&mut again);
    assert_eq!((second.tag, second.cache.hasher().0, again),
               (result.tag, result.cache.hasher().0, n));
    let mut trace = 0;
    assert!(effect(&mut trace));
    assert_eq!(trace, n);
    let untouched = assemble(0, Seed(42));
    assert_eq!(custom(&untouched), (0, true));
    let mut other = assemble(0u32, RandomState::new());
    assert!(change(&mut other, Parity(1)));
    assert!(!change(&mut other, Parity(3)));
    assert!(change(&mut other, Parity(2)));
    assert_eq!(inspect(&other), (2, false));
    let mut primitive = assemble(0u32, RandomState::new());
    for k in [1, 1, 0] {
        primitive.cache.insert(k, ());
    }
    println!("{} {} {} {}", result.tag, result.cache.hasher().0, n, inspect(&primitive).0);
}
"""

ITER_ORACLE = """
use std::hash::RandomState;
use itertools::Itertools;

struct Cursor(std::vec::IntoIter<i32>, bool);
impl Iterator for Cursor {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.0.next() }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.0.len(), self.1.then_some(self.0.len()))
    }
}
fn main() {
    fn mark(trace: &mut u32, step: u32) -> u32 {
        *trace = *trace * 10 + step;
        *trace
    }
    let mut trace = 0;
    let mut calls = 0;
    let state = Cursor(vec![mark(&mut trace, 1) as i32].into_iter(), true).unique_by_with_hasher(
        { mark(&mut trace, 2); |v| { calls += 1; *v } },
        { mark(&mut trace, 3); RandomState::new() },
    );
    assert_eq!(state.size_hint(), (1, Some(1)));
    drop(state);
    println!("{} {}", trace, calls);
    for exact in [true, false] {
        for start in 0..=4 {
            let data = [5, 5, 7, 8];
            let input = || Cursor(data[start..].to_vec().into_iter(), exact);
            let mut plain = input().unique_with_hasher(RandomState::new());
            let mut by = input().unique_by_with_hasher(|v| *v % 2, RandomState::new());
            for step in 0..=1 {
                assert_eq!(plain.size_hint(), by.size_hint());
                let (low, high) = plain.size_hint();
                println!("{} {} {} {} {}", exact, start, step, low, high.unwrap_or(99));
                if step == 0 {
                    assert_eq!(plain.next(), data.get(start).copied());
                    assert_eq!(by.next(), data.get(start).copied());
                }
            }
            println!("{} {}", plain.count(), by.count());
        }
    }
}
"""


def hint(lo, hi):
    upper = "Option<u64>.None" if hi == "99" else f"Option<u64>.Some({hi}u64)"
    return f"({lo}u64, {upper})"


def translate(source, out):
    subprocess.run(
        [*CLI, source, out],
        check=True, stdout=subprocess.PIPE,
    )
    return json.loads((out / "translation.json").read_text())


@unittest.skipUnless(installed(), "requires Blood and rustc")
class KeyTableTest(unittest.TestCase):
    def native(self, out, tests, count):
        with (out / "port.blood").open("a") as port:
            port.write("\n" + tests)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check"], cwd=out, check=True, env=env)
        result = subprocess.check_output(
            ["blood", "test", "port.blood", "--engine", "native"],
            text=True, cwd=out, env=env,
        )
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", result)

    def test_storage_and_observation_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(SOURCE)
            main = root / "main.rs"
            main.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            tag, seed, trace, size = subprocess.check_output([root / "main"], text=True).split()
            out = root / "port"
            report = translate(src, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("assemble", "inspect", "custom", "show", "ordered", "direct", "effect"):
                self.assertIsNone(todo[name], name)
            for name in ("change", "insert", "entry", "leak", "replace", "rebuild", "lookup",
                         "alias", "from_default", "fake", "inherited", "concrete_insert", "closure"):
                self.assertTrue(todo[name], name)
            tests = ""
            for index, call in enumerate([
                "assemble<u32, i32, Seed>(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "assemble__u32_i32_Seed(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "ordered(mut n)", "direct(mut n)",
            ]):
                tests += f"""
test "builder order {index}" {{
    let n: u32 = 0
    let s = {call}
    assert n == {trace}
    assert s.tag == {tag}
    assert s.cache.1.field0 == {seed}
    assert inspect<u32, i32, Seed>(s) == (0u64, true)
    assert inspect__u32_i32_Seed(s) == (0u64, true)
    assert show(s) == (0u64, true)
}}
"""
            tests += f"""
test "receiver and cardinality" {{
    let n: u32 = 0
    assert effect(mut n)
    assert n == {trace}
    let untouched = assemble<u32, Parity, Seed>(0, Seed {{ field0: 42 }})
    assert custom(untouched) == (0u64, true)
    assert inspect<u32, Parity, Seed>(untouched) == (0u64, true)
    let s = assemble<u32, i32, Seed>(0, Seed {{ field0: 0 }})
    s.cache.0.insert(1, ())
    s.cache.0.insert(1, ())
    s.cache.0.insert(0, ())
    assert inspect<u32, i32, Seed>(s) == ({size}u64, false)
    assert inspect__u32_i32_Seed(s) == ({size}u64, false)
}}
"""
            self.native(out, tests, 5)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_constructors_and_size_hints(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="table_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve()}"}}\n'
            )
            (root / "src/main.rs").write_text(ITER_ORACLE)
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            order, calls = rows.pop(0).split()
            self.assertEqual(calls, "0")
            self.assertEqual(len(rows), 30)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("unique_with_hasher", "unique_by_with_hasher",
                         "unique_with_hasher_2", "unique_by_with_hasher_2",
                         "unique_impl__UniqueBy_I__V__F__S__size_hint",
                         "unique_impl__Unique_I__S__size_hint"):
                self.assertIsNone(todo[name], name)
            for owner in ("UniqueBy_I__V__F__S", "Unique_I__S"):
                for method in ("next", "next_back", "count"):
                    self.assertTrue(todo[f"unique_impl__{owner}__{method}"])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            tests = fixtures.split('test "', 1)[0]
            tests += f"""
fn mark_step(mut trace: u32, step: u32) -> u32 {{
    trace = trace * 10 + step
    trace
}}
test "iterator, key function and builder expressions run once in order" {{
    let trace: u32 = 0
    let state = unique_by_with_hasher_2<i32, ScalarProbe, i32, u32, u32>(
        ScalarProbe {{ v0: 0, v1: 0, v2: 0, v3: mark_step(mut trace, 1).to_i32(), at: 3 }},
        mark_step(mut trace, 2), mark_step(mut trace, 3))
    assert trace == {order}
    assert state.iter.v3 == 1 && state.f == 12 && state.used.1 == trace
    assert unique_impl__UniqueBy_I__V__F__S__size_hint<i32, ScalarProbe, i32, u32, u32>(state) == (1u64, Option<u64>.Some(1u64))
}}
"""
            for i in range(0, len(rows), 3):
                exact, start, _, low, high = rows[i].split()
                _, _, _, after_low, after_high = rows[i + 1].split()
                count, by_count = rows[i + 2].split()
                probe = "ScalarProbe" if exact == "true" else "InexactProbe"
                cursor = f"{probe} {{ v0: 5, v1: 5, v2: 7, v3: 8, at: {start} }}"
                tail = [5, 5, 7, 8][int(start):]
                for suffix in ("", "_2"):
                    by_types = f"{probe}, i32, u32, u32"
                    if suffix:
                        by_types = "i32, " + by_types
                    plain_hint = f"unique_impl__Unique_I__S__size_hint<i32, {probe}, u32>(p)"
                    by_hint = f"unique_impl__UniqueBy_I__V__F__S__size_hint<i32, {probe}, i32, u32, u32>(b)"
                    tests += f"""
test "state {i} via constructor{suffix}" {{
    let p = unique_with_hasher{suffix}<i32, {probe}, u32>({cursor}, 13)
    let b = unique_by_with_hasher{suffix}<{by_types}>({cursor}, 23, 31)
    assert p.iter.used.1 == 13 && b.used.1 == 31 && b.f == 23
    assert p.iter.iter.at == {start} && b.iter.at == {start}
    assert p.iter.used.0.is_empty() && b.used.0.is_empty()
    assert {plain_hint} == {hint(low, high)}
    assert {by_hint} == {hint(low, high)}
"""
                    # Recreate the state after the first Rust step. Only cardinality
                    # and the existing primitive-key fold are observable here.
                    if tail:
                        tests += f"""
    p.iter.iter.at = {int(start) + 1}
    b.iter.at = {int(start) + 1}
    p.iter.used.0.insert({tail[0]}, ())
    b.used.0.insert({tail[0] % 2}, ())
"""
                    tests += f"""
    assert {plain_hint} == {hint(after_low, after_high)}
    assert {by_hint} == {hint(after_low, after_high)}
    assert count_new_keys<i32>(move p.iter.used.0, {tail[1:]}) == {count}
    assert count_new_keys<i32>(move b.used.0, {[v % 2 for v in tail[1:]]}) == {by_count}
}}
"""
            self.native(out, tests, 21)
