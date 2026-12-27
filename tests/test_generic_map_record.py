"""Scalar key bounds on records owning a standard HashMap."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

ROOT = Path(__file__).resolve().parents[1]
CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))
UNION_FIND = CHECKOUT / "src/data_structures/union_find.rs"
ENV = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

TABLE = """
use std::collections::HashMap as Index;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher};

pub struct Table<K: Eq + Hash> {
    slots: Index<K, u32>,
    writes: u32,
}
impl<K: Eq + Hash> Table<K> {
    pub fn new() -> Self { Self { slots: Index::new(), writes: 0 } }
    pub fn update(&mut self, k: K, n: u32) -> Option<u32> {
        self.writes += 1;
        self.slots.insert(k, n)
    }
    pub fn read(&self, k: &K) -> u32 {
        self.slots.get(k).copied().unwrap_or(17)
    }
    pub fn writes(&self) -> u32 { self.writes }
    pub fn remove(&mut self, k: &K) -> u32 {
        self.slots.remove(k).unwrap_or(0)
    }
}
pub fn apply<K: Eq + Hash>(t: &mut Table<K>, k: K, v: u32) -> u32 {
    t.update(k, v).unwrap_or(41) + t.writes()
}
fn mark(order: &mut u32, digit: u32) -> u32 {
    *order = *order * 10 + digit;
    digit
}
pub fn sequence() -> u32 {
    let mut order = 0;
    let mut tables = vec![Table::new(), Table::new()];
    let prev = apply(&mut tables[mark(&mut order, 1) as usize], mark(&mut order, 2), mark(&mut order, 3));
    let old = tables[1].update(2, 5).unwrap_or(0);
    let observed = tables[1].read(&2);
    let taken = tables[1].remove(&2);
    order * 100000 + prev * 1000 + old * 100 + observed * 10 + taken
}
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct Masked(u32);
impl Hash for Masked {
    fn hash<H: Hasher>(&self, _: &mut H) { panic!() }
}
pub fn manual() -> u32 {
    let mut t = Table::new();
    apply(&mut t, Masked(1), 5)
}
#[derive(Eq, PartialEq, Hash)]
pub struct Tracked(u32);
impl Drop for Tracked {
    fn drop(&mut self) { panic!() }
}
pub fn dropped(t: &mut Table<Tracked>, k: Tracked) {
    t.update(k, 1);
}
pub struct Custom<K: Eq + Hash> {
    values: Index<K, u32, BuildHasherDefault<DefaultHasher>>,
}
pub fn wrong_builder<K: Eq + Hash>(t: &mut Custom<K>, k: K) -> usize {
    t.values.insert(k, 1);
    t.values.len()
}
pub fn borrowed<K: Eq + Hash + std::borrow::Borrow<u8>>(t: &Table<K>, query: u8) -> bool {
    t.slots.contains_key(&query)
}
pub fn generic_order<K: Eq + Hash>(t: &Table<K>) -> u32 {
    let mut result = 0;
    for v in t.slots.values() { result = result * 10 + v; }
    result
}
pub struct Outer<K: Eq + Hash> { inner: Table<K> }
pub fn nested<K: Eq + Hash>(outer: Outer<K>) -> u32 { outer.inner.writes }
pub fn offset<K: Eq + Hash>(table: &Table<K>, by: u32) -> u32 { table.writes + by }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class GenericMapRecordTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, source, oracle):
        probe = self.root / "probe.rs"
        probe.write_text(source)
        subprocess.run(
            [*CLI, probe, self.port],
            check=True, stdout=subprocess.PIPE, env=ENV,
        )
        probe.write_text(source + oracle)
        binary = self.root / "oracle"
        subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-C", "overflow-checks=on",
             probe, "-o", binary], check=True,
        )
        subprocess.run([binary], check=True, capture_output=True)
        return json.loads((self.port / "translation.json").read_text())

    def verify(self, tests, count):
        (self.port / "direct_test.blood").write_text("namespace baport\n" + tests)
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / "check.db"],
            cwd=self.port, env=ENV, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db",
             "direct_test.blood"],
            cwd=self.port, env=ENV, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn(f"listed=0 picked={count} executed={count} passed={count} "
                      "failed=0 skipped=0 refused=0", run.stdout)

    def test_updates_and_rejected_keys(self):
        report = self.translate(TABLE, """
fn main() {
    let mut t = Table::new();
    assert_eq!(apply(&mut t, 2u32, 5), 42);
    assert_eq!(apply(&mut t, 2, 6), 7);
    assert_eq!(t.read(&2), 6);
    assert_eq!(t.remove(&2), 6);
    assert_eq!(t.read(&2), 17);
    assert_eq!(offset(&t, 5), 7);
    assert_eq!(sequence(), 12342355);
    assert!(std::panic::catch_unwind(manual).is_err());
    assert!(std::panic::catch_unwind(|| dropped(&mut Table::new(), Tracked(4))).is_err());
    assert!(std::panic::catch_unwind(|| {
        let mut full = Table::new();
        full.writes = u32::MAX;
        full.update(1u32, 9);
    }).is_err());
}
""")
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("manual", "dropped", "wrong_builder", "borrowed", "generic_order", "nested"):
            self.assertTrue(todos[name], name)
        trap = self.port / "overflow_test.blood"
        trap.write_text("""
namespace baport
test "overflow before insertion" {
    let t = Table_K__new<u32>()
    t.writes = std.u32.MAX
    let ignored = Table_K__update<u32>(mut t, move 1, 9)
}
""")
        self.verify("""
test "replacement and removal" {
    let t = Table_K__new<u32>()
    assert apply<u32>(mut t, move 2, 5) == 42
    assert apply<u32>(mut t, move 2, 6) == 7
    assert Table_K__read<u32>(t, 2) == 6
    assert Table_K__remove<u32>(mut t, 2) == 6
    assert Table_K__read<u32>(t, 2) == 17
    assert offset<u32>(TableView { writes: t.writes }, 5) == 7
}
test "specialization and argument order" {
    let t = Table_K__new__u32()
    assert apply__u32(mut t, 2, 5) == 42
    assert sequence() == 12342355
}
""", 2)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "overflow.db", trap],
            cwd=self.port, env=ENV, capture_output=True, text=True,
        )
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("integer_overflow", run.stdout + run.stderr)
        self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0",
                      run.stdout + run.stderr)

    @unittest.skipUnless(UNION_FIND.is_file(), "requires TheAlgorithms/Rust")
    def test_path_compression_and_public_view(self):
        report = self.translate(UNION_FIND.read_text() + """
pub fn check_init(a: i32, b: i32) -> bool {
    let mut u = UnionFind::<i32>::with_capacity(8);
    u.insert(a);
    u.insert(b);
    u.union(&a, &b).unwrap() && u.is_same_set(&a, &b) && u.count() == 1
}
""", """
fn main() {
    let mut s = UnionFind::from_iter(0..8);
    for (a, b) in [(1, 2), (3, 4), (3, 1)] {
        assert_eq!(s.union(&a, &b), Some(true));
    }
    assert_eq!(s.parent_links[2], 1);
    assert_eq!(s.union(&99, &2), None);
    assert_eq!(s.parent_links[2], 3);
    assert!(s.is_same_set(&2, &3));
    assert_eq!(s.union(&2, &3), Some(false));
    assert_eq!(s.count(), 5);
    assert!(check_init(1, 2));
    assert!(!check_init(1, 1));
}
""")
        for f in report["functions"] + report["instances"]:
            self.assertIsNone(f["todo"], f)
        self.verify("""
pub struct Probe { at: i32 }
impl BaTrait_std_iter_Iterator<i32> for Probe {}
impl BaTrait_std_iter_IntoIterator<i32, Probe> for Probe {
    fn into_iter(move arg0: Self) -> Probe { arg0 }
    fn into_iter_next(mut arg0: Probe) -> Option<i32> {
        if arg0.at == 8 { return .None }
        let i = arg0.at
        arg0.at += 1
        .Some(i)
    }
}
test "path compression through a missing pair" {
    let s = UnionFind_T__from_iter<i32, Probe, Probe>(move Probe { at: 0 })
    assert s.count == 8
    assert UnionFind_T__union<i32>(mut s, 1, 2).unwrap_or(false)
    assert UnionFind_T__union<i32>(mut s, 3, 4).unwrap_or(false)
    assert UnionFind_T__union<i32>(mut s, 3, 1).unwrap_or(false)
    assert s.parent_links[2] == 1
    assert UnionFind_T__union<i32>(mut s, 99, 2).is_none()
    assert s.parent_links[2] == 3
    assert UnionFind_T__is_same_set<i32>(mut s, 2, 3)
    assert !UnionFind_T__union<i32>(mut s, 2, 3).unwrap_or(true)
    let view = UnionFindView { parent_links: [], sizes: [], count: s.count }
    assert UnionFind_T__count<i32>(view) == 5
    assert UnionFind_T__count__i32(view) == 5
}
test "direct keys and caller" {
    let s = UnionFind_T__with_capacity<i32>(2)
    UnionFind_T__insert<i32>(mut s, move 9)
    assert UnionFind_T__find<i32>(mut s, 9).unwrap_or(99) == 0
    let concrete = UnionFind_T__with_capacity__i32(2)
    UnionFind_T__insert__i32(mut concrete, 9)
    assert UnionFind_T__find__i32(mut concrete, 9).unwrap_or(99) == 0
    assert check_init(1, 2)
    assert !check_init(1, 1)
}
""", 2)
