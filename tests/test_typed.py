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
class TypedTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(report["parser"], "rustc_driver")
        return report, {f["name"]: f for f in report["functions"]}

    def test_generic_hash_map_keys_require_the_selected_eq_and_hash(self):
        source = self.root / "keys.rs"
        source.write_text("""
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
pub struct Table<K> {
    map: HashMap<K, u32>,
}
impl<K: Hash + Eq> Table<K> {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }
    pub fn write(&mut self, k: K, v: u32) -> Option<u32> {
        self.map.insert(k, v)
    }
    pub fn read(&self, k: &K) -> Option<u32> {
        self.map.get(k).copied()
    }
    pub fn take(&mut self, k: &K) -> Option<u32> {
        self.map.remove(k)
    }
}
pub fn round<K: Hash + Eq>(a: K, b: K, c: &K) -> (Option<u32>, Option<u32>, Option<u32>, usize) {
    let mut t = Table::new();
    t.write(a, 3);
    (t.write(b, 9), t.read(c), t.take(c), t.map.len())
}
pub fn relay<K: Hash + Eq>(a: K, b: K, c: &K) -> (Option<u32>, Option<u32>, Option<u32>, usize) {
    round(a, b, c)
}
pub fn direct(a: i32, b: i32, c: i32) -> (Option<u32>, Option<u32>, Option<u32>, usize) {
    relay(a, b, &c)
}
pub fn outer(a: i32, b: i32, c: i32) -> (Option<u32>, Option<u32>, Option<u32>, usize) {
    direct(a, b, c)
}
#[derive(PartialEq, Eq, Copy, Clone)]
pub struct Hand(u32);
impl Hash for Hand {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {
        panic!()
    }
}
pub fn bad(k: Hand) -> usize {
    relay(k, k, &k).3
}
pub fn badouter(k: Hand) -> usize {
    bad(k)
}
pub fn lent<K: Hash + Eq + Borrow<u32>>(m: &HashMap<K, usize>, k: &u32) -> bool {
    m.contains_key(k)
}
pub fn idx<K: Hash + Eq + Borrow<u32>>(m: &HashMap<K, usize>, k: &u32) -> usize {
    m[k]
}
pub fn add<K: Hash + Eq>(m: &mut HashMap<K, usize>, k: K, events: &mut u32) {
    *m.entry({ *events = *events * 10 + 1; k })
        .or_insert({ *events = *events * 10 + 2; 40 }) += { *events = *events * 10 + 3; 2 };
}
pub fn bump<K: Hash + Eq>(m: &mut HashMap<K, usize>, k: K) {
    *m.entry(k).or_default() += 3;
}
pub fn update(m: &mut HashMap<i32, usize>, k: i32, events: &mut u32) {
    add(m, k, events);
    bump(m, k);
}
pub fn update_outer(m: &mut HashMap<i32, usize>, k: i32, events: &mut u32) {
    update(m, k, events);
}
pub fn bad_add(m: &mut HashMap<Hand, usize>, k: Hand, events: &mut u32) {
    add(m, k, events);
}
pub fn bad_add_outer(m: &mut HashMap<Hand, usize>, k: Hand, events: &mut u32) {
    bad_add(m, k, events);
}
pub fn escape<K: Hash + Eq>(m: &mut HashMap<K, usize>, k: K) -> &mut usize {
    m.entry(k).or_insert(1)
}
pub fn equal<K: Hash + Eq>(a: &HashMap<K, usize>, b: &HashMap<K, usize>) -> bool {
    a == b
}
pub struct Node<K> {
    pub links: HashMap<K, Node<K>>,
}
pub fn recursive<K>() -> Node<K> {
    Node {
        links: HashMap::new(),
    }
}
pub fn bad_field(t: &mut Table<Hand>, k: Hand) -> Option<u32> {
    t.write(k, 7)
}
pub fn bad_field_outer(t: &mut Table<Hand>, k: Hand) -> Option<u32> {
    bad_field(t, k)
}
""")
        port = self.root / "port"
        report, functions = self.translate(source, port)
        for name in ("bad", "badouter", "bad_field", "bad_field_outer", "lent",
                     "idx", "bad_add", "bad_add_outer", "escape", "equal", "recursive"):
            self.assertTrue(functions[name]["todo"], name)
        for item in report["instances"]:
            if item["types"] == ["Hand"]:
                self.assertTrue(item["todo"], item["name"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    for a in [-2, 0, 4] {
        for b in [-2, 0, 4] {
            for c in [-2, 0, 4] {
                let (old, found, removed, size) = outer(a, b, c);
                let mut m = HashMap::new();
                let mut events = 0;
                bump(&mut m, a);
                update_outer(&mut m, b, &mut events);
                update_outer(&mut m, c, &mut events);
                println!("{a} {b} {c} {} {} {} {size} {events} {} {} {} {}", old.unwrap_or(0),
                         found.unwrap_or(0), removed.unwrap_or(0), m.len(), m[&a], m[&b], m[&c]);
            }
        }
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        cases = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(cases), 27)
        lines = ["namespace baport"]
        for index, case in enumerate(cases):
            a, b, c, old, found, removed, size, events, length, va, vb, vc = case.split()
            lines.append(f'test "keys {index}" {{')
            for i, name in enumerate(("round<i32>", "round__i32", "relay<i32>",
                                      "relay__i32", "direct", "outer")):
                lines.append(f"let r{i} = {name}({a}, {b}, {c})")
                for j, expected in enumerate((old, found, removed)):
                    lines.append(f"assert r{i}.{j}.unwrap_or(0) == {expected}")
                lines.append(f"assert r{i}.3 == {size}")
            for i, name in enumerate(("add<i32>", "add__i32", "update", "update_outer")):
                bump = "bump__i32" if i == 1 else "bump<i32>"
                lines.append(f"let m{i}: Map<i32, u64> = Map.new()")
                lines.append(f"let events{i}: u32 = 0")
                lines.append(f"{bump}(mut m{i}, {a})")
                for key in (b, c):
                    lines.append(f"{name}(mut m{i}, {key}, mut events{i})")
                    if i < 2:
                        lines.append(f"{bump}(mut m{i}, {key})")
                lines.append(f"assert events{i} == {events}")
                lines.append(f"assert m{i}.len() == {length}")
                for key, value in ((a, va), (b, vb), (c, vc)):
                    lines.append(f"assert m{i}.lookup({key}).unwrap_or(0) == {value}")
            lines.append("}")
        (port / "keys_test.blood").write_text("\n".join(lines) + "\n")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("picked=27 executed=27 passed=27 failed=0 skipped=0 refused=0",
                      result.stdout + result.stderr)

    def test_consuming_map_keys_after_shared_filter(self):
        source = self.root / "keys.rs"
        source.write_text("""
use std::{collections::{HashMap, HashSet}, hash::Hash};
pub fn winners<K: Eq + Hash>(pairs: HashMap<K, u32>) -> HashSet<K> {
    let best = pairs.values().max().copied().unwrap_or(0);
    pairs.into_iter().filter(|(_, v)| *v == best).map(|(k, _)| k).collect()
}
pub fn relay<K: Eq + Hash>(pairs: HashMap<K, u32>) -> HashSet<K> { winners(pairs) }
pub fn direct(pairs: HashMap<i32, u32>) -> HashSet<i32> { relay(pairs) }
pub fn outer(pairs: HashMap<i32, u32>) -> HashSet<i32> { direct(pairs) }
pub fn text(pairs: HashMap<String, u32>) -> HashSet<String> { relay(pairs) }
pub fn via_text(pairs: HashMap<String, u32>) -> HashSet<String> { text(pairs) }
pub fn first<K: Eq + Hash>(m: HashMap<K, u32>) -> HashSet<K> {
    m.into_iter().take(1).map(|(k, _)| k).collect()
}
pub fn observe<K: Eq + Hash>(m: HashMap<K, u32>, log: &mut u32) -> HashSet<K> {
    m.into_iter().filter(|(_, v)| { *log = *v; true }).map(|(k, _)| k).collect()
}
pub fn trap<K: Eq + Hash>(m: HashMap<K, u32>) -> HashSet<K> {
    m.into_iter().filter(|(_, v)| 10 / v > 0).map(|(k, _)| k).collect()
}
""")
        port = self.root / "port"
        _, functions = self.translate(source, port)
        for name in ("first", "observe", "trap"):
            self.assertTrue(functions[name]["todo"], name)
        code = (port / "port.blood").read_text()
        for name in ("winners", "relay"):
            self.assertIn(f"fn {name}<K: std.Hash + std.Eq>", code)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    for n in 0..=4 {
        for mask in 0..(1 << n) {
            let result = outer((0..n).map(|k| (k, (mask >> k) & 1u32)).collect());
            let words = via_text((0..n).map(|k| (format!("key{k}"), (mask >> k) & 1u32)).collect());
            assert_eq!(result.len(), words.len());
            assert!(result.iter().all(|k| words.contains(&format!("key{k}"))));
            println!("{n} {mask} {}", result.iter().fold(0i32, |acc, k| acc | (1 << k)));
        }
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        cases = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(cases), 31)
        lines = ["namespace baport"]
        for case in cases:
            n, mask, expected = map(int, case.split())
            lines.append(f'test "map winners {n} {mask}" {{')
            for ty, calls in [
                ("i32", ("winners<i32>", "relay<i32>", "winners__i32", "relay__i32", "direct", "outer")),
                ("str", ("winners<str>", "relay<str>", "text", "via_text")),
            ]:
                keys = [str(i) if ty == "i32" else f'"key{i}"' for i in range(n)]
                for j, call in enumerate(calls):
                    m, s = f"pairs_{ty}_{j}", f"result_{ty}_{j}"
                    lines.append(f"let {m}: Map<{ty}, u32> = Map.new()")
                    for i, key in enumerate(keys):
                        lines.append(f"let old_{ty}_{j}_{i} = {m}.insert({key}, {(mask >> i) & 1})")
                    lines.append(f"let {s} = {call}(move {m})")
                    lines.append(f"assert {s}.len() == {expected.bit_count()}")
                    for i, key in enumerate(keys):
                        if expected & (1 << i):
                            lines.append(f"assert {s}.contains({key})")
            lines.append("}")
        (port / "keys_test.blood").write_text("\n".join(lines) + "\n")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("picked=31 executed=31 passed=31 failed=0 skipped=0 refused=0",
                      result.stdout + result.stderr)

    def test_generic_set_membership_and_nested_vector_callers(self):
        source = self.root / "seen.rs"
        source.write_text("""
use std::{borrow::Borrow, collections::HashSet, hash::Hash};
pub fn rows<T: Copy + Hash + Eq>(values: &[T]) -> Vec<Vec<T>> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for &x in values {
        if !seen.contains(&x) && seen.insert(x) {
            rows.push(vec![x]);
        }
    }
    rows
}
pub fn relay<T: Copy + Hash + Eq>(xs: &[T]) -> Vec<Vec<T>> { rows(xs) }
pub fn direct(xs: &[i32]) -> Vec<Vec<i32>> { relay(xs) }
pub fn outer(xs: &[i32]) -> Vec<Vec<i32>> { direct(xs) }
pub fn lent<T: Eq + Hash + Borrow<i16>>(s: &HashSet<T>, key: &i16) -> bool {
    s.contains(key)
}
pub fn equal<T: Eq + Hash>(a: &HashSet<T>, b: &HashSet<T>) -> bool { a == b }
#[derive(PartialEq, Eq, Copy, Clone)]
pub struct Hand(u32);
impl Hash for Hand {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) { panic!() }
}
pub fn bad(xs: &[Hand]) -> Vec<Vec<Hand>> { relay(xs) }
pub fn indirect(xs: &[Hand]) -> Vec<Vec<Hand>> { bad(xs) }
""")
        port = self.root / "port"
        _, functions = self.translate(source, port)
        for name in ("lent", "equal", "bad", "indirect"):
            self.assertTrue(functions[name]["todo"], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    for xs in [&[][..], &[0], &[4, -2, 4, 3, -2], &[1, 1, 1]] {
        println!("{xs:?}|{:?}", outer(xs));
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        cases = subprocess.check_output([binary], text=True).splitlines()
        lines = ["namespace baport"]
        for index, case in enumerate(cases):
            values, expected = case.split("|")
            lines.extend([f'test "set rows {index}" {{', f"let xs: Vec<i32> = {values}",
                          f"let expected: Vec<Vec<i32>> = {expected}"])
            for name in ("rows<i32>", "rows__i32", "relay<i32>", "relay__i32", "direct", "outer"):
                lines.append(f"assert {name}(xs) == expected")
            lines.append("}")
        (port / "rows_test.blood").write_text("\n".join(lines) + "\n")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("picked=4 executed=4 passed=4 failed=0 skipped=0 refused=0",
                      result.stdout + result.stderr)

    def test_wide_hash_insert_order_and_replacement(self):
        source = self.root / "wide_insert.rs"
        source.write_text("""
use std::collections::HashMap;
fn mark(trace: &mut u32, digit: u32, value: u128) -> u128 {
    *trace = *trace * 10 + digit;
    value
}
pub fn replace(cache: &mut HashMap<u128, u128>, trace: &mut u32, base: u128) -> Option<u128> {
    cache.insert(mark(trace, 1, base) + mark(trace, 2, 7),
                 mark(trace, 3, base) + mark(trace, 4, 9))
}
""")
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    let mut cache = HashMap::new();
    let base = (1u128 << 100) + 5;
    let mut trace = 0;
    assert_eq!(replace(&mut cache, &mut trace, base), None);
    assert_eq!(trace, 1234);
    assert_eq!(cache.get(&(base + 7)), Some(&(base + 9)));
    assert_eq!(replace(&mut cache, &mut trace, base), Some(base + 9));
    assert_eq!(trace, 12341234);
    assert!(std::panic::catch_unwind(|| replace(&mut HashMap::new(), &mut 0, u128::MAX)).is_err());
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-C", "overflow-checks=on",
                        "-o", binary], check=True)
        subprocess.run([binary], check=True, capture_output=True)
        port = self.root / "port"
        report, _ = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        (port / "insert_test.blood").write_text("""
namespace baport
test "insert wide key and value in Rust evaluation order" {
    let cache: Map<(u64, u64), (u64, u64)> = Map.new()
    let trace: u32 = 0
    let base = (5u64, 1099511627776u64)
    assert replace(mut cache, mut trace, base).is_none()
    assert trace == 1234
    let expected = Option<(u64, u64)>.Some((14u64, 1099511627776u64))
    assert (try cache.get((12u64, 1099511627776u64))).ok() == expected
    assert replace(mut cache, mut trace, base) == expected
    assert trace == 12341234
}
""")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=port, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db",
                        self.root / "native.db"], cwd=port, check=True)
        (port / "overflow_test.blood").write_text("""
namespace baport
test "addition overflows before insertion" {
    let cache: Map<(u64, u64), (u64, u64)> = Map.new()
    let trace: u32 = 0
    let ignored = replace(mut cache, mut trace, (std.u64.MAX, std.u64.MAX))
}
""")
        result = subprocess.run(["blood", "test", "--engine", "native", "--db",
                                 self.root / "overflow.db", "overflow_test.blood"],
                                cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("integer_overflow", result.stdout + result.stderr)

    def test_consuming_set_key_and_borrowed_box_receiver(self):
        source = self.root / "storage.rs"
        source.write_text("""
use std::collections::HashSet;

fn seen<'a>(keys: &mut HashSet<&'a str>, key: &'a str) -> bool {
    keys.insert(key) && keys.contains(key)
}

struct Node { next: Option<Box<Node>>, value: u32 }
impl Node {
    fn read(&self) -> u32 { self.value }
    fn child(&self) -> u32 { self.next.as_ref().unwrap().read() }
}

pub fn probe(value: u32) -> u32 {
    let mut keys = HashSet::new();
    let root = Node { next: Some(Box::new(Node { next: None, value })), value: 0 };
    if seen(&mut keys, "shared") && !seen(&mut keys, "shared") {
        root.child()
    } else {
        0
    }
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 32)

    def test_array_from_fn_and_deferred_tuple_bindings(self):
        source = self.root / "array_init.rs"
        source.write_text("""
pub fn accumulate(n: u32) -> u32 {
    let (start, mut next);
    if n & 1 == 0 {
        start = n % 19;
        next = 2;
    } else {
        start = n % 13;
        next = 5;
    }
    let a: [u32; 4] = std::array::from_fn(move |i| {
        next += i as u32 + start;
        next
    });
    a[0] + 2 * a[1] + 3 * a[2] + 4 * a[3] + next
}
pub fn indexed(n: u32) -> u32 {
    let mut calls = 0;
    let values = [n, 2, 1];
    let out: [u32; 3] = core::array::from_fn(|i| {
        calls += 1;
        values[2 - i] ^ calls
    });
    out[0] ^ out[1] ^ out[2] ^ calls
}
pub fn effects(n: &mut usize) -> [usize; 2] {
    std::array::from_fn({ *n += 1; |i| i })
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["translated"], 2)
        self.assertTrue(items["effects"]["todo"])
        self.assertEqual(report["verified_samples"], 64)

    def test_refcell_scalar_getter(self):
        source = self.root / "getter.rs"
        output = self.root / "port"
        source.write_text("""
use std::{cell::{Ref, RefCell}, rc::Rc};
#[derive(Clone, Copy)]
pub struct Point { x: i32 }
pub struct State { value: i32, point: Point, label: String, hidden: Rc<u32> }
pub struct Owner { state: RefCell<State> }
impl Owner {
    pub fn st(&self) -> Ref<'_, State> { self.state.borrow() }
    pub fn read(&self) -> i32 { self.st().value }
    pub fn wide(&self) -> i64 { self.st().value as i64 }
    pub fn direct(&self) -> i32 { self.state.borrow().value }
    pub fn nonzero(&self) -> bool { self.st().value != 0 }
    pub fn point(&self) -> Point { self.st().point }
    pub fn nested(&self) -> i32 { self.state.borrow().point.x }
    pub fn label(&self) -> String { self.st().label.clone() }
    pub fn has_text(&self) -> bool { !self.st().label.is_empty() }
    pub fn includes(&self) -> bool { self.st().label.contains("é") }
    pub fn changed_label(&self) -> String { self.effect().label.clone() }
    pub fn exclusive(&self) -> i32 { self.state.borrow_mut().value }
    pub fn hidden(&self) -> u32 { *self.st().hidden }
    pub fn write(&self) { self.state.borrow_mut().value = 5; }
    pub fn loan(&self) -> std::cell::RefMut<'_, State> { self.state.borrow_mut() }
    pub fn set(&self, value: i32) { self.loan().value = value; }
    #[allow(non_snake_case)]
    pub fn inline(&self, baState: i32) { self.state.borrow_mut().value = baState }
    pub fn forward(&self, n: i32) { self.set(n) }
    pub fn changed_loan(&self) -> std::cell::RefMut<'_, State> { self.write(); self.loan() }
    pub fn indirect(&self, n: i32) { self.changed_loan().value = n; }
    pub fn side_effect(&self, n: i32) { self.state.borrow_mut().value = { self.write(); n }; }
    #[allow(overflowing_literals)]
    pub fn overflow(&self) { self.state.borrow_mut().value = 4294967296; }
    pub fn effect(&self) -> Ref<'_, State> { self.write(); self.state.borrow() }
    pub fn changed(&self) -> i32 { self.effect().value }
}
""")
        _, items = self.translate(source, output)
        for name, mode in (("st", "Shared"), ("loan", "Mut")):
            getter = items["Owner_" + name]
            self.assertIsNone(getter["todo"])
            service, = getter["needs"]
            self.assertRegex(service, rf"^BaGetCellGuard{mode}\w+$")
        for name in ("hidden", "effect", "changed", "changed_label", "exclusive",
                     "forward", "indirect", "side_effect", "overflow"):
            self.assertTrue(items["Owner_" + name]["todo"])
        runner = self.root / "oracle.rs"
        runner.write_text("""
include!("getter.rs");
fn main() {
    for value in [-17, 0, i32::MAX] {
        let x = !value;
        let label = if value == 0 { "" } else { "café" };
        let o = Owner { state: RefCell::new(State { value, point: Point { x }, label: label.into(), hidden: Rc::new(7) }) };
        println!("test \\"read {value}\\" {{");
        println!("    let o = OwnerView {{ state: .Some(StateView {{ value: {value}, point: Point {{ x: {x} }}, label: {label:?} }}) }}");
        let _shared = o.st();
        println!("    assert Owner_label(o) == {:?}", o.label());
        println!("    assert Owner_has_text(o) == {}", o.has_text());
        println!("    assert Owner_includes(o) == {}", o.includes());
        println!("    assert Owner_read(o) == {}", o.read());
        println!("    assert Owner_direct(o) == {}", o.direct());
        println!("    assert Owner_nonzero(o) == {}", o.nonzero());
        println!("    assert Owner_point(o).x == {}", o.point().x);
        println!("    assert Owner_nested(o) == {}", o.nested());
        println!("    assert Owner_wide(o) == {}", o.wide());
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| o.set(10))).is_err());
        drop(_shared);
        o.write();
        println!("    Owner_write(mut o)");
        println!("    assert Owner_read(o) == {}", o.read());
        o.set(x);
        println!("    Owner_set(mut o, {x})");
        println!("    assert Owner_read(o) == {}", o.read());
        o.inline(value);
        println!("    Owner_inline(mut o, {value})");
        println!("    assert Owner_read(o) == {}", o.read());
        println!("    assert Owner_nested(o) == {}\\n}}", o.nested());
        let _exclusive = o.state.borrow_mut();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| o.read())).is_err());
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, runner, "-o", binary], check=True)
        cases = subprocess.run([binary], text=True, capture_output=True, check=True).stdout
        (output / "getter_test.blood").write_text("namespace baport\n" + cases)
        (output / "conflict_test.blood").write_text("""
namespace baport
test "conflicting borrow" {
    let value = Owner_read(OwnerView { state: .None })
    assert value == value
}
test "conflicting writer" {
    let owner = OwnerView { state: .None }
    Owner_set(mut owner, 10)
}
""")
        reads = subprocess.run(
            ["blood", "test", "getter_test.blood", "--engine", "native"],
            cwd=output, text=True, capture_output=True,
        )
        self.assertEqual(reads.returncode, 0, reads.stdout + reads.stderr)
        self.assertIn("passed=3", reads.stdout + reads.stderr)
        trap = subprocess.run(
            ["blood", "test", "conflicting borrow", "--engine", "native"],
            cwd=output, capture_output=True, text=True,
        )
        self.assertNotEqual(trap.returncode, 0)
        self.assertIn("blood trap:", trap.stderr + trap.stdout)
        trap = subprocess.run(
            ["blood", "test", "conflicting writer", "--engine", "native"],
            cwd=output, capture_output=True, text=True,
        )
        self.assertNotEqual(trap.returncode, 0)
        self.assertIn("blood trap:", trap.stderr + trap.stdout)

    def test_recursive_phantom_id(self):
        source = self.root / "markers.rs"
        output = self.root / "port"
        source.write_text("""
use std::marker::PhantomData;
pub struct Id<T> { raw: u32, marker: PhantomData<fn() -> T> }
impl<T> Copy for Id<T> {}
impl<T> Clone for Id<T> { fn clone(&self) -> Self { *self } }
pub struct Node { next: Id<Node>, value: u32 }
pub struct Edge { other: Id<Edge> }
pub struct Pair<T> { item: T, marker: PhantomData<T> }
pub fn raw<T>(id: Id<T>) -> u32 { id.raw }
pub fn read(n: &Node) -> u32 { n.next.raw ^ n.value }
pub fn check(x: u32) -> u32 {
    let n = Node { next: Id { raw: x, marker: PhantomData }, value: 3 };
    read(&n)
}
pub fn pair(p: &Pair<Node>) -> u32 { p.item.value }
""")
        report, _ = self.translate(source, output, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["check"])
        (output / "markers_test.blood").write_text("""
namespace baport
test "phantom parameters remain distinct from stored data" {
    let id = Id<BaMarker_Node> { raw: 37, marker: () }
    let other = Id<BaMarker_Edge> { raw: 8, marker: () }
    assert raw<BaMarker_Node>(id) == 37
    assert raw<BaMarker_Edge>(other) == 8
    let n = Node { next: id, value: 6 }
    assert pair(Pair<Node> { item: n, marker: () }) == 6
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=output, check=True)

    def test_shared_generic_index_snapshot(self):
        source = self.root / "arena.rs"
        source.write_text("""
pub struct Entry { data: Vec<i32> }
pub struct Table<T> { items: Vec<T> }
impl<T> Table<T> {
    pub fn get(&self, at: usize) -> &T { &self.items[at] }
}
impl<T> std::ops::Index<usize> for Table<T> {
    type Output = T;
    fn index(&self, at: usize) -> &T { self.get(at) }
}
pub fn read(table: &Table<Entry>, i: usize) -> i32 { table[i].data[0] }
pub fn probe(a: i32, b: i32) -> i32 {
    let mut table = Table { items: vec![Entry { data: vec![a] }, Entry { data: vec![b] }] };
    let first = read(&table, 0);
    table.items[0].data[0] = b;
    first ^ table[0].data[0] ^ table.get(1).data[0].rotate_left(7)
}

pub struct State { value: std::cell::Cell<i32> }
pub fn unsound(t: &Table<State>) -> i32 { t[0].value.get() }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertTrue(items["unsound"]["todo"])
        (port / "arena_test.blood").write_text("""namespace baport
test "shared generic reads and snapshots" {
    let table: Table<i32> = Table<i32> { items: [7, 19] }
    assert Table_T__index<i32>(table, 1) == 19
    assert Table_T__get<i32>(table, 0) == 7
    let entries: Table<Entry> = Table<Entry> { items: [Entry { data: [5] }] }
    let copy = Table_T__index__Entry(entries, 0)
    copy.data[0] = 11
    assert read(entries, 0) == 5
    assert copy.data[0] == 11
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)

    def test_integer_heap(self):
        source = self.root / "heap.rs"
        source.write_text("""
use std::collections::BinaryHeap;
struct Queue { heap: BinaryHeap<i64> }
impl Queue {
    fn next(&mut self) -> Option<i64> {
        let value = self.heap.pop()?;
        while self.heap.peek() == Some(&value) { self.heap.pop(); }
        Some(value)
    }
}
pub fn priorities(a: i64, b: i64) -> i64 {
    let mut q = Queue { heap: BinaryHeap::new() };
    let mut calls = 0i64;
    q.heap.push({ calls += 1; a });
    q.heap.push(b);
    q.heap.push(a);
    q.heap.push(-1);
    q.heap.push(0);
    q.heap.push(b);
    q.heap.push(3);
    let mut out = calls ^ (q.heap.len() as i64);
    while let Some(v) = q.next() {
        out = out.rotate_left(7) ^ v;
    }
    q.heap.push(b);
    q.heap.clear();
    if q.heap.is_empty() && q.next().is_none() { out } else { 0 }
}
pub fn custom(q: &mut BinaryHeap<std::cmp::Reverse<u32>>) { q.pop(); }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["priorities"], items)
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["custom"]["todo"])

    def test_local_compound_assignment_order(self):
        source = self.root / "compound.rs"
        source.write_text("""
struct Acc { value: i32 }
impl std::ops::AddAssign<i32> for Acc {
    fn add_assign(&mut self, operand: i32) {
        self.value = self.value.wrapping_mul(3) ^ operand;
    }
}
pub fn probe(x: i32) -> i32 {
    let mut entries = [Acc { value: x }, Acc { value: !x }];
    let mut index = 0usize;
    entries[{ index += 1; index }] += { let v = index as i32; index = 0; v };
    entries[0].value ^ entries[1].value.rotate_left(3) ^ index as i32
}
""")
        report, _ = self.translate(source, self.root / "compound", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["probe"])

    def test_optional_field_loan(self):
        source = self.root / "optional.rs"
        source.write_text("""
pub struct Entry { value: i32 }
pub struct Table { entry: Option<Box<Entry>> }
fn increment(entry: &mut Entry, fail: bool) -> Result<i32, i32> {
    entry.value ^= 5;
    if fail { return Err(1); }
    Ok(entry.value)
}
impl Table {
    pub fn entry(&mut self) -> &mut Entry {
        self.entry.as_deref_mut().expect("missing")
    }
    fn direct(&mut self, fail: bool) -> Result<i32, i32> {
        let mask = self.entry.as_deref().unwrap().value.rotate_left(2);
        let slot = self.entry.as_deref_mut().expect("missing");
        slot.value ^= mask;
        increment(slot, fail)
    }
    fn update(&mut self, fail: bool) -> Result<i32, i32> {
        self.entry().value ^= 17;
        let slot = self.entry();
        let before = increment(slot, fail)?;
        return Ok({ slot.value ^= 12; before });
    }
    pub fn later(&mut self) -> i32 {
        let slot = self.entry();
        slot.value = 7;
        self.entry.as_deref().unwrap().value
    }
    pub fn effect(&mut self, text: &str) -> &mut Entry {
        self.entry.as_deref_mut().expect(text)
    }
}
pub fn verify(x: i32, flag: i32) -> i32 {
    let fail = flag < 0;
    let mut table = Table { entry: Some(Box::new(Entry { value: x })) };
    let first = table.direct(fail).unwrap_or(1);
    let result = table.update(fail).unwrap_or(0);
    first ^ table.entry.as_deref().unwrap().value ^ result.rotate_left(7)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["verify"])
        self.assertTrue(items["Table_later"]["todo"])
        self.assertTrue(items["Table_effect"]["todo"])

    def test_indexed_mutable_loans(self):
        source = self.root / "indexed.rs"
        source.write_text("""
use std::collections::HashMap;
pub struct Entry { value: i32, name: String }
impl Entry { pub fn put(&mut self, v: i32) { self.value = v; } }
pub struct Store {
    entries: Vec<Entry>, other: Vec<Entry>,
    names: HashMap<String, usize>, alternatives: HashMap<String, usize>,
}
impl Store {
    pub fn lookup(&mut self, key: &str) -> Option<&mut Entry> {
        if let Some(&i) = self.names.get(key) {
            return Some(&mut self.entries[i]);
        }
        match self.alternatives.get(key) {
            Some(&i) => Some(&mut self.other[i]),
            None => None,
        }
    }
    pub fn required(&mut self, key: &str) -> &mut Entry {
        self.lookup(key).unwrap_or_else(|| panic!("missing {key}"))
    }
    pub fn change(&mut self, key: &str, v: i32) {
        self.required(key).put(v)
    }
    pub fn at(&mut self, i: usize) -> &mut Entry { &mut self.entries[i] }
    pub fn change_at(&mut self, i: usize, v: i32) { self.at(i).put(v); }
    fn touch(&mut self, fail: bool) -> Result<i32, i32> {
        self.at(0).value = 12;
        if fail { return Err(1); }
        return Ok({ self.at(0).value += 2; self.entries[0].value });
    }
    fn propagate(&mut self, fail: bool) -> Result<(), i32> {
        self.at(1).value = self.touch(fail)?;
        Ok(())
    }
}

pub fn exercise(v: i32) -> i32 {
    let mut s = Store {
        entries: vec![Entry { value: 1, name: String::new() }, Entry { value: 2, name: String::new() }],
        other: vec![Entry { value: 3, name: String::new() }],
        names: HashMap::new(), alternatives: HashMap::new(),
    };
    s.names.insert(String::from("b"), 1);
    s.alternatives.insert(String::from("b"), 0);
    s.alternatives.insert(String::from("c"), 0);
    s.change("b", v);
    if s.other[0].value != 3 { return 0; }
    match s.lookup("missing") {
        Some(_entry) => return 1,
        None => (),
    }
    s.change("c", 5);
    match s.lookup("c") {
        Some(entry) => entry.put(7),
        None => return 2,
    }
    s.change_at(0, 9);
    let mut index: usize;
    s.at({ let i = index; index += 1; i }).value = { index = 1; v };
    if index != 2 || s.entries[1].value != v || s.entries[0].value != 9 { return 3; }
    s.at({ index -= 1; index }).value ^= { index = 1; 7 };
    if index != 0 || s.entries[0].value != 14 { return 4; }
    s.required("c").value = s.entries[0].value;
    if s.other[0].value != 14 { return 5; }
    if s.propagate(true).is_ok() || s.entries[0].value != 12 || s.entries[1].value != v { return 6; }
    if s.propagate(false).is_err() || s.entries[0].value != 14 || s.entries[1].value != 14 { return 7; }
    v
}
fn two<'a>(x: &'a mut Vec<Entry>, y: &'a mut Vec<Entry>, n: usize) -> &'a mut Entry {
    if n == 0 { return &mut x[n]; }
    &mut y[n]
}
fn mixed(s: &mut Store, i: usize) -> &mut Entry {
    if i == 0 { return s.other.first_mut().unwrap(); }
    &mut s.entries[i]
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["exercise"])
        self.assertTrue(items["two"]["todo"])
        self.assertTrue(items["mixed"]["todo"])

    def test_refmut_writeback_field_of_enum_payload(self):
        source = self.root / "field_writeback.rs"
        source.write_text("""
struct Flag { value: bool, default: bool }
enum Kind { Flag(Flag), Text(String) }
struct Setting { kind: Kind, name: String }
impl Setting {
    fn set(&mut self, value: bool) {
        match &mut self.kind {
            Kind::Flag(flag) => flag.value = value,
            _ => panic!("wrong setting {}", self.name),
        }
    }
}
pub fn update(x: u32) -> u32 {
    let mut s = Setting {
        kind: Kind::Flag(Flag { value: false, default: true }),
        name: String::new(),
    };
    s.set(x > 7);
    match &s.kind {
        Kind::Flag(flag) => (flag.value as u32) + 2 * (flag.default as u32),
        _ => 0,
    }
}
fn escape(s: &mut Setting) -> &mut bool {
    match &mut s.kind { Kind::Flag(flag) => &mut flag.value, _ => panic!() }
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["update"])
        self.assertTrue(items["escape"]["todo"])

    def test_refmut_writeback_reread_after_match(self):
        source = self.root / "writeback.rs"
        source.write_text("""
enum Exp {
    Shifted(u32),
    NoShift(()),
}

pub fn upd(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    if x > 100 {
        match top {
            Exp::Shifted(ref mut v) => {
                *v = x.wrapping_add(5);
                *v = (*v).wrapping_sub(3);
            }
            Exp::NoShift(()) => {}
        }
    }
    match top {
        Exp::Shifted(v) => v,
        Exp::NoShift(()) => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["upd"])
        self.assertFalse(functions["upd"].get("todo"))

    def test_writeback_tail_slices_and_panics(self):
        source = self.root / "tails.rs"
        source.write_text("""
use std::collections::BTreeMap;
enum Exp { Shifted(u32), NoShift(()) }
fn value(e: Exp) -> u32 { match e { Exp::Shifted(v) => v, Exp::NoShift(()) => 0 } }
pub fn unit_tail(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    match top { Exp::Shifted(ref mut v) => { *v ^= 5; *v = (*v).wrapping_mul(3) } Exp::NoShift(()) => {} }
    value(top)
}
pub fn value_tail(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    let y = match top {
        Exp::Shifted(ref mut v) => { *v ^= 5; { *v = (*v).wrapping_add(9); *v ^ 1 } }
        Exp::NoShift(()) => 0,
    };
    value(top) ^ y.rotate_left(7)
}
const ALL: &[u32] = &[10, 20, 30, 40, 50];
const TAIL: &[u32] = ALL.split_at(2).1;
pub fn slices(x: u32) -> u32 { TAIL[(x % 3) as usize] + ALL[(x % 5) as usize] }
pub fn element(x: u32) -> u32 { let a = [3u32, 5, 8, 13]; *a.get((x % 4) as usize).unwrap() }
pub fn lookup(m: &BTreeMap<usize, u32>) -> u32 { *m.get(&1).unwrap() }
fn bump(n: &mut u32) -> u32 { *n += 1; *n }
pub fn formatted(x: u32) -> u32 { let mut n = x; if x == 7 { panic!("{}", bump(&mut n)) } n }
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["unit_tail", "value_tail", "slices", "element"]
        )
        self.assertFalse(functions["lookup"].get("todo"))
        self.assertTrue(functions["formatted"]["todo"])
        (out := self.root / "port" / "lookup_test.blood").write_text("""
namespace baport
test "Map lookup" {
    let m: Vec<(u64, u32)> = [(0, 9), (1, 42), (2, 7)]
    assert lookup(m) == 42
}
""")
        subprocess.run(["blood", "test"], cwd=self.root / "port", check=True)

    def test_mutable_slice_accessors_write_original_places(self):
        source = self.root / "mutable_slices.rs"
        source.write_text("""
pub fn direct_accessors(x: u32) -> u32 {
    let first = (x % 100) + 1;
    let mut xs = vec![first, 3, 5];
    *xs.first_mut().unwrap() += 2;
    let at = (x % 3) as usize;
    *xs.get_mut(at).unwrap() += 7;
    if *xs.get_mut(1).unwrap() == 3 {
        *xs.last_mut().unwrap() ^= 9;
    }
    xs[0] + (10 * xs[1]) + (100 * xs[2])
}

pub fn alias_index_is_snapshot(x: u32) -> u32 {
    let mut xs = vec![10u32, 20, 30];
    let mut at = (x % 3) as usize;
    let slot = xs.get_mut(at).unwrap();
    at = if at == 2 { 0 } else { 2 };
    *slot += (x % 5) + 1;
    xs[0] + (10 * xs[1]) + (100 * xs[2])
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["direct_accessors", "alias_index_is_snapshot"]
        )
        self.assertIsNone(functions["direct_accessors"]["todo"])
        self.assertIsNone(functions["alias_index_is_snapshot"]["todo"])

    def test_computed_mutable_slice_index_writes_through(self):
        source = self.root / "computed_mutable_slice.rs"
        source.write_text("""
pub fn computed_index(x: u32) -> u32 {
    let mut xs = vec![10u32, 20, 30];
    *xs.get_mut((x % 3) as usize).unwrap() += 1;
    xs[0] + xs[1] + xs[2]
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIsNone(functions["computed_index"]["todo"])
        self.assertIn("computed_index", report["verified_symbols"])

    def test_mutable_slice_views_escape_and_write_through(self):
        source = self.root / "mutable_slice_views.rs"
        source.write_text("""
pub struct W { data: Vec<u8> }
impl W {
    pub fn data_mut(&mut self) -> &mut [u8] { &mut self.data[..] }
    pub fn asmut(&mut self) -> &mut [u8] { self.data.as_mut() }
}
fn id_mut<'a>(x: &'a mut [u8]) -> &'a mut [u8] { x }
fn choose<'a>(x: &'a mut [u8], yes: bool) -> &'a mut [u8] {
    if yes { &mut x[..2] } else { &mut x[1..] }
}
fn opt_tail<'a>(x: &'a mut [u8], yes: bool) -> Option<&'a mut [u8]> {
    if yes { Some(&mut x[1..]) } else { None }
}
pub fn views(n: u32) -> u64 {
    let mut w = W { data: vec![1, 2, 3] };
    w.asmut()[(n % 3) as usize] += 4;
    {
        let x = w.data_mut();
        x[0] += (n % 2) as u8;
    }
    id_mut(&mut w.data)[1] += 2;
    choose(&mut w.data, n % 2 == 0)[0] += 3;
    if let Some(x) = opt_tail(&mut w.data, n % 3 != 0) { x[0] += 5; }
    w.data.iter().map(|&x| x as u64).sum()
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["views"])
        for name in ["W_data_mut", "W_asmut", "id_mut", "choose", "opt_tail", "views"]:
            self.assertIsNone(functions[name]["todo"])

    def test_mutable_struct_destructuring_writes_disjoint_fields(self):
        source = self.root / "mutable_struct_destructuring.rs"
        source.write_text("""
pub struct Pair { a: u32, b: u32 }
impl Pair {
    pub fn bump(&mut self, x: u32) {
        let Self { a, b } = self;
        *a += x;
        *b += *a;
    }
}
pub fn run(x: u32) -> u32 {
    let mut p = Pair { a: x % 10, b: 3 };
    p.bump(x % 5);
    p.a + 10 * p.b
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertIsNone(functions["Pair_bump"]["todo"])
        self.assertIsNone(functions["run"]["todo"])

    def test_mutable_vector_output_stays_todo(self):
        source = self.root / "mutable_vector_output.rs"
        source.write_text("""
pub fn relu(array: &mut Vec<f32>) -> &mut Vec<f32> {
    for value in &mut *array {
        if value <= &mut 0. {
            *value = 0.;
        }
    }
    array
}
fn optv<'a>(x: &'a mut Vec<u8>, yes: bool) -> Option<&'a mut Vec<u8>> {
    if yes { Some(x) } else { None }
}
pub fn vector_views(n: u32) -> u64 {
    let mut xs = vec![1.0, -2.0, n as f32];
    relu(&mut xs);
    let mut ys = vec![1u8, 2];
    if let Some(x) = optv(&mut ys, n % 2 == 0) { x[0] = 9; }
    (xs[0] as u64) + (xs[1] as u64) + ys[0] as u64
}
""")
        _, functions = self.translate(source, self.root / "port")
        self.assertIsNone(functions["relu"]["todo"])
        self.assertEqual(functions["optv"]["todo"], "mutable loan projection")
        self.assertIsNotNone(functions["vector_views"]["todo"])

    def test_mutable_unit_views_write_original_elements(self):
        source = self.root / "mutable_unit_views.rs"
        source.write_text("""
use std::ops::{Index, IndexMut};
pub struct Px(pub Vec<u8>);
impl Index<usize> for Px {
    type Output = u8;
    fn index(&self, index: usize) -> &u8 { &self.0[index] }
}
impl IndexMut<usize> for Px {
    fn index_mut(&mut self, index: usize) -> &mut u8 { &mut self.0[index] }
}
pub fn unit_views(n: u32) -> u64 {
    let mut px = Px(vec![1, 2, 3]);
    let at = (n % 3) as usize;
    *px.index_mut(at) += (n % 5) as u8;
    *px.index_mut((at + 1) % 3) = 9;
    px.0.iter().map(|&x| x as u64).sum()
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["unit_views"])
        self.assertIsNone(functions["Px_index_mut"]["todo"])

    def test_mutable_unit_view_requires_contiguous_storage(self):
        source = self.root / "mutable_unit_negative.rs"
        source.write_text("""
pub fn scalar_escape(x: &mut u8) -> &mut u8 { x }
pub struct G<T: Copy>(pub [T; 3]);
impl<T: Copy> std::ops::Index<usize> for G<T> {
    type Output = T;
    fn index(&self, index: usize) -> &T { &self.0[index] }
}
impl<T: Copy> std::ops::IndexMut<usize> for G<T> {
    fn index_mut(&mut self, index: usize) -> &mut T { &mut self.0[index] }
}
pub struct Px(pub [u8; 3]);
impl std::ops::Index<usize> for Px {
    type Output = u8;
    fn index(&self, index: usize) -> &u8 { &self.0[index] }
}
impl std::ops::IndexMut<usize> for Px {
    fn index_mut(&mut self, index: usize) -> &mut u8 { &mut self.0[index] }
}
""")
        _, functions = self.translate(source, self.root / "port")
        self.assertEqual(functions["scalar_escape"]["todo"], "mutable unit view source")
        self.assertEqual(functions["Px_index_mut"]["todo"], "mutable unit view storage")
        self.assertIsNone(functions["G_T__index_mut"]["todo"])

    def test_mutable_tuple_pattern_aliases_rotate_in_place(self):
        source = self.root / "mutable_tuple_pattern.rs"
        source.write_text("""
pub fn shift2(t: &mut (u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b) = t;
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}
pub fn rotate_probe(n: u32) -> u64 {
    let mut pair = (n as u64 % 7 + 1, n as u64 % 5 + 20);
    shift2(&mut pair, n as u64 % 11 + 30);
    pair.0 * 100 + pair.1
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["rotate_probe"])
        self.assertIsNone(functions["shift2"]["todo"])

    def test_mutable_vector_iterator_accumulators(self):
        source = self.root / "mutable_accumulators.rs"
        source.write_text("""
pub fn vector_accumulator(x: u32) -> u32 {
    let x = x % 7;
    let seed = vec![0, 0, 0, 0];
    let out = (1..=3).fold(seed, |mut acc, at| {
        acc[at] = acc[at - 1] + x + (at as u32);
        acc
    });
    out[3]
}

pub fn nested_vector_accumulator(x: u32) -> u32 {
    let x = x % 7;
    let seed = vec![vec![x], vec![x]];
    let matrix = (0..=1).fold(seed, |mut matrix, row| {
        matrix[row][0] += row as u32;
        matrix
    });
    matrix[0][0] + (10 * matrix[1][0])
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["vector_accumulator", "nested_vector_accumulator"]
        )
        self.assertIsNone(functions["vector_accumulator"]["todo"])
        self.assertIsNone(functions["nested_vector_accumulator"]["todo"])

    def test_static_ord_associated_functions(self):
        source = self.root / "static_ord.rs"
        source.write_text("""
pub fn static_unsigned_max(x: u32, y: u32) -> u32 {
    usize::max((x % 100) as usize, (y % 100) as usize) as u32
}

pub fn static_signed_min(x: i32, y: i32) -> i32 {
    i64::min((x as i64) - 50, (y as i64) + 25) as i32
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["static_unsigned_max", "static_signed_min"]
        )
        self.assertIsNone(functions["static_unsigned_max"]["todo"])
        self.assertIsNone(functions["static_signed_min"]["todo"])

    def test_option_as_mut_writes_original_field(self):
        source = self.root / "option_as_mut.rs"
        source.write_text("""
pub struct Limits { max_alloc: Option<u64> }

fn reserve_slot(slot: &mut Limits, amount: u64) -> bool {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        if *max_alloc < amount {
            return false;
        }
        *max_alloc -= amount;
    }
    true
}

fn free_slot(slot: &mut Limits, amount: u64) {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        *max_alloc = max_alloc.saturating_add(amount);
    }
}

fn decrement_then_fail(slot: &mut Limits, amount: u64) -> bool {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        *max_alloc = max_alloc.saturating_sub(amount);
        return false;
    }
    true
}

pub fn reserve_then_read(x: u32, amount: u32) -> u64 {
    let mut slot = Limits {
        max_alloc: if x % 5 == 0 { None } else { Some((x % 100) as u64 + 1) },
    };
    let ok = reserve_slot(&mut slot, (amount % 120) as u64);
    let left = slot.max_alloc.unwrap_or(999);
    left + if ok { 1000 } else { 0 }
}

pub fn free_then_read(x: u32, amount: u32) -> u64 {
    let mut slot = Limits {
        max_alloc: if x % 4 == 0 { None } else { Some((x % 100) as u64) },
    };
    free_slot(&mut slot, (amount % 200) as u64);
    slot.max_alloc.unwrap_or(999)
}

pub fn early_return_after_write(x: u32, amount: u32) -> u64 {
    let mut slot = Limits {
        max_alloc: if x % 4 == 0 { None } else { Some((x % 100) as u64 + 1) },
    };
    let ok = decrement_then_fail(&mut slot, (amount % 200) as u64);
    slot.max_alloc.unwrap_or(999) + if ok { 1000 } else { 0 }
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["reserve_then_read", "free_then_read", "early_return_after_write"],
        )
        self.assertIsNone(functions["reserve_then_read"]["todo"])
        self.assertIsNone(functions["free_then_read"]["todo"])
        self.assertIsNone(functions["early_return_after_write"]["todo"])

    def test_option_as_mut_rejects_alias_escape(self):
        source = self.root / "option_as_mut_escape.rs"
        source.write_text("""
pub struct Limits { max_alloc: Option<u64> }

pub fn reborrowed(slot: &mut Limits) -> bool {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        let alias = max_alloc;
        *alias == 0
    } else {
        false
    }
}

pub fn original_read(slot: &mut Limits) -> u64 {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        *max_alloc + slot.max_alloc.unwrap_or(0)
    } else {
        0
    }
}

pub fn closure_capture(slot: &mut Limits) -> bool {
    if let Some(max_alloc) = slot.max_alloc.as_mut() {
        [1].iter().any(|_| *max_alloc == 0)
    } else {
        false
    }
}
""")
        report, functions = self.translate(source, self.root / "port")
        self.assertEqual(report["translated"], 0)
        self.assertEqual(report["blocked"], 3)
        self.assertEqual(
            {name: functions[name]["todo"] for name in functions},
            {
                "reborrowed": "unsafe Option::as_mut alias use",
                "original_read": "unsafe Option::as_mut alias use",
                "closure_capture": "unsafe Option::as_mut alias use",
            },
        )

    def test_box_mutation_methods_option_writebacks_and_replacement(self):
        source = self.root / "box_mutations.rs"
        source.write_text("""
struct Node { value: u64, next: Option<Box<Node>> }
impl Node {
    fn bump(&mut self, x: u64) -> u64 { self.value += x; self.value }
}
fn leaf(value: u64) -> Node { Node { value, next: None } }
fn mutate_and_return(mut b: Box<Node>, x: u64) -> Box<Node> { b.bump(x); b }
fn replace_param(b: &mut Box<Node>, x: u64) { **b = leaf(x) }
fn choose(flag: bool) -> Option<u64> { if flag { None } else { Some(7) } }
fn mutate_child(n: &mut Node, x: u64, fail: bool) -> Option<u64> {
    if let Some(child) = n.next.as_mut() {
        child.bump(x);
        let extra = choose(fail)?;
        return Some(child.value + extra);
    }
    Some(0)
}
fn break_child(n: &mut Node, x: u64) -> u64 {
    if let Some(child) = n.next.as_mut() {
        child.bump(x);
        for i in 0..4u64 {
            if i == x % 3 { break; }
        }
    }
    n.value + match n.next.as_ref() { Some(child) => child.value, None => 0 }
}
pub fn box_mutations(x: u32) -> u64 {
    let mut n = Node { value: x as u64, next: Some(Box::new(leaf(1))) };
    let fail = x % 5 == 0;
    let early = mutate_child(&mut n, (x % 7) as u64 + 1, fail).unwrap_or(1000);
    let after = match n.next { Some(child) => child.value, None => 0 };
    let mut m = Node { value: 2, next: Some(Box::new(leaf(3))) };
    let looped = break_child(&mut m, x as u64);
    let mut r = Box::new(leaf(x as u64));
    *r = leaf((x as u64) + 10);
    replace_param(&mut r, (x as u64) + 20);
    let returned = mutate_and_return(Box::new(leaf(1)), x as u64);
    early + 10 * after + 100 * looped + 1000 * r.value + 10_000 * returned.value
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["box_mutations"])
        for name in ["Node_bump", "mutate_and_return", "replace_param", "mutate_child", "break_child", "box_mutations"]:
            self.assertIsNone(functions[name]["todo"])
        blood = (self.root / "port" / "module.blood").read_text()
        blood += (self.root / "port" / "port.blood").read_text()
        self.assertIn(".take()", blood)
        self.assertIn("defer", blood)
        self.assertIn("std.mem.replace", blood)
        self.assertIn(".set(move baBoxRhs", blood)

    def test_postorder_branch_and_generic_map_field(self):
        source = self.root / "table.rs"
        source.write_text("""
use std::{borrow::Borrow, cell::Cell, collections::BTreeMap};
pub struct Branch<T> {
    pub a: Option<Box<Branch<T>>>,
    pub b: Option<Box<Branch<T>>>,
    pub mark: Option<T>,
    pub weight: u32,
}
pub struct Table<T> {
    pub values: BTreeMap<T, u32>,
    pub tree: Branch<T>,
}
pub fn read<T: Ord + Copy>(table: &Table<T>, key: &T) -> u32 {
    table.values[key]
}
pub fn direct(t: &Table<u32>, key: u32) -> u32 { read(t, &key) }
pub fn outer(t: &Table<u32>, key: u32) -> u32 { direct(t, key) }
pub fn build<T: Copy>(x: T, y: T) -> Branch<T> {
    let a = Branch { a: None, b: None, mark: Some(x), weight: 1 };
    let b = Branch { a: None, b: None, mark: Some(y), weight: 2 };
    let parent = Branch { a: Some(Box::new(a)), b: Some(Box::new(b)), mark: None, weight: 3 };
    Branch { a: Some(Box::new(parent)), b: None, mark: None, weight: 4 }
}
pub fn visit<T: Copy>(root: &Option<Box<Branch<T>>>, out: &mut Vec<(Option<T>, u32)>) {
    if let Some(n) = root {
        visit(&n.a, out);
        visit(&n.b, out);
        out.push((n.mark, n.weight));
    }
}
pub fn walk<T: Copy>(root: &Branch<T>, out: &mut Vec<(Option<T>, u32)>) {
    visit(&root.a, out);
    visit(&root.b, out);
}
pub fn leftmost<T: Copy>(node: &Branch<T>) -> T {
    match node.mark {
        Some(item) => item,
        None => leftmost(node.a.as_ref().unwrap()),
    }
}
pub fn first(node: &Branch<u32>) -> u32 { leftmost(node) }
pub fn relay(node: &Branch<u32>) -> u32 { first(node) }
pub fn follow<T: Copy>(table: &Table<T>, steps: &[bool]) -> Option<Vec<T>> {
    let mut cursor = &table.tree;
    let mut out = Vec::new();
    for &right in steps {
        if let Some(value) = cursor.mark {
            out.push(value);
            cursor = &table.tree;
        }
        cursor = if right { cursor.b.as_ref()? } else { cursor.a.as_ref()? };
    }
    out.push(cursor.mark?);
    Some(out)
}
pub fn route(t: &Table<u32>, steps: &[bool]) -> Option<Vec<u32>> { follow(t, steps) }
pub fn reroute(t: &Table<u32>, steps: &[bool]) -> Option<Vec<u32>> { route(t, steps) }
pub fn shared<'a>(t: &Table<&'a Cell<u32>>) -> Option<Vec<&'a Cell<u32>>> {
    follow(t, &[false, false])
}
pub fn retain(t: &Table<u32>) -> Option<&Branch<u32>> {
    let mut cursor = &t.tree;
    cursor = cursor.a.as_ref()?;
    Some(cursor)
}
pub fn observe(t: &Table<u32>, f: fn(&Branch<u32>) -> bool) -> Option<bool> {
    let mut cursor = &t.tree;
    cursor = cursor.a.as_ref()?;
    Some(f(cursor))
}
pub fn escaped<T>(node: &Branch<T>) -> &Branch<T> { node.a.as_ref().unwrap() }
pub fn interior<'a>(node: &Branch<&'a Cell<u32>>) -> u32 { leftmost(node).get() }
pub fn temporary(make: fn() -> Branch<u32>) -> u32 { first(make().a.as_ref().unwrap()) }
pub fn query<T: Ord + Borrow<u32>>(t: &Table<T>, key: &u32) -> u32 { t.values[key] }
pub struct Interior<T> { pub values: BTreeMap<T, Cell<u32>> }
pub fn mutate<T: Ord>(t: &Interior<T>, key: &T) { t.values[key].set(5); }
pub struct Alias<'a,T> { pub values: &'a BTreeMap<T, u32> }
pub fn alias<T: Ord>(t: &Alias<T>, key: &T) -> u32 { t.values[key] }
pub fn project<T: Ord>(get: fn() -> Table<T>, key: &T) -> u32 { get().values[key] }
""")
        port = self.root / "table"
        _, functions = self.translate(source, port)
        self.assertEqual({name for name, f in functions.items() if f["todo"]},
                         {"query", "mutate", "alias", "project", "escaped", "interior", "temporary",
                          "shared", "retain", "observe"})
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    for x in [0, 5, u32::MAX] {
        for y in [0, 8, u32::MAX] {
            let table = Table {
                values: BTreeMap::from([(0, x), (11, y), (22, x ^ y)]),
                tree: build(x, y),
            };
            let mut out = Vec::new();
            walk(&table.tree, &mut out);
            assert_eq!(out, [(Some(x), 1), (Some(y), 2), (None, 3)]);
            assert_eq!(relay(&table.tree), x);
            assert_eq!(reroute(&table, &[false, true, false, false]), Some(vec![y, x]));
            assert_eq!(route(&table, &[true]), None);
            assert_eq!(follow(&table, &[false]), None);
            println!("{x} {y} {} {} {}", outer(&table, 0), outer(&table, 11), outer(&table, 22));
        }
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        cases = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(cases), 9)
        lines = ["namespace baport"]
        for case in cases:
            x, y, first, second, last = case.split()
            lines.append(f"""
test "postorder {x} {y}" {{
    let tree = build<u32>({x}, {y})
    assert leftmost<u32>(tree) == {x}
    assert leftmost__u32(tree) == {x}
    assert first(tree) == {x}
    assert relay(tree) == {x}
    let out: Vec<(Option<u32>, u32)> = []
    walk<u32>(tree, mut out)
    assert out.len() == 3
    assert out[0].0 == .Some({x}) && out[0].1 == 1
    assert out[1].0 == .Some({y}) && out[1].1 == 2
    assert out[2].0.is_none() && out[2].1 == 3
    let t = Table<u32> {{ tree: move tree, values: [(0, {x}), (11, {y}), (22, {x}u32 ^ {y}u32)] }}
    let steps: Vec<bool> = [false, true, false, false]
    let expected: Option<Vec<u32>> = .Some([{y}, {x}])
    assert follow<u32>(t, steps) == expected
    assert follow__u32(t, steps) == expected
    assert route(t, steps) == expected
    assert reroute(t, steps) == expected
    assert route(t, [true]) is .None
    assert follow<u32>(t, [false]) is .None
    assert read<u32>(t, 0) == {first}
    assert read__u32(t, 11) == {second}
    assert direct(t, 22) == {last}
    assert outer(t, 0) == {first}
}}""")
        (port / "table_test.blood").write_text("\n".join(lines) + "\n")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "table.db"],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("picked=9 executed=9 passed=9 failed=0 skipped=0 refused=0",
                      result.stdout + result.stderr)

    def test_owned_box_branches_restore_the_updated_owner(self):
        source = self.root / "branches.rs"
        source.write_text("""
struct Branch<T> { key: T, below: Option<Box<Branch<T>>>, above: Option<Box<Branch<T>>> }
fn add<T: Ord + Copy>(root: Option<Box<Branch<T>>>, key: T) -> Box<Branch<T>> {
    match root {
        None => Box::new(Branch { key, below: None, above: None }),
        Some(mut n) => {
            if key < n.key {
                n.below = Some(add(n.below.take(), key));
            } else {
                n.above = Some(add(n.above.take(), key));
            }
            n
        }
    }
}
fn visit<T: Copy>(root: &Option<Box<Branch<T>>>, items: &mut Vec<T>) {
    if let Some(n) = root {
        visit(&n.below, items);
        items.push(n.key);
        visit(&n.above, items);
    }
}
pub fn sort<T: Copy + Ord>(values: &mut Vec<T>) {
    let mut root = None;
    for &key in values.iter() {
        root = Some(add(root.take(), key));
    }
    values.clear();
    visit(&root, values);
}
pub fn direct(values: &mut Vec<u32>) { sort(values) }
pub fn outer(values: &mut Vec<u32>) { direct(values) }
fn alias<T>(n: &mut Box<Branch<T>>) -> Option<Box<Branch<T>>> { n.below.take() }
fn escape<T>(n: &Branch<T>) -> &Option<Box<Branch<T>>> { &n.below }
fn mutate<T>(n: &mut Branch<T>) { n.below = None; }
fn empty<T>(edge: &Option<Box<Branch<T>>>) -> bool { edge.is_none() }
fn temporary<T: Copy + Ord>(key: T) -> bool { empty(&add(None, key).below) }
fn read_branch<T>(n: &Branch<T>) -> bool { empty(&n.above) }
fn shared_cell(n: &Branch<std::cell::Cell<u32>>) -> bool { read_branch(n) }
fn owned_string(n: &Branch<String>) -> bool { read_branch(n) }
struct Link { key: u32, next: Option<Box<Link>> }
fn replace(mut a: Box<Link>, mut b: Box<Link>) -> Box<Link> {
    a.next = { a = Box::new(Link {key: 13, next: None}); b.next.take() };
    a
}
pub fn changed(x:u32) -> u32 {
    let a = Box::new(Link {key: 2, next: None});
    let b = Box::new(Link {key: 3, next: Some(Box::new(Link { key:x, next:None }))});
    let r = replace(a,b);
    match r.next { Some(n)=> r.key ^ n.key, None=>0 }
}
""")
        port = self.root / "branches"
        report, functions = self.translate(source, port)
        self.assertEqual({name for name, f in functions.items() if f["todo"]},
                         {"alias", "escape", "mutate", "temporary", "shared_cell", "owned_string"})
        self.assertIn("sort__u32", [i["name"] for i in report["instances"] if not i["todo"]])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    let mut values = vec![5, 9, 2, 5, 0, 3, u32::MAX, 4];
    outer(&mut values);
    println!("{values:?}");
    println!("{}", changed(7));
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        values, changed = subprocess.check_output([binary], text=True).splitlines()
        (port / "branches_test.blood").write_text(f"""
namespace baport

test "take and restore either branch" {{
    let source: Vec<u32> = [5, 9, 2, 5, 0, 3, 4294967295, 4]
    let expected: Vec<u32> = {values}
    let a = source.clone()
    let b = source.clone()
    let c = source.clone()
    sort<u32>(mut a)
    sort__u32(mut b)
    direct(mut c)
    outer(mut source)
    assert a == expected
    assert b == expected
    assert c == expected
    assert source == expected
    assert changed(7) == {changed}
}}
""")
        result = subprocess.check_output(["blood", "test", "--engine", "native"],
                                         cwd=port, text=True)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_box_option_as_mut_rejects_alias_escape(self):
        source = self.root / "box_option_escape.rs"
        source.write_text("""
struct Node { value: u64, next: Option<Box<Node>> }
pub fn reborrowed(n: &mut Node) -> bool {
    if let Some(child) = n.next.as_mut() {
        let alias = child;
        alias.value == 0
    } else {
        false
    }
}
pub fn original_read(n: &mut Node) -> u64 {
    if let Some(child) = n.next.as_mut() {
        child.value + match n.next.as_ref() { Some(child) => child.value, None => 0 }
    } else {
        0
    }
}
""")
        report, functions = self.translate(source, self.root / "escape_port")
        self.assertEqual(report["translated"], 0)
        self.assertEqual(report["blocked"], 2)
        self.assertEqual(
            {name: functions[name]["todo"] for name in functions},
            {
                "reborrowed": "unsafe Option::as_mut alias use",
                "original_read": "unsafe Option::as_mut alias use",
            },
        )

    def test_box_mutation_panic_traps_like_rust(self):
        source = self.root / "box_mutation_panic.rs"
        core = """
struct Node { value: u64, next: Option<Box<Node>> }
impl Node {
    fn bump(&mut self, x: u64) -> u64 { self.value += x; self.value }
}
fn explode_child(n: &mut Node, x: u64) -> u64 {
    if let Some(child) = n.next.as_mut() {
        child.bump(x);
        if x % 2 == 0 { panic!("explode") }
        return child.value;
    }
    0
}
pub fn panic_probe(x: u32) -> u64 {
    let mut n = Node { value: 1, next: Some(Box::new(Node { value: 2, next: None })) };
    explode_child(&mut n, x as u64)
}
"""
        source.write_text(core)
        output = self.root / "panic_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["explode_child"]["todo"])
        (output / "panic_test.blood").write_text("""
namespace baport
test "panic after nested box mutation" {
    let x = panic_probe(2)
    assert x == 0
}
""")
        blood = subprocess.run(
            ["blood", "test"], cwd=output, text=True, capture_output=True, timeout=30
        )
        self.assertNotEqual(blood.returncode, 0)
        self.assertIn("failed=1", blood.stdout + blood.stderr)

        oracle = self.root / "oracle.rs"
        oracle.write_text(core + """
fn main() {
    println!("{}", panic_probe(2));
}
""")
        binary = self.root / "oracle"
        subprocess.run(
            ["rustc", "+nightly-2026-10-01", "--edition", "2024", oracle, "-o", binary],
            check=True,
        )
        rust = subprocess.run([binary], text=True, capture_output=True)
        self.assertNotEqual(rust.returncode, 0)
        self.assertIn("explode", rust.stderr)

    def test_text_ranges_and_option_try(self):
        source = self.root / "lyrics.rs"
        source.write_text("""
use std::ops::Range;
use std::sync::Arc;
pub struct Line { pub at: i64, pub text: Arc<str>, pub bytes: Range<usize> }
pub fn line(at: i64, text: Arc<str>, a: usize) -> Line { let end = text.len(); Line { at, text, bytes: a..end } }
pub fn probes(v: &[i64], limit: i64) -> (usize, u32) { let mut n = 0; let i = v.partition_point(|x| { n += 1; *x <= limit }); (i, n) }
pub fn last(v: &[Line], limit: i64) -> Option<usize> { v.partition_point(|l| l.at <= limit).checked_sub(1) }
pub fn at(v: &[Line], i: usize) -> Option<i64> { v.get(i).map(|l| l.at) }
pub fn trim(r: &mut Range<usize>, by: usize) { r.start = r.start.saturating_sub(by); r.end -= by; }
pub fn sum(r: Range<usize>) -> usize { let mut n = 0; for i in r.clone() { n += i; } if r.contains(&3) { n + 100 } else { n } }
pub fn trimmed(s: &str) -> &str { s.trim() }
pub fn pair(s: &str) -> Option<i64> { let (a, b) = s.split_once(':')?; Some(a.parse::<i64>().ok()? * 100 + i64::from(b.parse::<u8>().ok()?)) }
pub fn or(a: Option<i64>, n: &mut i64) -> i64 { a.map_or({ *n += 1; *n }, |x| x * 2) }
pub fn nested(a: Option<i64>) -> usize { [1i64].iter().map(|x| -> Option<i64> { Some(a? + *x) }).count() }
pub fn advance(mut r: Range<usize>) -> usize { r.nth(1); r.start }
pub fn unique(a: &mut Arc<str>) -> bool { Arc::get_mut(a).is_some() }
pub fn same(a: &Arc<str>, b: &Arc<str>) -> bool { Arc::ptr_eq(a, b) }
""")
        port = self.root / "port"
        _, functions = self.translate(source, port)
        rejected = {"nested", "unique", "same"}
        for name, function in functions.items():
            self.assertEqual(bool(function["todo"]), name in rejected, name)
        # Expected values come from running the same Rust source.
        (port / "lyrics_test.blood").write_text("""namespace baport
test "text and ranges" {
    let v: Vec<i64> = [5, 1, 4, 2, 8, 0]
    assert probes(v, 4) == (4, 4)
    let ls: Vec<Line> = [line(-1, "h\\u{e9}y".clone(), 1), line(2, "x".clone(), 0)]
    assert last(ls, -2).is_none() && last(ls, 1) == .Some(0) && last(ls, 2) == .Some(1)
    assert at(ls, 1) == .Some(2) && at(ls, 2).is_none() && ls[0].bytes == (1, 4)
    let r: (u64, u64) = (1, 9)
    trim(mut r, 2)
    assert r == (0, 7)
    assert sum((1, 5)) == 110 && sum((5, 1)) == 0
    assert advance((2, 8)) == 4 && advance((5, 2)) == 2
    assert trimmed("\\u{a0}\\u{b}x y\\u{3000}") == "x y" && trimmed("\\u{200b}x") == "\\u{200b}x"
    assert pair("-12:+7") == .Some(-1193) && pair("1:2:3").is_none()
    assert pair("1:256").is_none() && pair("1").is_none() && pair(":1").is_none()
    let n: i64 = 5
    assert or(Option<i64>.Some(3), mut n) == 6 && n == 6
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_string_pieces_powers_and_optional_minimum(self):
        source = self.root / "pieces.rs"
        source.write_text("""
pub struct L { pub words: Vec<i64>, pub n: i64 }
pub fn power(x: i64, n: u32) -> i64 { x.pow(n) }
pub fn digits(a: &str, b: &str) -> bool { [a, b].iter().all(|s| s.bytes().all(|b| b.is_ascii_digit())) }
pub fn least(a: Option<i64>, b: Option<i64>) -> Option<i64> { [a, b].into_iter().flatten().min() }
pub fn marks(s: &str) -> usize { let mut n = 0; for (at, d) in s.match_indices(['<', '\\u{e9}']) { n = n * 31 + at + d.len(); } n }
pub fn sizes(s: &str) -> usize { s.split_whitespace().fold(0, |n, w| n * 31 + w.len()) }
pub fn pieces(s: &str) -> usize { s.split_inclusive(char::is_whitespace).fold(0, |n, w| n * 31 + w.len()) }
pub fn words(v: &[L], i: usize) -> usize { let w = &v[i].words; w.len() + w.partition_point(|x| *x < 3) }
pub fn moved(v: &[L], k: usize) -> i64 { let mut i = k; let w = &v[i].n; i += 1; *w + i as i64 }
pub fn edited(v: &mut Vec<L>) -> i64 { let w = &v[0].n; let n = *w; v[0].n = 9; n }
""")
        port = self.root / "port"
        _, functions = self.translate(source, port)
        for name, function in functions.items():
            self.assertIsNone(function["todo"], name)
        # Expected values come from running the same Rust source.
        (port / "pieces_test.blood").write_text("""namespace baport
test "splitting text" {
    assert power(2, 62) == 4611686018427387904 && power(-2, 63) == -9223372036854775807 - 1
    assert power(0, 0) == 1 && digits("12", "") && !digits("1", "/")
    assert least(Option<i64>.Some(3), Option<i64>.Some(-1)) == .Some(-1)
    assert least(Option<i64>.None, Option<i64>.None).is_none()
    assert marks("a<\\u{e9}") == 66 && marks("") == 0
    assert sizes(" ab\\u{3000}c ") == 63 && pieces(" ab\\u{3000}c ") == 1118
    let v: Vec<L> = [L { words: [1, 2, 3], n: 4 }]
    assert words(v, 0) == 5
    assert moved(v, 0) == 5 && edited(mut v) == 4 && v[0].n == 9
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_option_take_filter_map_and_text_slices(self):
        source = self.root / "kept.rs"
        source.write_text("""
use std::cell::Cell;
pub struct S { pub o: Option<i64> }
pub struct W { pub at: std::ops::Range<usize>, pub text: String }
pub fn taken(x: Option<i64>) -> i64 { let mut o = x; let a = o.take(); let b = o.take(); a.unwrap_or(-1) * 10 + b.unwrap_or(-7) }
pub fn field(s: &mut S) -> Option<i64> { s.o.take() }
pub fn then(b: bool, n: &mut i64) -> Option<i64> { b.then_some({ *n += 1; *n }) }
pub fn start(s: &str) -> &str { s.trim_start() }
pub fn end(s: &str) -> usize { s.trim_end().len() }
pub fn kept(v: &[i64]) -> Vec<i64> { let mut n = 0; v.iter().filter_map(|x| { n += *x; (n > 2).then_some(n * 2) }).collect() }
pub fn cut(s: &str, a: usize, b: usize) -> usize { let p = &s[a + 1..b]; p.len() * 10 + s[..a].len() }
pub fn grown(s: &mut String, a: usize) -> String { let p = s[a..].to_owned(); s.push('z'); p }
pub fn built(v: &[&str]) -> Vec<W> { v.iter().enumerate().map(|(i, s)| W { at: i..i + s.len(), text: s.to_string() }).collect() }
pub fn cells(v: &[i64]) -> Vec<Cell<i64>> { v.iter().map(|x| Cell::new(*x)).collect() }
""")
        port = self.root / "port"
        _, functions = self.translate(source, port)
        for name, function in functions.items():
            self.assertIsNone(function["todo"], name)
        # Expected values come from running the same Rust source.
        (port / "kept_test.blood").write_text("""namespace baport
test "taking and keeping" {
    assert taken(.Some(4)) == 33 && taken(.None) == -17
    let s: S = S { o: .Some(5) }
    assert field(mut s) == .Some(5)
    assert s.o.is_none()
    let n: i64 = 1
    assert then(false, mut n).is_none()
    assert n == 2
    assert then(true, mut n) == .Some(3)
    assert start("\\u{3000} a ") == "a " && end(" a\\u{a0} ") == 2
    let k: Vec<i64> = kept([1, 1, 1, -2, 5])
    assert k.len() == 2 && k[0] == 6 && k[1] == 12
    assert cut("abcdef", 1, 4) == 21
    let t: str = "abc".clone()
    assert grown(mut t, 1) == "bc"
    assert t == "abcz"
    let w: Vec<W> = built(["ab", "c"])
    assert w.len() == 2 && w[0].at == (0, 2) && w[1].at == (1, 2) && w[1].text == "c"
    let cell_values: Vec<i64> = cells([4, 5])
    assert cell_values.len() == 2 && cell_values[0] == 4 && cell_values[1] == 5
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_refmut_writeback_rejects_alias_escape(self):
        source = self.root / "writeback_bad.rs"
        source.write_text("""
enum Exp {
    Shifted(u32),
    NoShift(()),
}

pub fn escape(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    match top {
        Exp::Shifted(ref mut v) => {
            let alias = &mut *v;
            *alias = (*alias).wrapping_add(1);
        }
        Exp::NoShift(()) => {}
    }
    match top {
        Exp::Shifted(v) => v,
        Exp::NoShift(()) => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port")
        self.assertTrue(functions["escape"].get("todo"))

    def test_refmut_writeback_rejects_scrutinee_read(self):
        source = self.root / "writeback_read.rs"
        source.write_text("""
enum Exp {
    Shifted(u32),
    NoShift(()),
}

pub fn reads_top(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    match top {
        Exp::Shifted(ref mut v) => {
            *v = (*v).wrapping_add(1);
            let _again = match top {
                Exp::Shifted(w) => w,
                Exp::NoShift(()) => 0,
            };
        }
        Exp::NoShift(()) => {}
    }
    match top {
        Exp::Shifted(v) => v,
        Exp::NoShift(()) => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port")
        self.assertTrue(functions["reads_top"].get("todo"))

    def test_refmut_writeback_early_return(self):
        source = self.root / "writeback_ret.rs"
        source.write_text("""
enum Exp {
    Shifted(u32),
    NoShift(()),
}

pub fn bails(x: u32) -> u32 {
    let mut top = Exp::Shifted(x);
    match top {
        Exp::Shifted(ref mut v) => {
            *v = (*v).wrapping_add(1);
            if x == 7 {
                return 0;
            }
        }
        Exp::NoShift(()) => {}
    }
    match top {
        Exp::Shifted(v) => v,
        Exp::NoShift(()) => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIsNone(functions["bails"].get("todo"))
        self.assertEqual(report["verified_symbols"], ["bails"])

    def test_refmut_writeback_method_receiver(self):
        source = self.root / "writeback_method.rs"
        source.write_text("""
pub struct Parts {
    xs: Vec<u8>,
}
impl Parts {
    fn push_twice(&mut self, x: u8) {
        self.xs.push(x);
        self.xs.push(x + 1);
    }
}
enum Exp {
    Parts(Parts),
    Empty,
}
pub fn method_receiver(x: u32) -> u64 {
    let mut top = Exp::Parts(Parts { xs: vec![1] });
    match top {
        Exp::Parts(ref mut parts) => parts.push_twice((x % 8) as u8),
        Exp::Empty => {}
    }
    match top {
        Exp::Parts(parts) => parts.xs.len() as u64 + parts.xs[1] as u64 * 10 + parts.xs[2] as u64 * 100,
        Exp::Empty => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIsNone(functions["method_receiver"].get("todo"))
        self.assertEqual(report["verified_symbols"], ["method_receiver"])

    def test_blanket_into_resolves_to_from(self):
        source = self.root / "into.rs"
        source.write_text("""
struct Luma([u8; 1]);
impl From<[u8; 1]> for Luma {
    fn from(x: [u8; 1]) -> Self { Luma(x) }
}
pub fn lookup(idx: u32) -> u8 {
    let c: Option<Luma> = match idx % 3 {
        0 => Some([0u8].into()),
        1 => Some([255u8].into()),
        _ => None,
    };
    match c {
        Some(l) => l.0[0],
        None => 7,
    }
}
pub fn plain(x: u8) -> u8 {
    let l: Luma = [x].into();
    l.0[0]
}
pub fn reflexive(x: u32) -> u32 {
    let y: u32 = x.into();
    y
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(sorted(report["verified_symbols"]), ["lookup", "plain", "reflexive"])


    def test_assert_eq_ne_macro_shapes(self):
        source = self.root / "asserts.rs"
        source.write_text("""
pub fn ne_check(a: u32) -> u32 {
    assert_ne!(a % 4, 4u32);
    a.wrapping_add(1)
}
pub fn eq_order(a: u32) -> u32 {
    let mut log = 0u32;
    assert_eq!(log, 0u32);
    log = a;
    assert_eq!(log, a);
    log
}
pub fn eq_computed(a: u32, b: u32) -> u32 {
    assert_eq!(a.wrapping_add(b), b.wrapping_add(a));
    a ^ b
}
pub fn str_len(a: u32) -> u32 {
    assert_eq!("ab".len(), 2usize);
    a
}
#[derive(Debug)]
struct Custom(u32);
impl PartialEq for Custom {
    fn eq(&self, _: &Self) -> bool { true }
}
impl Eq for Custom {}
pub fn custom_check(a: u32) -> u32 {
    assert_eq!(Custom(a), Custom(a));
    a
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"],
            ["ne_check", "eq_order", "eq_computed", "str_len", "custom_check"],
        )

    def test_struct_variant_patterns(self):
        source = self.root / "structpat.rs"
        source.write_text("""
enum Rows { TopDown { rows: u32 }, BottomUp { rows: u32 }, Other }
pub fn orpat(x: u32) -> u32 {
    let r = if x % 2 == 0 { Rows::TopDown { rows: x } } else { Rows::BottomUp { rows: x.wrapping_add(1) } };
    match r {
        Rows::TopDown { rows } | Rows::BottomUp { rows } => rows,
        Rows::Other => 0,
    }
}
enum State { Reading { progress: u32 }, Done, Writing { n: u32 } }
pub fn letelse(x: u32) -> u32 {
    let s = if x > 5 { State::Reading { progress: x } } else { State::Done };
    let State::Reading { progress } = s else {
        return 0;
    };
    progress.wrapping_add(1)
}
enum Both2 { Both { rows: u32, col: u32 } }
pub fn multi(x: u32) -> u32 {
    let r = Both2::Both { rows: x, col: x % 7 };
    match r {
        Both2::Both { rows, col } => rows.wrapping_add(col),
    }
}
pub fn renamed(x: u32) -> u32 {
    let r = Rows::TopDown { rows: x };
    match r {
        Rows::TopDown { rows: inside } => inside,
        _ => 0,
    }
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(sorted(report["verified_symbols"]), ["letelse", "multi", "orpat", "renamed"])

    def test_derived_equality_with_signed_discriminants(self):
        source = self.root / "equality.rs"
        source.write_text("""
#[derive(Clone, Copy, PartialEq)]
#[repr(i16)]
enum Value { Low = -7, High = 300 }
enum Custom { Same, Other }
impl PartialEq for Custom { fn eq(&self, _: &Self) -> bool { true } }
fn choice(x: i32) -> Value { if x > 0 { Value::High } else { Value::Low } }
pub fn compare(x: i32) -> i32 {
    let mut v = x % 9;
    let a = { v += 1; choice(v) } == { v *= 2; choice(v - 3) };
    let b = choice(v) != Value::Low;
    v + a as i32 + 3 * b as i32
}
fn custom() -> bool { Custom::Same == Custom::Other }
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["compare"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(functions["custom"]["todo"])

    def test_tree_merge_clone_and_missing_key(self):
        source = self.root / "ordered.rs"
        source.write_text("""
use std::collections::BTreeMap;
use std::ops::Index;

type Map = BTreeMap<u32, i32>;
pub fn append(left: &mut Map, right: &mut Map) { left.append(right) }
pub fn copy(left: &mut Map, right: &Map) { left.clone_from(right) }
pub fn lookup(map: &Map, calls: &mut u32, key: u32) -> i32 {
    *map.index(&{ *calls += 1; key })
}
#[derive(Clone)]
pub struct Row { pub items: std::collections::HashMap<String, u32> }
type Rows = BTreeMap<u32, Row>;
pub fn copy_rows(left: &mut Rows, right: &Rows) { left.clone_from(right) }
#[derive(Copy)]
pub struct Effect(pub u32);
#[automatically_derived]
impl Clone for Effect {
    fn clone(&self) -> Self { Effect(self.0 + 1) }
}
type Custom = BTreeMap<u32, Effect>;
pub fn copy_custom(left: &mut Custom, right: &Custom) { left.clone_from(right) }
pub fn copied_values(values: &[Effect]) -> Vec<Effect> {
    values.iter().cloned().collect()
}
pub fn merge_generic<T: Ord>(a: &mut BTreeMap<T, i32>, b: &mut BTreeMap<T, i32>) {
    a.append(b)
}
""")
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
fn main() {
    let mut left = Map::from([(1, 10), (3, 30)]);
    let mut right = Map::from([(1, 11), (2, 20)]);
    append(&mut left, &mut right);
    assert!(right.is_empty());
    append(&mut left, &mut right);
    append(&mut right, &mut left);
    assert!(left.is_empty());
    copy(&mut left, &right);
    let mut calls = 0;
    for key in 1..=3 { println!("{}", lookup(&left, &mut calls, key)); }
    assert_eq!(calls, 3);
    assert!(std::panic::catch_unwind(|| lookup(&left, &mut 0, 0)).is_err());
    let a = Custom::from([(1, Effect(7))]);
    let mut b = Custom::new();
    copy_custom(&mut b, &a);
    assert_eq!(b[&1].0, 8);
    assert_eq!(copied_values(&[Effect(7)])[0].0, 8);
    let mut items = std::collections::HashMap::new();
    items.insert("first".to_owned(), 7);
    let rows = Rows::from([(1, Row { items })]);
    let mut copied = Rows::new();
    copy_rows(&mut copied, &rows);
    copied.get_mut(&1).unwrap().items.clear();
    assert_eq!(rows[&1].items.len(), 1);
    assert!(copied[&1].items.is_empty());
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        expected = subprocess.run([binary], check=True, capture_output=True, text=True).stdout.splitlines()
        self.assertEqual(len(expected), 3)
        port = self.root / "port"
        _, functions = self.translate(source, port)
        for name in ["append", "copy", "copy_rows", "lookup"]:
            self.assertIsNone(functions[name]["todo"], name)
        for name in ["copy_custom", "copied_values", "merge_generic"]:
            self.assertIsNotNone(functions[name]["todo"], name)
        checks = "\n".join(
            f"    assert lookup(left, mut calls, {key}) == {value}"
            for key, value in enumerate(expected, 1)
        )
        (port / "positive_test.blood").write_text("""namespace baport
test "append empty and overlapping maps and copy" {
    let left: Vec<(u32, i32)> = [(1, 10), (3, 30)]
    let right: Vec<(u32, i32)> = [(1, 11), (2, 20)]
    append(mut left, mut right)
    assert right.len() == 0
    append(mut left, mut right)
    append(mut right, mut left)
    assert left.len() == 0
    copy(mut left, right)
    let calls: u32 = 0
""" + checks + """
    assert calls == 3
    assert right.len() == 3
    let items: Map<str, u32> = Map.new()
    items.insert("first", 7)
    let rows: Vec<(u32, Row)> = [(1, Row { items: move items })]
    let copied: Vec<(u32, Row)> = []
    copy_rows(mut copied, rows)
    copied[0].1.items.clear()
    assert rows[0].1.items.len() == 1
    assert copied[0].1.items.len() == 0
}
""")
        (port / "missing_test.blood").write_text("""namespace baport
test "missing key" {
    let map: Vec<(u32, i32)> = []
    let calls: u32 = 0
    let _ = lookup(map, mut calls, 0)
}
""")
        for case in ["positive", "missing"]:
            result = subprocess.run(
                ["blood", "--db", self.root / case, "test", "--engine", "native", f"{case}_test.blood"],
                cwd=port, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertIn("executed=1", result.stdout)
            if case == "positive":
                self.assertEqual(result.returncode, 0, result.stdout)
            else:
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("assertion_failed in baport:baport.lookup", result.stdout)

    def test_btree_map_storage(self):
        source = self.root / "maps.rs"
        source.write_text("""
use std::collections::BTreeMap;
struct Table { map: BTreeMap<String, i32> }
pub fn empty(x: i32) -> i32 {
    let t = Table { map: BTreeMap::new() };
    let d: BTreeMap<String, i32> = Default::default();
    if t.map.is_empty() && d.len() == 0 { x } else { 0 }
}
fn clear(t: &mut Table) { t.map.clear() }
fn put(t: &mut Table, k: String, v: i32) -> Option<i32> { t.map.insert(k, v) }
fn take(t: &mut Table, k: &str) -> Option<i32> { t.map.remove(k) }
fn get(t: &Table) -> bool { t.map.get("a").is_some() }
pub fn edits(x: i32) -> i32 {
    let mut m: BTreeMap<i32, i32> = BTreeMap::new();
    let mut n = x % 5;
    let a = m.insert({ n += 1; n }, { n *= 2; n }).unwrap_or(-1);
    let b = m.insert(n, 7).unwrap_or(-2);
    let c = m.insert(n, 9).unwrap_or(-3);
    let d = m.remove(&n).unwrap_or(-4);
    let e = m.remove(&99).unwrap_or(-5);
    a + 3 * b + 5 * c + 7 * d + 11 * e
        + 13 * m.contains_key(&(n / 2)) as i32 + 17 * m.len() as i32
}
fn lookup(t: &BTreeMap<usize, i32>) -> i32 { t[&1] }
""")
        out = self.root / "port"
        report, functions = self.translate(source, out, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["empty", "edits"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertFalse(functions["get"].get("todo"))
        self.assertIsNone(functions["lookup"]["todo"])
        (out / "map_test.blood").write_text("""
namespace baport
test "Map clear" {
    let one: Vec<(u64, i32)> = [(1, 52)]
    assert lookup(one) == 52
    let pairs: Vec<(str, i32)> = [("a", 1), ("b", 2)]
    let t = Table { map: move pairs }
    assert put(mut t, "é", 3).is_none()
    assert put(mut t, "aa", 4).is_none()
    assert put(mut t, "b", 5).unwrap_or(0) == 2
    assert t.map[1].0 == "aa" && t.map[3].0 == "é"
    assert take(mut t, "a").unwrap_or(0) == 1
    assert take(mut t, "a").is_none()
    let present = Table { map: move [("a", 9)] }
    assert get(present)
    clear(mut t)
    assert t.map.len() == 0
    assert get(t) == false
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_associated_types_become_trait_parameters(self):
        source = self.root / "visit.rs"
        source.write_text("""
pub struct Fault { pub code: i32 }
pub trait Bad { fn bad(code: i32) -> Self; }
impl Bad for Fault { fn bad(code: i32) -> Self { Fault { code } } }
pub trait Visit<'a>: Sized {
    type Value;
    fn small<E: Bad>(self, n: u64) -> Result<Self::Value, E>;
    fn text<E: Bad>(self, s: &'a str) -> Result<Self::Value, E>;
    fn plain(&self, n: i32) -> i32;
}
pub fn choose<'a, V: Visit<'a>>(s: &'a str, n: u64, v: V) -> Result<V::Value, Fault> {
    if n > 9 { return Err(Fault { code: 7 }); }
    match n { 0 => v.text(s), _ => v.small(n) }
}
pub fn outer<'a, V: Visit<'a>>(n: u64, v: V) -> Result<V::Value, Fault> { choose("hey", n + 1, v) }
pub fn inspect<'a, V: Visit<'a>>(n: u64, v: V) -> Result<V::Value, Fault> {
    let x: V::Value = v.small(n)?;
    Ok(x)
}
pub fn both<'a, V: Visit<'a>>(n: i32, v: V) -> Result<V::Value, Fault> {
    let k = v.plain(n) + v.plain(n + 1);
    v.small(k as u64)
}
pub fn hidden<'a, V: Visit<'a>, E: Bad>(v: V) -> Result<V::Value, E> { v.small(1) }
pub fn unbound<I: Iterator>(mut it: I) -> Option<I::Item> { it.next() }
""")
        out = self.root / "port"
        _, functions = self.translate(source, out)
        for name in ("choose", "outer", "inspect", "both"):
            self.assertIsNone(functions[name]["todo"])
        self.assertTrue(functions["hidden"]["todo"])
        self.assertIsNone(functions["unbound"]["todo"])
        (out / "visit_test.blood").write_text("""
namespace baport
@derive(Copy)
pub struct Sum { base: u64 }
@derive(Copy)
pub struct Name { tag: i32 }
impl BaTrait_Visit<u64> for Sum {
    fn plain(arg0: Self, move arg1: i32) -> i32 { arg1 * 2 }
    fn small_Fault(move arg0: Self, move arg1: u64) -> std.Result<u64, Fault> {
        if arg1 == 3 { std.Result<u64, Fault>.Err(Fault { code: 3 }) } else { std.Result<u64, Fault>.Ok(arg0.base + arg1) }
    }
    fn text_Fault(move arg0: Self, arg1: str) -> std.Result<u64, Fault> { std.Result<u64, Fault>.Ok(arg1.len()) }
}
impl BaTrait_Visit<str> for Name {
    fn plain(arg0: Self, move arg1: i32) -> i32 { arg0.tag }
    fn small_Fault(move arg0: Self, move arg1: u64) -> std.Result<str, Fault> { std.Result<str, Fault>.Ok("n") }
    fn text_Fault(move arg0: Self, arg1: str) -> std.Result<str, Fault> { std.Result<str, Fault>.Ok(arg1.clone()) }
}
fn number(r: std.Result<u64, BaError0>) -> i32 { match r { .Ok(v) => v.to_i32(), .Err(e) => 0 - e.value.code } }
test "associated types" {
    let s = Sum { base: 10 }
    assert number(try choose("abc", 0, s)) == 3
    assert number(try choose("abc", 4, s)) == 14
    assert number(try choose("abc", 3, s)) == -3
    assert number(try outer(9, s)) == -7
    assert number(try inspect(3, s)) == -3
    assert number(try both(1, s)) == 16
    assert match (try choose("abc", 0, Name { tag: 1 })) { .Ok(v) => v == "abc", .Err(_) => false }
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_function_parameters_and_float_operations(self):
        source = self.root / "callbacks.rs"
        source.write_text("""
#[derive(Clone, Copy)]
pub struct Slot { ready: bool, rank: u32 }
pub fn last(len: usize, slot: impl Fn(usize) -> Slot) -> Option<usize> {
    let ready = |&i: &usize| slot(i).ready;
    (0..len).rfind(ready).or_else(|| (0..len).find(|&i| slot(i).rank == 0))
}
fn stateful(mut f: impl FnMut(i32) -> i32) -> i32 { f(1) + f(2) }
pub fn floats(a: f64, b: f64) -> f64 {
    let mut n = 0.0;
    let x = { n += 1.0; a + n }.max({ n *= 3.0; b + n });
    x.min(1e9).round() + a.rem_euclid(7.0) + b.clamp(-2.0, 2.0)
}
pub fn pack(x: u32) -> u32 {
    let mut calls = 0;
    let [r, g, b] = [16, 8, 0].map(|s: u32| (x >> s) & 255);
    let mix = |s: u32| (r + g * s + b) & 255;
    calls += mix(1);
    calls + mix(2) * 256
}
pub fn guarded(x: i32) -> i32 {
    match x % 10 {
        n @ 0 if x > 50 => n + 1,
        3..=5 if x > 0 => 2,
        n if n < 0 => 3,
        _ => (-4..4).contains(&x) as i32,
    }
}
fn twice(x: i32) -> i32 { x.wrapping_mul(2) }
pub fn named(x: i32) -> i32 { Some(x).filter(|&n| n > 3).map(twice).unwrap_or(-1) }
pub fn exact(x: f64) -> i32 { match x { 0.0 => 1, 1.0 if x > 0.0 => 2, _ => 3 } }
""")
        out = self.root / "port"
        report, functions = self.translate(source, out, "--verify", "--edges")
        self.assertIsNone(functions["last"]["todo"])
        self.assertIsNone(functions["stateful"]["todo"])
        verified = ["floats", "pack", "named", "exact"]
        self.assertTrue(set(verified) <= set(report["verified_symbols"]))
        (out / "slot_test.blood").write_text("""
namespace baport
test "function parameter" {
    let base: u64 = 2
    assert last(5, { (i: u64) -> Slot => Slot { ready: i < base, rank: 1 } }).unwrap_or(9) == 1
    assert last(5, { (i: u64) -> Slot => Slot { ready: false, rank: if i == 3 { 0 } else { 1 } } }).unwrap_or(9) == 3
    assert last(5, { (i: u64) -> Slot => Slot { ready: false, rank: 1 } }).is_none()
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_unused_opaque_borrows_keep_argument_evaluation_at_host_boundary(self):
        source = self.root / "unused.rs"
        source.write_text("""
use std::rc::Rc;
pub struct Resource(Rc<i32>);
impl Drop for Resource { fn drop(&mut self) { println!("released"); } }
pub fn constant(_: &Resource) -> i32 { 7 }
pub fn ignore_callback(_: &mut dyn FnMut(i32), n: i32) -> i32 { n }
pub fn invoke(callback: &mut dyn FnMut(i32)) { callback(1); }
pub fn shadowed(resource: &mut Resource, n: i32) -> i32 {
    let resource = n + 3;
    resource
}
pub fn consumed(_: Resource) -> i32 { 9 }
pub fn read(resource: &Resource) -> i32 { *resource.0 }
pub fn capture(resource: &Resource) -> i32 { (|| *resource.0)() }
pub fn forward(_: &Resource) -> i32 {
    constant(&Resource(Rc::new(1)))
}
""")
        out = self.root / "port"
        _, functions = self.translate(source, out)
        for name in ("constant", "shadowed", "ignore_callback", "invoke"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("consumed", "read", "capture", "forward"):
            self.assertTrue(functions[name]["todo"], name)
        (out / "unused_test.blood").write_text("""
namespace baport
test "opaque unused borrows" {
    assert constant(()) == 7
    assert ignore_callback((), 31) == 31
    let count = 0i32
    invoke(|n| { count += n })
    assert count == 1
    assert shadowed((), 9) == 12
}
""")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=out, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db",
                        self.root / "native.db"], cwd=out, check=True)

    def test_direct_variant_output_with_other_opaque_variants(self):
        source = self.root / "variants.rs"
        source.write_text("""
use std::rc::Rc;
pub enum Failure {
    Detail { code: i32, text: String, kind: &'static str },
    Other { owner: Rc<i32> },
}
pub fn detail(n: i32, text: String) -> Failure {
    Failure::Detail { code: n, text, kind: "input" }
}
pub fn opaque(n: i32) -> Failure { Failure::Other { owner: Rc::new(n) } }
pub fn passthrough(f: Failure) -> Failure { f }
pub enum Resource { Scalar { code: i32 }, Other(Rc<i32>) }
impl Drop for Resource { fn drop(&mut self) { println!("released"); } }
pub fn resource() -> Resource { Resource::Scalar { code: 1 } }
""")
        out = self.root / "port"
        _, functions = self.translate(source, out)
        self.assertFalse(functions["detail"]["todo"])
        for name in ("opaque", "passthrough", "resource"):
            self.assertTrue(functions[name]["todo"])
        (out / "output_test.blood").write_text("""
namespace baport
test "partial output carries the complete selected variant" {
    let message = "è".clone()
    let result = detail(-13, move message)
    assert match result {
        .Detail { code: c, text: t, kind: k } => c == -13 && t == "è" && k == "input"
    }
}
""")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=out, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db",
                        self.root / "native.db"], cwd=out, check=True)

    def test_direct_none_without_a_payload_representation(self):
        source = self.root / "absent.rs"
        source.write_text("""
use std::{cell::RefCell, rc::Rc};
type Slot = Rc<RefCell<String>>;
fn missing() -> Option<Slot> { None }
fn empty<T>() -> Option<Rc<RefCell<T>>> { Option::None }
fn absent(_x: &mut String) -> Option<&mut dyn std::fmt::Display> { None }
fn plain() -> Option<u32> { None }
fn forward() -> bool { missing().is_none() }
fn early(n: bool) -> Option<Slot> {
    if n { return Some(Rc::default()); }
    None
}
fn changed(n: &mut u32) -> Option<Slot> { *n += 1; None }
fn main() {
    assert!(missing().is_none() && empty::<i32>().is_none());
    let mut s = String::from("x");
    assert!(absent(&mut s).is_none() && s == "x");
    assert_eq!(plain(), None);
    assert!(early(true).is_some());
    let mut n = 0;
    assert!(changed(&mut n).is_none() && n == 1);
}
""")
        oracle = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", source, "-o", oracle], check=True)
        subprocess.run([oracle], check=True)
        out = self.root / "port"
        _, functions = self.translate(source, out)
        for name in ("missing", "empty", "absent", "plain"):
            self.assertFalse(functions[name]["todo"])
        for name in ("forward", "early", "changed"):
            self.assertTrue(functions[name]["todo"])
        (out / "absent_test.blood").write_text("""
namespace baport
test "absent payload needs neither a handle nor a loan" {
    assert match missing() { .None => true, .Some(_) => false }
    assert match empty<i32>() { .None => true, .Some(_) => false }
    let s = "x".clone()
    assert match absent(mut s) { .None => true, .Some(_) => false }
    assert s == "x"
    let ordinary: Option<u32> = plain()
    assert match ordinary { .None => true, .Some(_) => false }
}
""")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=out, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db",
                        self.root / "native.db"], cwd=out, check=True)

    def test_boxed_errors_and_recursive_layouts(self):
        source = self.root / "boxed.rs"
        source.write_text("""
enum Code { Number(i32), Io(std::io::Error), Message(Box<str>) }
struct Detail { code: Code, line: i32 }
struct Failure { detail: Box<Detail> }
fn line(f: &Failure) -> i32 { f.detail.line }
pub fn boxed(x: i32) -> i32 {
    let mut n = x % 7;
    let f = Failure { detail: Box::new(Detail {
        code: Code::Number(x), line: { n += 1; n }
    }) };
    line(&f) + *Box::new(n)
}
fn passthrough(f: Failure) -> Failure { f }
fn inspect(err: std::io::Error) -> bool { err.raw_os_error().is_some() }
struct Node { edge: Option<Box<Edge>> }
struct Edge { node: Node }
fn recursive() -> Node { Node { edge: None } }
""")
        out = self.root / "port"
        report, functions = self.translate(source, out, "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["boxed"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertFalse(functions["recursive"]["todo"])
        self.assertTrue(functions["inspect"]["todo"])
        (out / "handle_test.blood").write_text("""
namespace baport
test "External error identity" {
    let code = Code.Io { field0: BaIoError { kind: .NotFound, message: "x" } }
    let f = Failure { detail: Detail { code: code, line: 42 } }
    let copy = passthrough(move f)
    assert match copy.detail.code { .Io { field0: e } => e.kind == .NotFound && e.message == "x", _ => false }
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_owned_boxes_read_and_mutation_cutoff(self):
        source = self.root / "owned_boxes.rs"
        source.write_text("""
use std::cell::Cell;
struct Node { value: u64, next: Option<Box<Node>> }
struct NodeReader<'a> { value: &'a u64 }
impl Node {
    fn read_borrow(&mut self) -> NodeReader<'_> { NodeReader { value: &self.value } }
    fn get_value(&self) -> u64 { self.value }
    fn set_value(&mut self, n: u64) { self.value = n }
    fn set_shared(&mut self, n: &u64) { self.value = *n }
}
fn pass_box(b: Box<Node>) -> Box<Node> { b }
fn read_box(b: &Box<Node>) -> u64 { b.value + (*b).get_value() }
pub fn roundtrip(x: u32) -> u32 {
    let leaf = Node { value: x as u64, next: None };
    let root = Node { value: 1, next: Some(Box::new(leaf)) };
    let owned = pass_box(Box::new(root));
    let direct = read_box(&owned) as u32;
    let nested = match owned.next { Some(leaf) => leaf.value as u32, None => 0 };
    direct.wrapping_add(nested)
}
pub fn tuple(x: u32) -> u32 {
    let mut pair = Box::new((x, x ^ 5));
    let old = pair.clone();
    pair = Box::new((old.1, 7));
    pair.0.wrapping_add(old.0) ^ pair.1
}
pub fn mutate_roundtrip(x: u32) -> u32 {
    let leaf = Node { value: x as u64, next: None };
    let mut owned = Box::new(Node { value: 1, next: Some(Box::new(leaf)) });
    call_mut(&mut owned, (x as u64).wrapping_add(9));
    owned.value as u32
}
fn write_field(b: &mut Box<Node>, n: u64) { b.value = n; }
fn write_explicit(b: &mut Box<Node>, n: u64) { (*b).value = n; }
fn call_mut(b: &mut Box<Node>, n: u64) { b.set_value(n); }
fn overlap_arg(b: &mut Box<Node>) { b.set_value(b.value); }
fn take_node(n: &mut Node, x: u64) { n.value = x; }
fn explicit_arg(b: &mut Box<Node>, x: u64) { take_node(&mut *b, x); }
fn borrow_result(b: &mut Box<Node>) -> NodeReader<'_> { b.read_borrow() }
fn borrowed_arg(b: &mut Box<Node>, x: &u64) { b.set_shared(x); }
struct MutNode { cell: Cell<u64>, next: Option<Box<MutNode>> }
fn bad_cell(n: u64) -> MutNode { MutNode { cell: Cell::new(n), next: None } }
struct DropNode { next: Option<Box<DropNode>> }
impl Drop for DropNode { fn drop(&mut self) {} }
fn bad_drop() -> DropNode { DropNode { next: None } }
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["roundtrip", "tuple", "mutate_roundtrip"])
        self.assertFalse(functions["pass_box"].get("todo"))
        self.assertFalse(functions["read_box"].get("todo"))
        self.assertEqual(functions["write_field"]["todo"], "mutable Box dereference")
        self.assertEqual(functions["write_explicit"]["todo"], "mutable Box dereference")
        self.assertIsNone(functions["call_mut"]["todo"])
        self.assertEqual(functions["overlap_arg"]["todo"], "mutable Box argument overlap")
        self.assertEqual(functions["explicit_arg"]["todo"], "mutable Box dereference")
        self.assertEqual(functions["borrow_result"]["todo"], "mutable Box borrow result")
        self.assertEqual(functions["borrowed_arg"]["todo"], "mutable Box borrowed argument")
        self.assertEqual(functions["bad_cell"]["todo"], "unsupported item MutNode")
        self.assertEqual(functions["bad_drop"]["todo"], "unsupported item DropNode")

    def test_array_repeat_evaluates_once(self):
        source = self.root / "repeated.rs"
        source.write_text("""
pub fn once(x: i32) -> i32 {
    let mut n = x % 10;
    let mut data = [[{ n += 1; n }; 3]; 2];
    data[1][0] += 2;
    data[0][0] + data[1][0] + n
}
pub fn empty(x: i32) -> i32 {
    let mut n = x % 7;
    let _empty = [{ n += 1; n }; 0];
    n
}
pub fn eager(x: i32) -> i32 {
    let mut n = x % 7;
    let a = { n += 1; n > 0 } & { n *= 3; n < 2 };
    let b = { n -= 2; n < 0 } | { n *= 2; n == 0 };
    n + a as i32 + 2 * b as i32
}
pub fn capacity(x: u32) -> u32 {
    let data = [std::mem::MaybeUninit::<u8>::uninit(); 24];
    x % data.len() as u32
}
pub fn unsupported() -> std::mem::MaybeUninit<String> {
    std::mem::MaybeUninit::uninit()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["once", "empty", "capacity", "eager"])
        self.assertEqual(report["verified_samples"], 128)
        self.assertEqual(report["blocked"], 1)

    def test_discarded_byte_writes_and_padded_static_field(self):
        source = self.root / "bytes.rs"
        source.write_text("""
use std::mem::MaybeUninit;
#[repr(C)]
struct Table { prefix: u8, digits: [u16; 3] }
static TABLE: Table = Table { prefix: 17, digits: [31, 41, 59] };
pub fn fill(buf: &mut [MaybeUninit<u8>], count: &mut usize) {
    buf[{ *count += 1; *count }].write({
        *count *= 2;
        *TABLE.digits.get(*count).unwrap() as u8
    });
    unsafe { buf.get_unchecked_mut(3).write(7) };
}
pub fn returned(buf: &mut [MaybeUninit<u8>]) -> &mut u8 { buf[0].write(42) }
""")
        port = self.root / "port"
        _, items = self.translate(source, port)
        self.assertIsNone(items["fill"]["todo"])
        self.assertTrue(items["returned"]["todo"])
        (port / "bytes_test.blood").write_text("""namespace baport
test "evaluate slot once before byte and preserve unwritten slots" {
    let bytes = [Option<u8>.None; 4]
    let count = 0u64
    fill(mut bytes, mut count)
    assert count == 2
    assert bytes[0].is_none() && bytes[2].is_none()
    assert bytes[1].unwrap_or(0) == 59 && bytes[3].unwrap_or(0) == 7
}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "test.db"],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_phantom_fields_keep_the_enclosing_type(self):
        source = self.root / "markers.rs"
        source.write_text("""
use std::marker::PhantomData;
struct Quantity<Unit> { value: i32, unit: PhantomData<Unit> }
fn quantity<T>(value: i32) -> Quantity<T> {
    Quantity { value, unit: PhantomData }
}
pub fn units(x: i32) -> i32 {
    let a = quantity::<u8>(x);
    let b = quantity::<u16>(42);
    a.value ^ b.value
}
mod custom {
    pub struct PhantomData(pub i32);
}
pub fn ordinary(x: i32) -> i32 { custom::PhantomData(x).0 }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["units", "ordinary"])
        self.assertEqual(report["verified_samples"], 64)
        code = (port / "port.blood").read_text()
        self.assertIn("Quantity<u8>", code)
        self.assertIn("Quantity<u16>", code)

    def test_bit_transmute_and_checked_slice(self):
        source = self.root / "numeric.rs"
        source.write_text("""
pub fn bits(x: u32) -> u32 {
    let f: f32 = unsafe { std::mem::transmute(x) };
    unsafe { std::mem::transmute(f) }
}
pub fn wide(x: u64) -> u64 {
    let f: f64 = unsafe { std::mem::transmute(x) };
    unsafe { std::mem::transmute(f) }
}
pub fn read(x: u32) -> u32 {
    let mut n = 1u32;
    let value = *({ n += 1; [3u32, 5, 7] })
        .get({ n *= 3; (x % 3) as usize }).unwrap();
    value + n
}
pub fn invalid(x: u32) -> i32 {
    unsafe { std::mem::transmute(x) }
}
pub fn other(x: u32) -> u32 {
    unsafe { std::ptr::read_volatile(&x) }
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["bits", "wide", "read", "invalid", "other"]
        )
        self.assertEqual(report["verified_samples"], 160)
        self.assertIsNone(items["invalid"]["todo"])
        self.assertIsNone(items["other"]["todo"])

    def test_owned_generic_vector_and_shared_variant(self):
        source = self.root / "buffer.rs"
        source.write_text("""
use std::cell::Cell;
struct Buffer<T> { data: T, width: i32 }
impl<T> Buffer<T> {
    fn width(&self) -> i32 { self.width }
}
enum Image { Pixels(Buffer<Vec<i32>>), Empty }
fn width(image: &Image) -> i32 {
    match *image { Image::Pixels(ref b) => b.width(), Image::Empty => -1 }
}
pub fn run(x: i32) -> i32 {
    let image = if x < 0 { Image::Empty } else {
        Image::Pixels(Buffer { data: vec![x], width: x })
    };
    width(&image) ^ width(&image).wrapping_add(1)
}
enum State { Count(Cell<i32>) }
fn alias(value: &State) -> i32 {
    match *value { State::Count(ref x) => { x.set(1); x.get() } }
}
struct Fixed<T, const N: usize>([T; N]);
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIn("mutable pattern alias", items["alias"]["todo"])

    def test_local_closure_order_and_short_circuit(self):
        source = self.root / "closures.rs"
        source.write_text("""
pub fn nested(x: i32) -> i32 {
    let pair = |a, b| (b, a - b);
    let mut n = x % 9;
    let (a, b) = pair({ n += 1; n }, { n *= 3; n });
    pair(a, pair(a, b).1).1 + n
}
pub fn cfg_branch(x: i32) -> i32 {
    let force = |x: i32| {
        if cfg!(any()) && std::hint::black_box(true) {
            std::hint::black_box(x)
        } else { x }
    };
    force(force(x))
}
pub fn effect(x: i32) -> i32 {
    let mut n = x % 7;
    if { n += 1; n > 0 } || true { n } else { 0 }
}
pub fn captured(x: i32) -> i32 {
    let f = || x;
    f()
}
pub fn escape(x: i32) -> i32 {
    let f = |v: i32| v;
    let g = f;
    g(x)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["nested", "cfg_branch", "effect", "captured"])
        self.assertEqual(report["verified_samples"], 128)
        self.assertEqual(report["blocked"], 1)
        self.assertTrue(items["escape"]["todo"])

    def test_transitive_specializations_and_recursion(self):
        source = self.root / "instances.rs"
        source.write_text("""
use std::ops::BitXor;
fn mix<T: Copy + BitXor<Output=T>>(a: T, b: T) -> T { a ^ b }
fn layer<T: Copy + BitXor<Output=T>>(a: T, b: T) -> T { mix(a, b) }
fn mix__u32(x: u32) -> u32 { x }
fn repeat<T: Copy + BitXor<Output=T>>(a: T, b: T, n: u32) -> T {
    if n == 0 { a } else { repeat(a ^ b, b, n - 1) }
}
pub fn both(x: u32, y: u64) -> u64 {
    layer(mix__u32(x), 3) as u64 ^ layer(y, 5) ^ repeat(y, 7, x % 8)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        instances = {f["name"]: f for f in report["instances"]}
        self.assertEqual(report["translated"] + report["blocked"], 5)
        self.assertEqual(report["verified_symbols"], ["both"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["mix"]["todo"])
        self.assertIsNone(items["layer"]["todo"])
        self.assertIsNone(items["repeat"]["todo"])
        self.assertEqual(instances["layer__u32"]["calls"], ["mix__u32_2"])
        self.assertEqual(instances["layer__u64"]["calls"], ["mix__u64"])
        self.assertEqual(instances["repeat__u64"]["calls"], ["repeat__u64"])
        self.assertEqual(len(instances), 5)
        for instance in instances.values():
            self.assertIsNone(instance["todo"])
            self.assertFalse(instance["verifiable"])

    def test_concrete_const_arguments(self):
        source = self.root / "lengths.rs"
        source.write_text("""
fn last<T: Copy, const N: usize>(a: [T; N]) -> T { a[N - 1] }
fn outer<const N: usize>(a: [u32; N]) -> u32 { last(a) }
fn choose<const ENABLE: bool, const OFFSET: i16>(x: u32) -> u32 {
    if ENABLE { x.wrapping_add(OFFSET as u32) } else { x }
}
pub fn lengths(n: u32) -> u32 {
    outer([1, n]) ^ outer::<{1 + 1}>([n, 3]) ^ outer([1, 2, 3, n])
}
pub fn flags(n: u32) -> u32 {
    choose::<true, {-7}>(n) ^ choose::<false, 1>(n)
}
fn blocked<const N: usize>(a: [u32; N]) -> u32 { a[0] ^ std::process::id() }
fn relay<const N: usize>(a: [u32; N]) -> u32 { blocked(a) }
pub fn caller(n: u32) -> u32 { relay([n, 2, 3]) }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["lengths", "flags"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertEqual(report["translated"], 5)
        for name in ("outer", "last", "choose"):
            self.assertIsNone(items[name]["todo"])
        instances = {f["name"]: f for f in report["instances"]}
        self.assertEqual(len(instances), 8)
        definitions = "\n".join(p.read_text() for p in port.glob("*.blood") if p.is_file())
        for size in (2, 4):
            self.assertEqual(instances[f"outer__{size}"]["calls"], [f"last__u32_{size}"])
            self.assertEqual(instances[f"last__u32_{size}"]["consts"], [str(size)])
            self.assertIn(f"outer__{size}(a: [u32; {size}])", definitions)
        self.assertEqual(instances["relay__3"]["todo"], "blocked by blocked__3")
        self.assertEqual(items["caller"]["todo"], "blocked by relay__3")
        (port / "generic_test.blood").write_text("""namespace baport
struct Two {}
impl BaConst_usize for Two { fn value() -> u64 { 2 } }
struct Yes {}
impl BaConst_bool for Yes { fn value() -> bool { true } }
struct Neg {}
impl BaConst_i16 for Neg { fn value() -> i16 { -7 } }
test "generic and specialized calls agree" {
    assert last<u32, Two>(move [12, 15]) == 15
    assert outer<Two>(move [1, 2]) == outer__2([1, 2])
    assert choose<Yes, Neg>(5) == 4294967294
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_const_witnesses(self):
        source = self.root / "witnesses.rs"
        source.write_text("""
#[derive(Clone, Copy)]
pub struct Tag<const OFFSET: i16, T, const FLAG: bool> { value: T }
impl<const OFFSET: i16, const FLAG: bool> Tag<OFFSET, u32, FLAG> {
    pub fn amount(&self) -> u32 {
        if FLAG { self.value.wrapping_add(OFFSET as u32) } else { self.value }
    }
    pub fn new(value: u32) -> Self { Self { value } }
}
pub fn forward<const X: bool, const Y: i16>(x: u32) -> u32 {
    Tag::<Y, u32, X>::new(x).amount() ^ Tag::<{-1}, u32, X>::new(x).amount()
}
pub fn code<const C: char>() -> u32 { C as u32 }
pub fn checked<const K: u64>() -> i64 { K.try_into().expect("overflow") }
pub fn select<T: Copy, const COUNT: usize, const C: char>(x: T, y: T) -> T {
    if COUNT == 2 && code::<C>() == 955 { x } else { y }
}
pub fn relay<T: Copy>(x: T, y: T) -> T { select::<T, {1 + 1}, 'λ'>(x, y) }
pub fn concrete(x: u32) -> u32 {
    let mut calls = 0;
    let z = forward::<true, {-5}>({ calls += 1; x });
    relay(z, x) ^ code::<'λ'>() ^ checked::<7>() as u32 ^ calls
}
pub fn write<const N: usize>(x: &mut [u32; N], v: u32) { x[N - 1] = v; }
pub fn read<const N: usize>(x: &[u32; N]) -> u32 { x[N - 1] ^ x.len() as u32 }
pub fn pass<const M: usize>(x: &mut [u32; M], v: u32) -> u32 { write(x, v); read(x) }
pub fn storage<const M: usize>() -> [u32; M] { [4; M] }
pub fn mutate<const M: usize>(mut a: [u32; M]) -> u32 { a[0] = 9; a[0] }
pub fn array_probe(n: u32) -> u32 {
    let mut a = storage::<3>();
    pass(&mut a, n).rotate_left(3) ^ a[2] ^ mutate(a)
}
pub fn wide<const N: u128>() -> u128 { N }
pub fn external(_: std::slice::ArrayWindows<'_, u8, 2>) {}
pub fn effect<const N: u64>(out: &mut u32) -> i64 {
    N.try_into().expect({ *out = 4; "over" })
}
pub fn effect_probe(mut x: u32) -> u32 {
    let value = effect::<7>(&mut x);
    x ^ value as u32
}
pub fn affine<const N: usize>(a: [String; N]) -> usize { a[0].len() }
pub fn refs<const N: usize>(a: [&u32; N]) -> u32 { *a[0] }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["concrete", "array_probe", "effect_probe"])
        self.assertEqual(report["verified_samples"], 96)
        for name in ("storage", "mutate", "affine"):
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(items["refs"]["todo"], "borrowed symbolic array element")
        self.assertIn("unsupported const parameter type", items["wide"]["todo"])
        self.assertIn("external const generic", items["external"]["todo"])
        self.assertIsNone(items["effect"]["todo"])
        self.assertEqual(items["pass"]["mut_params"], [0])
        (port / "generic_test.blood").write_text("""namespace baport
struct Off {}
impl BaConst_bool for Off { fn value() -> bool { false } }
struct High {}
impl BaConst_u64 for High { fn value() -> u64 { 9223372036854775807 } }
test "mixed const parameters" {
    assert forward<BaConst_bool_true, BaConst_i16_neg5>(1) == 4294967292
    assert forward<Off, BaConst_i16_neg5>(1) == 0
    assert checked<High>() == 9223372036854775807
    let output = 0u32
    assert effect<High>(mut output) == 9223372036854775807
    assert output == 4
    assert code<BaConst_char_955>() == 955
    assert select<u32, BaConst_usize_2, BaConst_char_955>(move 5, move 6) == 5
    assert relay<u32>(move 8, move 9) == 8
    let input: [u32; 2] = [3, 4]
    assert pass<BaConst_usize_2>(mut input, 6) == 4
    assert input[1] == 6
    let stored = storage<BaConst_usize_2>()
    assert stored.len() == 2 && stored[1] == 4
    assert mutate<BaConst_usize_2>(move stored) == 9
    assert affine<BaConst_usize_2>(move ["abc", "d"]) == 3
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)
        (port / "generic_test.blood").write_text("""namespace baport
struct TooLarge {}
impl BaConst_u64 for TooLarge { fn value() -> u64 { 9223372036854775808 } }
test "checked conversion overflows" { let ignored = checked<TooLarge>() }
test "effectful conversion overflows" {
    let output = 0u32
    let ignored = effect<TooLarge>(mut output)
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("executed=2 passed=0 failed=2", result.stdout + result.stderr)

    def test_specialized_defaults_propagate_mutation(self):
        source = self.root / "defaults.rs"
        source.write_text("""
trait Acc {
    fn current(&self) -> u32;
    fn accumulate(&self, slot: &mut u32) {
        *slot = slot.wrapping_add(self.current());
    }
}
mod a {
    pub struct Item;
    impl super::Acc for Item { fn current(&self) -> u32 { 2 } }
}
mod b {
    pub struct Item;
    impl super::Acc for Item { fn current(&self) -> u32 { 5 } }
}
pub fn run(mut x: u32) -> u32 {
    a::Item.accumulate(&mut x);
    b::Item.accumulate(&mut x);
    x
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertEqual(len(set(items["run"]["calls"])), 2)
        self.assertEqual(len(report["instances"]), 2)
        for instance in report["instances"]:
            self.assertEqual(instance["mut_params"], [1])
            self.assertRegex(instance["name"], r"^[A-Za-z0-9_]+$")

    def test_specialized_result_capture(self):
        source = self.root / "errors.rs"
        source.write_text("""
fn check<T: Copy>(x: T, fail: bool) -> Result<T, T> {
    if fail { Err(x) } else { Ok(x) }
}
fn relay<T: Copy>(x: T, fail: bool) -> Result<T, T> { Ok(check(x, fail)?) }
pub fn recover(x: i32) -> i32 {
    match relay(x, x < 0) { Ok(n) => n, Err(_) => 42 }
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["recover"])
        self.assertEqual(items["recover"]["fails"], [])
        self.assertEqual(len(report["instances"]), 2)
        for instance in report["instances"]:
            self.assertEqual(instance["fails"], [])

    def test_blocked_specializations_and_growing_types(self):
        source = self.root / "blocked.rs"
        source.write_text("""
fn unsupported(n: u32) -> u32 { n ^ std::process::id() }
fn inner<T: Copy>(x: T) -> u32 { unsupported(5) }
fn outer<T: Copy>(x: T) -> u32 { inner(x) }
pub fn caller(n: u32) -> u32 { outer(n) }
fn grow<T: Copy>(x: T, n: u32) -> u32 {
    if n == 0 { n } else { grow((x, x), n - 1) }
}
pub fn entry(n: u32) -> u32 { grow(n, n) }
""")
        report, items = self.translate(source, self.root / "port")
        instances = {f["name"]: f for f in report["instances"]}
        self.assertEqual(instances["inner__u32"]["todo"], "blocked by unsupported")
        self.assertEqual(instances["outer__u32"]["todo"], "blocked by inner__u32")
        self.assertEqual(items["caller"]["todo"], "blocked by outer__u32")
        self.assertEqual(len(instances), 3)
        self.assertEqual(items["grow"]["todo"], "growing recursive type arguments")
        self.assertEqual(items["entry"]["todo"], "blocked by grow__u32")

    def test_expanded_hir_and_differential_verification(self):
        port = self.root / "port"
        report, items = self.translate(ROOT / "examples/translate/typed.rs", port, "--verify")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 192)
        self.assertCountEqual(
            report["verified_symbols"], ["square", "twice", "dispatch", "total", "recover", "recurse"]
        )
        self.assertEqual(items["update"]["mut_params"], [0])
        self.assertEqual(items["twice"]["mut_params"], [])
        self.assertEqual(items["checked_next"]["fails"], ["BaError0"])
        self.assertEqual(items["recover"]["fails"], [])
        self.assertCountEqual(items["apply"]["calls"], ["Offset_score", "Scale_score"])
        (port / "behavior.blood").write_text('''namespace baport

test "translated values and mutation" {
    assert (try checked_next(2)).ok().unwrap_or(0) == 5
    assert (try checked_next(-7)).is_err()
    assert choose(.Some(42)) == 42
    assert choose(.None) == -1
    let data: [i32; 2] = [4, 7]
    bump(mut data)
    assert data[0] == 5
    assert data[1] == 8
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_only_registered_trait_variants_are_constructed(self):
        source = self.root / "dispatch.rs"
        source.write_text("""
trait Read { fn read(&self) -> i32; }
struct A(i32);
impl Read for A { fn read(&self) -> i32 { self.0 } }
struct B<T>(T);
impl<T> Read for B<T> { fn read(&self) -> i32 { 2 } }
fn caller(x: &dyn Read) -> i32 { x.read() }
pub fn generic(n: i32) -> i32 { caller(&B(n)) }
pub fn concrete(n: i32) -> i32 { caller(&A(n)) }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertIn("missing dispatch variant", items["generic"]["todo"])
        self.assertEqual(report["verified_symbols"], ["concrete"])

    def test_copy_dyn_alias_and_fallible_dispatch(self):
        source = self.root / "alias_dispatch.rs"
        source.write_text("""
pub trait Convert { fn convert(&self, n: i32) -> Result<i32, i32>; }
#[derive(Clone, Copy)]
pub struct Positive(i32);
impl Convert for Positive {
    fn convert(&self, n: i32) -> Result<i32, i32> {
        if n < 0 { Err(self.0) } else { Ok(self.0 + n) }
    }
}
#[derive(Clone, Copy)]
pub struct Negative(i32);
impl Convert for Negative {
    fn convert(&self, n: i32) -> Result<i32, i32> {
        if n == 0 { Err(self.0) } else { Ok(self.0 - n) }
    }
}
pub fn convert_alias(n: i32) -> i32 {
    let positive = Positive(2);
    let object: &dyn Convert = &positive;
    let result = match object.convert(n) {
        Ok(value) => value,
        Err(error) => error - 1,
    };
    result + positive.0
}
pub fn convert_alias_ok(n: i32) -> i32 {
    let positive = Positive(2);
    let object: &dyn Convert = &positive;
    if object.convert(n).is_ok() { 1 } else { 0 }
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--count", "16")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["convert_alias", "convert_alias_ok"])
        self.assertEqual(items["convert_alias"]["fails"], [])
        self.assertEqual(items["convert_alias_ok"]["fails"], [])

    def test_dyn_coercion_preserves_reference_implementer(self):
        source = self.root / "reference_impl.rs"
        source.write_text("""
trait Id { fn id(&self) -> i32; }
#[derive(Clone, Copy)]
struct Item(i32);
impl Id for Item { fn id(&self) -> i32 { self.0 } }
impl Id for &Item { fn id(&self) -> i32 { 2 } }
fn call(x: &dyn Id) -> i32 { x.id() }
pub fn alias(n: i32) -> i32 {
    let item = Item(n);
    let reference = &item;
    let object: &dyn Id = &reference;
    object.id()
}
pub fn argument(n: i32) -> i32 {
    let item = Item(n);
    let reference = &item;
    call(&reference)
}
pub fn single(n: i32) -> i32 {
    let item = Item(n);
    let reference = &item;
    call(reference)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        for name in ("alias", "argument"):
            self.assertIn("missing dispatch variant for &Item", items[name]["todo"])
        self.assertEqual(report["verified_symbols"], ["single"])
        self.assertEqual(report["verified_samples"], 32)

    def test_non_copy_dyn_alias_with_cell_mutation_is_blocked(self):
        source = self.root / "alias_cell.rs"
        source.write_text("""
use std::cell::Cell;
pub trait Touch { fn touch(&self, other: &Cell<i32>) -> i32; }
pub struct Store(Cell<i32>);
impl Touch for Store {
    fn touch(&self, other: &Cell<i32>) -> i32 {
        self.0.set(41);
        other.get()
    }
}
pub fn same_dyn(n: i32) -> i32 {
    let store = Store(Cell::new(n));
    let object: &dyn Touch = &store;
    object.touch(&store.0)
}
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["symbols"], ["Store_touch"])
        self.assertIn("non-Copy local trait object coercion", items["same_dyn"]["todo"])
        self.assertEqual(items["Store_touch"]["mut_params"], [0])

    def test_captured_mutable_dispatch_restores_payload(self):
        source = self.root / "capture_dispatch.rs"
        source.write_text("""
use std::cell::Cell;
pub trait Update { fn add(&self, n: i32) -> Result<i32, i32>; }
pub struct Store(Cell<i32>);
impl Update for Store {
    fn add(&self, n: i32) -> Result<i32, i32> {
        let next = self.0.get() + n;
        self.0.set(next);
        if n < 0 { Err(n) } else { Ok(next) }
    }
}
pub fn change_or_default(store: &dyn Update, n: i32) -> i32 {
    match store.add(n) {
        Ok(value) => value,
        Err(error) => error + 100,
    }
}
fn helper(n: i32) -> Result<i32, i32> {
    if n == 99 { Err(7) } else { Ok(n) }
}
pub fn nested(store: &dyn Update, n: i32) -> Result<i32, i32> {
    let value = match store.add(helper(n)?) {
        Ok(value) => value,
        Err(error) => error + 100,
    };
    Ok(value)
}
pub fn nested_dyn(first: &dyn Update, second: &dyn Update, n: i32) -> Result<i32, i32> {
    let value = match first.add(second.add(n)?) {
        Ok(value) => value,
        Err(error) => error + 100,
    };
    Ok(value)
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(items["change_or_default"]["mut_params"], [0])
        self.assertEqual(items["change_or_default"]["fails"], [])
        self.assertEqual(items["nested"]["mut_params"], [0])
        self.assertEqual(len(items["nested"]["fails"]), 1)
        self.assertEqual(items["nested_dyn"]["mut_params"], [0, 1])
        self.assertEqual(len(items["nested_dyn"]["fails"]), 1)
        (port / "behavior.blood").write_text('''namespace baport

test "captured dynamic failure restores mutated payload" {
    let d = DynUpdate.AsStore(Store { field0: 3 })
    assert change_or_default(mut d, -1) == 99
    assert change_or_default(mut d, 2) == 4
}

test "nested failure propagates and restores dynamic payload" {
    let d = DynUpdate.AsStore(Store { field0: 3 })
    assert (try nested(mut d, 99)).is_err()
    assert nested(mut d, 2)? == 5
    assert nested(mut d, -1)? == 99
    assert nested(mut d, 2)? == 6
}

test "nested dynamic failure propagates past captured outer dispatch" {
    let first = DynUpdate.AsStore(Store { field0: 10 })
    let second = DynUpdate.AsStore(Store { field0: 3 })
    assert (try nested_dyn(mut first, mut second, -1)).is_err()
    assert nested_dyn(mut first, mut second, 2)? == 14
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_specialized_copy_does_not_satisfy_generic_blood_bound(self):
        source = self.root / "specialized.rs"
        source.write_text("""
struct Inner<T>(T);
impl Copy for Inner<i32> {}
impl Clone for Inner<i32> { fn clone(&self) -> Self { *self } }
struct Outer<T: Copy>(T);
fn nested(x: Outer<Inner<i32>>) -> i32 { x.0.0 }
fn indirect(x: Outer<Option<Inner<i32>>>) -> i32 { 1 }
fn supported(x: Outer<i32>) -> i32 { x.0 }
""")
        _, items = self.translate(source, self.root / "port")
        # Affine ownership represents the field moves without needing the
        # specialized Rust Copy impl to exist in Blood.
        for name in ("nested", "indirect", "supported"):
            self.assertIsNone(items[name]["todo"])

    def test_vector_repetition(self):
        source = self.root / "repeated.rs"
        source.write_text("""
pub fn repeated(n: i32) -> i32 {
    let mut step = n;
    let mut data = vec![{ step += 1; step }; { step += 2; 3 }];
    data[0] = step;
    data[0] + data[1] + data[2]
}
pub fn empty(n: i32) -> i32 {
    let mut count = n;
    let data = vec![{ count += 1; 3 }; 0];
    count + data.len() as i32
}
pub fn matrix(n: i32) -> i32 {
    let mut rows = vec![vec![n; 2]; 3];
    rows[0][1] = 19;
    rows[1][1] + rows[0][1]
}
pub fn options(n: i32) -> i32 {
    let mut data = vec![Some(n); 3];
    data[1] = None;
    data[2].unwrap_or(5)
}
struct Special(i32);
impl Clone for Special {
    fn clone(&self) -> Self { Special(self.0 + 1) }
}
pub fn custom(n: i32) -> i32 { vec![Special(n); 3][0].0 }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["repeated", "empty", "matrix", "options"])
        self.assertIn("vector repetition requires Clone", items["custom"]["todo"])

    def test_local_generic_structs_and_enums(self):
        source = self.root / "generic.rs"
        source.write_text("""
#[derive(Clone, Copy)]
struct Point<T> { x: T, y: T }
#[derive(Clone, Copy)]
struct Pair { a: Point<i32>, b: Point<i32> }
#[derive(Clone, Copy)]
enum Choice<A, B> { Left(A), Right(B) }
fn replace<T: Copy>(dst: &mut Point<T>, src: &Point<T>) { *dst = *src; }
fn left<A, B>(item: Choice<A, B>) -> Option<A> {
    match item { Choice::Left(x) => Some(x), _ => None }
}
pub fn points(n: i32) -> i32 {
    let p = Point { x: n, y: 3 };
    let mut pair = Pair { a: p, b: Point { x: 1, y: 2 } };
    replace(&mut pair.b, &p);
    pair.b.x + pair.a.y
}
pub fn choose(n: i32) -> i32 {
    let item = if n < 0 { Choice::Left(n) } else { Choice::Right(1u32) };
    left(item).unwrap_or(42)
}
fn text(p: Point<String>) -> String { p.x }
fn borrowed(p: Point<&i32>) -> i32 { *p.x }
fn add<T: std::ops::AddAssign>(p: &mut Point<T>, x: T) { p.x += x; }
pub fn updated(n: i16) -> i32 {
    let mut p = Point { x: n as i32, y: 4 };
    add(&mut p, 3);
    p.x + p.y
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["points", "choose", "updated"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["text"]["todo"])
        # A shared reference to immutable data without Drop is represented as
        # a deep snapshot; the affine move remains exact here.
        self.assertIsNone(items["borrowed"]["todo"])
        self.assertIsNone(items["add"]["todo"])
        port = self.root / "port"
        (port / "field_test.blood").write_text("""namespace baport
test "field assignment" {
    let p = Point<i32> { x: 7, y: 4 }
    add<i32>(mut p, 3)
    assert p.x == 10 && p.y == 4
    add__i32(mut p, 3)
    assert p.x == 13 && p.y == 4
    assert updated(10) == 17
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)

    def test_float_bits_preserve_payloads(self):
        source = self.root / "bits.rs"
        source.write_text("""
pub fn bits32(x: u32) -> u32 { f32::to_bits(f32::from_bits(x)) }
pub fn bits64(x: u64) -> u64 { f64::from_bits(x).to_bits() }
pub fn negative_zero() -> u32 { f32::to_bits(-0.0) }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["bits32", "bits64", "negative_zero"])
        # Check integer representations so NaN comparisons include the payload.
        assertions = ["namespace baport", "", 'test "IEEE 754 round trips" {']
        for width, patterns in [
            (32, [0x80000000, 0x7F800000, 0xFF800000, 0x7FC12345, 0x7F812345, 1]),
            (64, [0x8000000000000000, 0x7FF0000000000000, 0xFFF0000000000000,
                  0x7FF8123456789ABC, 0x7FF0123456789ABC, 1]),
        ]:
            for bits in patterns:
                assertions.append(f"    assert bits{width}({bits}) == {bits}")
        assertions.append("}")
        (port / "bits.blood").write_text("\n".join(assertions) + "\n")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_byte_search_evaluates_arguments_once_in_order(self):
        manifest = self.root / "Cargo.toml"
        manifest.write_text(
            '[package]\nname="search"\nversion="0.1.0"\nedition="2021"\n[lib]\npath="lib.rs"\n'
            '[dependencies]\nmemchr="=2.8.4"\n'
        )
        (self.root / "lib.rs").write_text("""
pub fn lookup(bytes: &[u8]) -> usize {
    let mut order = 0usize;
    let index = memchr::memchr(
        { order = order * 10 + 1; 42 },
        { order = order * 10 + 2; bytes },
    );
    order * 100 + index.unwrap_or(99)
}
mod local {
    pub fn memchr(_: u8, _: &[u8]) -> Option<usize> { Some(7) }
}
pub fn shadow(bytes: &[u8]) -> usize {
    local::memchr(42, bytes).unwrap_or(99)
}
pub fn vector(bytes: &Vec<u8>) -> usize { memchr::memchr(42, bytes).unwrap_or(99) }
pub fn array(bytes: &[u8; 3]) -> usize { memchr::memchr(42, bytes).unwrap_or(99) }
pub struct Bytes([u8; 3]);
impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.0 }
}
pub fn wrapped(bytes: &Bytes) -> usize { memchr::memchr(42, bytes).unwrap_or(99) }
pub fn indirect(bytes: &Bytes) -> usize { wrapped(bytes) }
""")
        port = self.root / "port"
        report, items = self.translate(manifest, port)
        self.assertIn("overloaded slice dereference", items["wrapped"]["todo"])
        self.assertIn("blocked by wrapped", items["indirect"]["todo"])
        self.assertIn("array", report["symbols"])
        (port / "search_test.blood").write_text("""
namespace baport
test "first match and argument order" {
    let bytes: Vec<u8> = [0, 42, 42]
    let empty: Vec<u8> = []
    assert lookup(bytes) == 1201
    assert lookup(empty) == 1299
    assert shadow(bytes) == 7
    assert vector(bytes) == 1
    assert array([0, 42, 42]) == 1
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_cargo_modules_effects_and_blocked_callers(self):
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[package]\nname="example"\nversion="0.1.0"\nedition="2021"\n')
        src = self.root / "src"
        src.mkdir()
        (src / "lib.rs").write_text("""
mod inner;
use inner::lookup;
pub fn outer() -> Option<String> { lookup() }
pub fn caller(n: i32) -> i32 { inner::unsupported(n) }
pub fn independent(n: i32) -> i32 { (0..n).fold(0, |a, b| a + b) }
""")
        (src / "inner.rs").write_text("""
pub fn lookup() -> Option<String> { std::env::var("BA_TEST").ok() }
pub fn unsupported(n: i32) -> i32 { unsafe { std::ptr::read(&n) } }
""")
        for name in ("first", "cached"):
            port = self.root / name
            report, items = self.translate(manifest, port)
            self.assertEqual(report["blocked"], 2)
            self.assertTrue(report["needs_port"])
            self.assertIn("independent", report["symbols"])
            self.assertIn("inner.rs", items["unsupported"]["location"])
            self.assertEqual(items["outer"]["needs"], ["std.sys.Env"])
            self.assertIn("blocked by unsupported", items["caller"]["todo"])
            self.assertIn("// TODO inner::unsupported", (port / "port.blood").read_text())

    def test_vector_edits(self):
        source = self.root / "edit.rs"
        source.write_text("""
pub fn edit(n: u32) -> u32 {
    let mut order = 0;
    let mut values = vec![1u32, 2, 3];
    values.insert({ order += 1; (n % 4) as usize }, { order *= 3; values[0] + order });
    let value = values.remove({ order += 5; values.len() - 1 });
    order * 10000 + value * 1000 + values[0] * 100 + values[1] * 10 + values[2]
}
fn remove(index: usize) -> u32 {
    let mut data = vec![1, 2];
    data.remove(index)
}
fn insert(index: usize) -> u32 {
    let mut data = vec![1, 2];
    data.insert(index, 3);
    data[2]
}
fn rotate(v: &mut Vec<u32>, index: usize) -> u32 {
    let old = v.remove(index);
    v.insert(0, old);
    old
}
pub fn through_mut(n: u32) -> u32 {
    let mut data = vec![1, 2, 3];
    let old = rotate(&mut data, (n % 3) as usize);
    old * 1000 + data[0] * 100 + data[1] * 10 + data[2]
}
fn owned(data: &mut Vec<String>) -> String { data.remove(0) }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["owned"]["todo"])
        (port / "edits_test.blood").write_text("""namespace baport
test "valid" { assert remove(1) == 2 && insert(2) == 3 }
test "missing" { let ignored = remove(2) }
test "past end" { let ignored = insert(3) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=2", result.stdout + result.stderr)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_step_by(self):
        source = self.root / "stride.rs"
        source.write_text("""
pub fn pipeline(n: u32) -> u32 {
    let mut order = 0;
    let mut visited = 0;
    let sum = ({ order += 1; 0 }..{ order *= 3; 10 })
        .map(|x| { visited += 1; x })
        .filter(|x| x % 3 != 1)
        .step_by({ order += 2; (n % 5 + 1) as usize })
        .enumerate()
        .map(|(i,x)| x + i as u32)
        .sum::<u32>();
    order * 10000 + visited * 100 + sum
}
pub fn large(n: u32) -> u32 {
    let mut sum = 0;
    for value in [n, 2, 3].into_iter().step_by(usize::MAX) {
        sum ^= value;
    }
    sum
}
pub fn nested(n: u32) -> u32 {
    let mut sum = 0;
    for x in (0..=n % 32).step_by(2).skip(1).step_by(3) {
        if x == 8 { continue; }
        sum += x;
    }
    sum
}
pub fn bounds(n: u32) -> u32 {
    let mut count = n % 5;
    for value in (0..=usize::MAX).step_by(usize::MAX) {
        count += 1;
        if value == 0 { continue; }
        count += 2;
    }
    for _ in (1..usize::MAX).step_by(usize::MAX) {
        count += 10;
    }
    for _ in (1u8..=255).step_by(256) { count += 1; }
    for _ in (0u16..=65535).step_by(65535) { count += 2; }
    for _ in (1u32..=u32::MAX).step_by(usize::MAX) { count += 3; }
    count
}
fn empty(step: usize) -> usize { (0..0).step_by(step).count() }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 128)
        (port / "step_test.blood").write_text("""namespace baport
test "nonzero" { assert empty(1) == 0 }
test "zero even on empty input" { let ignored = empty(0) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=1", result.stdout + result.stderr)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_indexed_grouped_iterators(self):
        source = self.root / "indexed.rs"
        source.write_text("""
fn data(n: usize) -> Vec<u8> { (0..n).map(|x| (x * 37 + x / 3) as u8).collect() }
pub fn exact_step(n: u32, raw_stride: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.chunks_exact(4).step_by(raw_stride as usize % 7 + 1).map(|c| c[0] as u64 + c[3] as u64).sum()
}
pub fn chunks_tail(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.chunks(3).map(|c| c.len() as u64 * 100 + c[0] as u64).sum()
}
fn byte_size<'a>(xs: impl ExactSizeIterator<Item = &'a [u8; 4]>) -> usize {
    let n = xs.len();
    let mut t = 0;
    for p in xs { t += p[1] as usize; }
    n * 1000 + t
}
pub fn as_chunks_arg(n: u32, raw_stride: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let (p, _) = x.as_chunks::<4>();
    byte_size(p.iter().step_by(raw_stride as usize % 7 + 1)) as u64
}
pub fn as_chunks_arg_plain(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let (p, _) = x.as_chunks::<4>();
    byte_size(p.iter()) as u64
}
pub fn as_chunks_arg_direct(n: u32, raw_stride: u32) -> u64 {
    let x = data((n % 1000) as usize);
    byte_size(x.as_chunks::<4>().0.iter().step_by(raw_stride as usize % 7 + 1)) as u64
}
pub fn as_chunks_positions(n: u32, raw_stride: u32, skip: u32, take: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let (p, _) = x.as_chunks::<4>();
    byte_size(p.iter().rev().skip((skip % 300) as usize).step_by(raw_stride as usize % 7 + 1).take((take % 300) as usize)) as u64
}
pub fn as_chunks_temporary(n: u32, raw_stride: u32) -> u64 {
    byte_size(data((n % 1000) as usize).as_chunks::<4>().0.iter().step_by(raw_stride as usize % 7 + 1)) as u64
}
pub fn as_chunks_tail(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let (p, rest) = x.as_chunks::<4>();
    (p.len() * 100 + rest.len() + rest.first().copied().unwrap_or(0) as usize) as u64
}
pub fn as_chunks_direct_rest(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let rest = x.as_chunks::<4>().1;
    (rest.len() * 100 + rest.first().copied().unwrap_or(0) as usize) as u64
}
pub fn as_chunks_direct_read(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let len = x.as_chunks::<4>().0.len() as u64;
    let at = if len > 1 { x.as_chunks::<4>().0[1][1] as u64 } else { 0 };
    len * 100 + at
}
pub fn split_reassigned(seed: u32) -> u32 {
    let t = ["a,b;c,,d", ",", "", "è,ù;x", "one,two,three"][(seed % 5) as usize];
    let mut s: &str = t; let mut keep: Vec<&str> = Vec::new(); let mut last = "none"; let mut h = 0u32;
    for p in s.split(',') { s = "changed"; keep.push(p); if p.len() > last.len() % 3 { last = p; } h = h * 7 + s.len() as u32 + p.len() as u32; }
    h + keep.iter().map(|x| x.len() as u32).sum::<u32>() + last.len() as u32 * 3
}
pub fn split_temporary(seed: u32) -> u32 {
    let t = ["a,b;c,,d", ",", "", "è,ù;x", " one,two,three "][(seed % 5) as usize];
    let mut n = 0u32; for p in t.to_uppercase().split(',') { n = n * 3 + p.len() as u32; }
    for p in t.trim().split(',') { n = n * 3 + p.len() as u32; }
    let mut m = t; for p in m.trim().split(',') { m = p; n = n * 3 + m.len() as u32; } n
}
pub fn as_chunks_owned(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    let (p, _) = x.as_chunks::<4>();
    let v: Vec<[u8; 4]> = p.to_vec();
    v.len() as u64 + p.first().map_or(0, |c| c[3] as u64) + p.last().map_or(0, |c| c[1] as u64)
}
pub fn windows_sum(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.windows(3).step_by(2).map(|w| w[0] as u64 + w[2] as u64).sum()
}
pub fn positional(n: u32, raw_stride: u32, skip: u32, take: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.iter().copied().skip((skip % 1200) as usize).step_by(raw_stride as usize % 7 + 1).take((take % 1200) as usize).map(u64::from).sum()
}
fn temporary_vec(n: u32) -> Vec<u64> {
    vec![n as u64, 2, 3, 4]
}
pub fn rev_temporary(n: u32) -> u64 {
    temporary_vec(n).iter().rev().copied().sum::<u64>()
}
pub fn chunks_temporary(n: u32) -> u64 {
    temporary_vec(n).chunks_exact(2).map(|c| c[0] + c[1]).sum::<u64>()
}
#[derive(Clone)]
pub struct ZipPayload(pub u64);
pub fn zip_noncopy_right(n: u32) -> u64 {
    let right = [ZipPayload(n as u64), ZipPayload(7)];
    [1u64, 2].iter().zip(right.iter()).map(|(a, b)| *a + b.0).sum::<u64>()
}
pub fn zip_noncopy_left(n: u32) -> u64 {
    let left = [ZipPayload(n as u64), ZipPayload(7)];
    left.iter().zip([1u64, 2].iter()).map(|(a, b)| a.0 + *b).sum::<u64>()
}
pub fn reversed(n: u32, skip: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.iter().copied().rev().skip((skip % 1200) as usize).step_by(2).map(u64::from).sum()
}
pub fn range_positions(n: u32, raw_stride: u32, skip: u32) -> u64 {
    (0..(n % 1000) as usize).skip((skip % 1200) as usize).step_by(raw_stride as usize % 7 + 1).map(|x| x as u64).sum()
}
pub fn effect_order(n: u32) -> u64 {
    let n = n % 1000;
    let mut seen = 0u64;
    let out = (0..n as usize).map(|x| { seen += 1; x as u64 }).step_by(2).sum::<u64>();
    seen * 1000 + out
}
pub fn nested_steps(n: u32, a: u32, b: u32) -> u64 {
    (0..(n % 1000) as usize).step_by((a % 5 + 1) as usize).step_by((b % 5 + 1) as usize).map(|x| x as u64).sum()
}
pub fn rev_take(n: u32, take: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.iter().copied().rev().take((take % 1200) as usize).map(u64::from).sum()
}
pub fn take_rev(n: u32, take: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.iter().copied().take((take % 1200) as usize).rev().map(u64::from).sum()
}
pub fn double_rev(n: u32) -> u64 {
    let x = data((n % 1000) as usize);
    x.iter().copied().rev().rev().step_by(3).map(u64::from).sum()
}
pub fn zip_ranges(n: u32, m: u32) -> u64 {
    (0..(n % 100) as usize).zip(5..(m % 100) as usize).map(|(x, y)| (x + y) as u64).sum()
}
pub fn zip_positioned(n: u32) -> u64 {
    let a = data((n % 100) as usize);
    let b = data((n.wrapping_add(3) % 100) as usize);
    a.iter().copied().step_by(2).zip(b.iter().copied().skip(1)).map(|(x, y)| x as u64 + y as u64).sum()
}
pub fn zip_grouped(n: u32) -> u64 {
    let a = data((n % 100) as usize);
    let b = data((n.wrapping_add(3) % 100) as usize);
    a.chunks_exact(3).step_by(2).zip(b.chunks_exact(2).rev()).map(|(x, y)| x[0] as u64 + y[0] as u64).sum()
}
pub fn split_empty_pattern(n: u32) -> u64 {
    let text = if n % 2 == 0 { "aé" } else { "" };
    text.split("").map(|x| x.len() as u64 * 10 + x.bytes().next().unwrap_or(0) as u64).sum()
}
pub fn split_multibyte_pattern(n: u32) -> u64 {
    let text = if n % 2 == 0 { "aébxé" } else { "é" };
    text.split("é").map(|x| x.len() as u64).sum()
}
pub fn split_store_lines(n: u32) -> u64 {
    let text = "a\\nbb\\nccc";
    let mut stored = Vec::new();
    for line in text.split('\\n') { stored.push(line); }
    stored.len() as u64 + stored[(n % 3) as usize].len() as u64
}
pub fn split_rebind_store_lines(n: u32) -> u64 {
    let text = "a\\nbb\\nccc";
    let mut stored = Vec::new();
    for line in text.split('\\n') {
        let row = line;
        stored.push(row);
    }
    stored.len() as u64 + stored[(n % 3) as usize].len() as u64
}
pub fn split_branch_store_lines(n: u32) -> u64 {
    let text = "a\\nbb\\nccc";
    let mut stored = Vec::new();
    for line in text.split('\\n') {
        let row = if line.len() > 1 { line } else { line };
        stored.push(row);
    }
    stored.len() as u64 + stored[(n % 3) as usize].len() as u64
}
pub fn split_mixed_store_lines(n: u32) -> u64 {
    let text = "a\\nbb\\nccc";
    let mut stored = Vec::new();
    for line in text.split('\\n') {
        let row = if line.len() > 1 { line } else { "z" };
        stored.push(row);
    }
    stored.len() as u64 + stored[(n % 3) as usize].len() as u64
}
pub fn zip_map_left(n: u32) -> u64 {
    let calls = std::cell::Cell::new(0u64);
    let total: u64 = [n % 3, 2].iter().map(|x| {
        calls.set(calls.get() + 1);
        (*x as u64) + 1
    }).zip([4u64, 5, 6].iter()).map(|(a, b)| a + *b).sum();
    total * 100 + calls.get()
}
pub fn zip_effect_order(n: u32) -> u64 {
    let order = std::cell::Cell::new(0u64);
    let total: u64 = [n % 3, 2].iter().map(|x| {
        order.set(order.get() * 10 + 1);
        (*x as u64) + 1
    }).zip([4u64, 5].iter().map(|y| {
        order.set(order.get() * 10 + 2);
        *y
    })).map(|(a, b)| a + b).sum();
    total * 100000 + order.get()
}
pub fn zip_map_left_short(n: u32) -> u64 {
    let calls = std::cell::Cell::new(0u64);
    let total: u64 = [n % 3, 2].iter().map(|x| {
        calls.set(calls.get() + 1);
        (*x as u64) + 1
    }).zip([4u64].iter()).map(|(a, b)| a + *b).sum();
    total * 100 + calls.get()
}
pub fn zip_grouped_effect_short(n: u32) -> u64 {
    let calls = std::cell::Cell::new(0u64);
    let total: u64 = [n % 3, 2, 4, 8, 16].chunks(2).map(|x| {
        calls.set(calls.get() + 1);
        x[0] as u64
    }).zip([4u64].iter()).map(|(a, b)| a + *b).sum();
    total * 100 + calls.get()
}
pub fn zip_step_effect_short(n: u32) -> u64 {
    let calls = std::cell::Cell::new(0u64);
    let total: u64 = [n % 3, 2, 4, 8, 16].iter().step_by(2).map(|x| {
        calls.set(calls.get() + 1);
        (*x as u64) + 1
    }).zip([4u64].iter()).map(|(a, b)| a + *b).sum();
    total * 100 + calls.get()
}
pub fn index_overflow(x: u32) -> u64 {
    let mut total = x as u64;
    for value in (0..usize::MAX).step_by(usize::MAX) { total = total.rotate_left(1) ^ value as u64; }
    for value in (0..usize::MAX).step_by(usize::MAX - 1) { total = total.rotate_left(1) ^ value as u64; }
    for value in (0..usize::MAX).skip(usize::MAX - 2).step_by(1) { total = total.rotate_left(1) ^ value as u64; }
    total
}
pub fn argument_order(n: u32) -> u64 {
    let mut order = 0u64;
    let x = data((n % 1000) as usize);
    let sum = x
        .chunks({ order = order * 10 + 1; 3 })
        .skip({ order = order * 10 + 2; 1 })
        .step_by({ order = order * 10 + 3; 2 })
        .take({ order = order * 10 + 4; 5 })
        .map(|c| c[0] as u64)
        .sum::<u64>();
    order * 1000 + sum
}
fn zero_step(n: u32) -> usize {
    let x = data((n % 32) as usize);
    x.chunks_exact(4).step_by(0).count()
}
fn zero_chunks(n: u32) -> usize {
    let x = data((n % 32) as usize);
    x.chunks(0).count()
}
fn zero_exact(n: u32) -> usize {
    let x = data((n % 32) as usize);
    x.chunks_exact(0).count()
}
fn zero_windows(n: u32) -> usize {
    let x = data((n % 32) as usize);
    x.windows(0).count()
}
fn zero_as_chunks_direct_step(n: u32) -> usize {
    let x = data((n % 32) as usize);
    byte_size(x.as_chunks::<4>().0.iter().step_by(0))
}
fn as_chunks_oob(n: u32) -> u8 {
    let x = data((n % 8) as usize);
    x.as_chunks::<4>().0[1][0]
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "8")
        self.assertEqual(report["verified_samples"], 328)
        code = (port / "port.blood").read_text()
        body = code.split("pub fn rev_temporary", 1)[1].split("pub fn reversed", 1)[0]
        self.assertNotIn("temporary_vec(n)[", body)
        self.assertNotIn("temporary_vec(n).len()", body)
        body = code.split("pub fn chunks_temporary", 1)[1].split("pub fn reversed", 1)[0]
        self.assertNotIn("temporary_vec(n)[", body)
        self.assertNotIn("temporary_vec(n).len()", body)
        (port / "panic_test.blood").write_text("""namespace baport
test "nonzero stride" { assert exact_step(8, 1) == exact_step(8, 9) }
test "zero step_by" { let ignored = zero_step(8) }
test "zero chunks" { let ignored = zero_chunks(8) }
test "zero chunks_exact" { let ignored = zero_exact(8) }
test "zero windows" { let ignored = zero_windows(8) }
test "zero direct as_chunks step" { let ignored = zero_as_chunks_direct_step(8) }
test "direct as_chunks out of bounds" { let ignored = as_chunks_oob(2) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=6", result.stdout + result.stderr)

    def test_split_rows_read_without_text_copies(self):
        source = self.root / "split_read.rs"
        source.write_text("""
pub fn read_rows(text: &str) -> usize {
    let mut total = 0;
    for line in text.split('\\n') {
        total += line.len() * 10 + line.as_bytes().first().copied().unwrap_or(0) as usize;
    }
    total
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port)
        self.assertIsNone(items["read_rows"]["todo"])
        body = (port / "port.blood").read_text().split("pub fn read_rows", 1)[1]
        self.assertNotIn("to_owned()", body)
        self.assertNotIn("baPart8).clone()", body)
        # Escape line endings in the Blood literal; Python text-mode writes
        # on Windows otherwise turn the input itself into CRLF.
        (port / "split_read_test.blood").write_text(r"""namespace baport
test "read split rows" { assert read_rows("a\nbb\n") == 225 }
test "read CRLF rows" { assert read_rows("a\r\nbb\r\n") == 245 }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_unobservable_copy_elision(self):
        source = self.root / "copy_elision.rs"
        source.write_text("""
pub struct Big { pub data: [u64; 32] }
fn read_big(x: &Big) -> u64 { x.data[0] + x.data[31] }
fn read_box(x: &Box<Big>) -> u64 { x.data[1] }
pub fn struct_args(n: u32) -> u64 {
    let x = Big { data: [7; 32] };
    let mut acc = 0u64;
    for _ in 0..(n % 1000) { acc += read_big(&x); }
    acc
}
pub fn box_reads(n: u32) -> u64 {
    let x = Box::new(Big { data: [9; 32] });
    let mut acc = 0u64;
    for _ in 0..(n % 1000) { acc += read_box(&x); }
    acc
}
pub fn push_text(n: u32) -> u64 {
    let part = "abcdef";
    let mut s = String::new();
    for _ in 0..(n % 1000) { s.push_str(part); }
    s.len() as u64
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "8")
        self.assertEqual(report["verified_samples"], 24)
        generated = (port / "port.blood").read_text()
        self.assertNotIn("read_big((", generated)
        self.assertNotIn("read_box((", generated)
        self.assertNotIn("std.text.push(mut s, (part).clone())", generated)

    def test_copy_and_skip(self):
        source = self.root / "copy_skip.rs"
        source.write_text("""
fn copy_slice(x: &[u32]) -> Vec<u32> { x.to_vec() }
pub fn copies(x: u32) -> u32 {
    let mut calls = 0;
    let original = ({ calls += 1; [x, calls] }).to_vec();
    let mut a = original.to_vec();
    let mut b = copy_slice(&original);
    a[0] = 0;
    b[1] = 0;
    b.push(x);
    original[0].wrapping_add(b[2]) ^ (original[1] * 10 + calls * 100 + a[1])
}
pub fn skipped(x: u32) -> u32 {
    let mut state = 1;
    let total = ({ state += 2; [state, 4, 5, 6] }).into_iter()
        .skip({ state *= 3; (x % 6) as usize })
        .enumerate().map(|(i, v)| v + i as u32).sum::<u32>();
    state * 100 + total
}
pub fn filtered(x: u32) -> u32 {
    let mut seen = 0;
    let count = (0..8).map(|n| { seen += 1; n }).filter(|n| n % 2 == 0)
        .skip(x as usize).skip(1).count();
    seen * 100 + count as u32
}
fn generic<T: Copy>(x: &[T]) -> Vec<T> { x.to_vec() }
fn generic_index_push<T: Copy>(x: &[T]) -> Vec<T> { let mut out = Vec::new(); out.push(x[0]); out }
fn strings(x: &[String]) -> Vec<String> { x.to_vec() }
struct Data([u32; 2]);
impl std::ops::Deref for Data {
    type Target = [u32];
    fn deref(&self) -> &[u32] { &self.0 }
}
fn custom(x: Data) -> Vec<u32> { x.to_vec() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["copies", "skipped", "filtered"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["generic"]["todo"])
        self.assertIsNone(items["generic_index_push"]["todo"])
        for name in ["strings", "custom"]:
            self.assertIn("to_vec", items[name]["todo"])

    def test_option_callbacks_and_tuple_patterns(self):
        source = self.root / "option_callbacks.rs"
        source.write_text("""
pub fn callbacks(n: i32) -> i32 {
    let mut state = 0;
    let value = ({ state += 1; if n < 0 { None } else { Some(n) } })
        .map(|x| { state *= 3; x % 5 })
        .and_then(|x| { state += 7; if x == 0 { None } else { Some(x) } })
        .is_some_and(|x| { state *= 2; x > 1 });
    state + value as i32
}
pub fn eager(n: i32) -> i32 {
    let mut state = 1;
    let value = ({ state += 3; if n < 0 { None } else { Some(1) } })
        .or({ state *= 5; Some(state) });
    state + value.unwrap()
}
pub fn nested(n: i32) -> i32 {
    let pair = if n < 0 { None } else { Some((n % 3, 4)) };
    match (pair, Some(2)) {
        (Some((0, x)), Some(y)) => x + y,
        (Some((x, _)), _) => x,
        _ => -1,
    }
}
pub fn snapshot(n: i32) -> i32 {
    let mut offset = 1;
    let value = Some(n % 10).map(move |x| { offset += 4; x + offset });
    offset + value.unwrap()
}
pub fn borrowed(n: i32) -> i32 { Some(&n).map(|x| *x).unwrap() }
pub fn early(n: i32) -> i32 { Some(n).map(|x| { return x; }).unwrap() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["callbacks", "eager", "nested", "snapshot", "borrowed"]
        )
        self.assertEqual(report["verified_samples"], 160)
        self.assertIsNone(items["borrowed"]["todo"])
        self.assertIn("early return", items["early"]["todo"])

    def test_option_unwrap(self):
        source = self.root / "unwrap.rs"
        source.write_text("""
pub fn present(x: u32) -> u32 {
    let mut n = 0;
    let item = ({ n += 1; Some(x) }).unwrap();
    item ^ n
}
pub fn mapped(x: u32) -> u32 {
    [Some(x), Some(1)].into_iter().map(Option::unwrap).fold(0, |a,b| a ^ b)
}
pub fn direct(x: u32) -> u32 {
    let mut order = 0;
    let v = ({ order += 1; Option::unwrap })({ order *= 3; Some(x) });
    order ^ v
}
fn callback(x: u32) -> u32 {
    [Some(x)].into_iter().map({ let _ = x; Option::unwrap }).sum()
}
fn increment(x: u32) -> u32 { x.checked_add(1).unwrap() }
fn missing(x: Option<Vec<u32>>) -> Vec<u32> { x.unwrap() }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["present", "mapped", "direct"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIn("iterator callback", items["callback"]["todo"])
        self.assertIsNone(items["missing"]["todo"])
        (port / "unwrap_test.blood").write_text("""namespace baport
test "some" { assert increment(0) == 1 }
test "none" { let ignored = increment(4294967295) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=1", result.stdout + result.stderr)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_partial_port_verifies_only_supported_exports(self):
        source = self.root / "partial.rs"
        source.write_text("""
fn generic<T>(x: T) -> T { x }
pub fn via_item(x: i32) -> i32 { let f: fn(i32) -> i32 = generic::<i32>; f(x) }
pub fn effect(x: i32) -> i32 {
    use std::sync::atomic::{AtomicI32, Ordering};
    static COUNT: AtomicI32 = AtomicI32::new(0);
    COUNT.fetch_add(x, Ordering::SeqCst)
}
fn helper(mut x: i32) -> i32 { x += 1; x }
pub fn good(x: i32) -> i32 { crate::helper(x) }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edition", "2021")
        self.assertCountEqual(report["verified_symbols"], ["via_item", "good"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertTrue(items["effect"]["todo"])
        self.assertIsNone(items["generic"]["todo"])
        self.assertTrue(report["needs_port"])

    def test_bench_preserves_analyzed_debug_configuration(self):
        source = self.root / "config.rs"
        source.write_text("""
#[cfg(debug_assertions)]
fn value() -> i32 { 1 }
#[cfg(not(debug_assertions))]
fn value() -> i32 { 2 }
pub fn add(x: i32) -> i32 { x + crate::value() }
""")
        report, _ = self.translate(source, self.root / "port", "--bench", "--count", "4")
        self.assertEqual(report["verified_symbols"], ["add"])
        self.assertEqual(report["verified_samples"], 4)

    def test_hygienic_locals(self):
        source = self.root / "locals.rs"
        source.write_text("""
macro_rules! add { ($v:expr) => {{ let x = 2; x + $v }}; }
pub fn hygiene(x: i32) -> i32 { add!(x) }
pub fn ref_alias(x: i32) -> i32 {
    let cell = std::cell::Cell::new(x);
    let ref alias = cell;
    alias.set(42);
    cell.get()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["hygiene", "ref_alias"])

    def test_uppercase_macro_bindings_are_blood_locals(self):
        source = self.root / "uppercase_macro.rs"
        source.write_text("""
macro_rules! tuple_binding {
    ($A:ident) => {
        pub fn uppercase_macro_binding(x: u32) -> u32 {
            let ($A, z) = ((x % 100, x.wrapping_add(1)), 3);
            $A.0.wrapping_add(z)
        }
    };
}
tuple_binding!(K);
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["uppercase_macro_binding"])

    def test_aliased_cell_arguments_are_blocked(self):
        source = self.root / "alias.rs"
        source.write_text("""
use std::cell::Cell;
fn write_read(a: &Cell<i32>, b: &Cell<i32>) -> i32 {
    a.set(41);
    b.get()
}
pub fn same_cell(n: i32) -> i32 {
    let cell = Cell::new(n);
    write_read(&cell, &cell)
}
pub fn same_cell_indirect(n: i32) -> i32 {
    let cell = Cell::new(n);
    let first = &cell;
    let second = first;
    write_read(first, second)
}
pub fn through_caller(n: i32) -> i32 { same_cell_indirect(n) }
pub fn distinct_cells(n: i32) -> i32 {
    let first = Cell::new(n);
    let second = Cell::new(n + 1);
    write_read(&first, &second)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--count", "16")
        self.assertIn("aliased mutable argument", items["same_cell"]["todo"])
        self.assertIn("aliased mutable argument", items["same_cell_indirect"]["todo"])
        self.assertIn("blocked by", items["through_caller"]["todo"])
        self.assertEqual(report["verified_symbols"], ["distinct_cells"])
        self.assertCountEqual(report["symbols"], ["write_read", "distinct_cells"])

    def test_named_ranges_evaluate_fields_in_source_order(self):
        source = self.root / "ranges.rs"
        source.write_text("""
use std::ops::Range;
pub fn named(n: i32) -> i32 { (Range { end: 4, start: 1 }).sum::<i32>() + n }
pub fn ordered(n: i32) -> i32 {
    let mut start = 0;
    let mut total = n;
    for x in (Range { end: { start += 1; 4 }, start }) {
        total += x;
    }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["named", "ordered"])

    def test_fold_evaluates_sources_before_seed_and_adapters_after(self):
        source = self.root / "fold.rs"
        source.write_text("""
pub fn bounded(n: i32) -> i32 {
    let mut end = 3;
    (0..end).fold({ end = 0; n }, |a, b| a + b) + end
}
pub fn inclusive(n: i32) -> i32 {
    let end = std::cell::Cell::new(3);
    (1..=end.get()).filter(|x| *x > end.get()).map(|x| x + end.get())
        .fold({ end.set(1); n }, |a, b| a + b)
}
pub fn snapshot(n: i32) -> i32 {
    let mut data = [n, 2];
    data.into_iter().fold({ data[0] = 0; 0 }, |a, b| a + b) + data[0]
}
pub fn borrowed(n: i32) -> i32 {
    let mut data = [n, 2];
    data.iter_mut().fold(0, |a, b| { *b += 1; a + *b }) + data[0]
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(
            report["verified_symbols"], ["bounded", "inclusive", "snapshot", "borrowed"]
        )

    def test_take_limits_upstream_effects(self):
        source = self.root / "take.rs"
        source.write_text("""
pub fn limited(n: u32) -> u32 {
    let mut order = 1;
    let mut calls = 0;
    let result = ({ order += 2; [2u32, 3, 4, 5, 6] }).into_iter()
        .map(|x| { calls += 1; x })
        .filter(|x| x % 2 == 0)
        .take({ order *= 3; (n % 5) as usize })
        .filter(|x| *x == 6)
        .fold({ order += 1; order }, |a, b| a + b);
    calls * 100 + result
}
pub fn nested(n: u32) -> u32 {
    let mut calls = 0;
    let last = (1..10).map(|x| { calls += 1; x })
        .take(5).skip(1).take((n % 6) as usize).nth(1);
    calls * 10 + last.unwrap_or(0)
}
pub fn edited(n: u32) -> u32 {
    let mut a = [1u32, 2, 3];
    for v in a.iter_mut().take(n as usize) { *v += 1; }
    a[0] + 10 * a[1] + 100 * a[2]
}
pub fn text(n: u32) -> u32 {
    let s: String = "aé水𐍈".chars().skip(1).take(n as usize).collect();
    s.len() as u32 + s.chars().map(|c| c as u32).sum::<u32>()
}
fn strings() -> String { ["a", "b"].into_iter().collect() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["limited", "nested", "edited", "text"])
        self.assertEqual(report["verified_samples"], 128)
        # Collecting string slices into String is exact concatenation, so the
        # former non-char string iterator limitation is intentionally lifted.
        self.assertIsNone(items["strings"]["todo"])

    def test_mutable_places_and_derived_defaults(self):
        source = self.root / "places.rs"
        source.write_text("""
#[derive(Default, Clone, Copy)] pub struct B { pub w: f32, pub c: [u32; 3], pub n: u32, pub o: Option<i64> }
#[derive(Clone, Copy)] pub struct H(pub i64);
impl Default for H { fn default() -> Self { H(7) } }
#[derive(Default, Clone, Copy)] pub struct K { pub h: H, pub t: i64 }
#[derive(Default, Clone, Copy)] pub struct T1(pub i64, pub bool);
pub fn fresh() -> B { B::default() }
pub fn custom() -> K { K::default() }
pub fn tup() -> T1 { T1::default() }
pub fn many() -> [B; 4] { [B::default(); 4] }
pub fn bump(b: &mut [B; 4], i: usize, rgb: [u32; 3]) -> u32 {
    let mut j = i;
    let s = &mut b[j % 5];
    j += 1;
    s.n += 1;
    for (sum, v) in s.c.iter_mut().zip(rgb) { *sum += v; }
    s.w = 2.5;
    s.n + j as u32
}
pub fn pair(v: &mut Vec<i64>, w: &[i64]) { for (a, &b) in v[..].iter_mut().zip(w) { *a = *a * 2 + b; } }
pub fn part(v: &mut [i64], w: &[i64]) -> i64 { let mut n = 0; for (a, b) in v.iter_mut().zip(w.iter()) { if *b < 0 { continue; } *a += *b; n += *a; } n }
pub fn whole(mut n: i64) -> i64 { let r = &mut n; *r += 1; *r *= 3; n }
pub fn nested(v: &mut Vec<Vec<i64>>, i: usize) -> i64 { let row = &mut v[i]; row.push(9); let c = &mut row[0]; *c += 1; *c }
pub fn again(v: &mut [i64], i: usize, j: usize) { let mut r = &mut v[i]; *r = 1; r = &mut v[j]; *r = 2; }
pub fn give(v: &mut [B; 4], i: usize) -> u32 { let s = &mut v[i]; helper(s); s.n }
fn helper(b: &mut B) { b.n += 5; }
pub fn top(c: &[u32; 3]) -> u32 { *c.iter().max().unwrap() * 100 + *c.iter().min().unwrap() }
pub fn both(a: &[i64], b: &[i64]) -> i64 {
    if let (Some(x), Some(y)) = (a.iter().min(), b.iter().max()) { x * 10 + y } else { -1 }
}
""")
        port = self.root / "port"
        _, items = self.translate(source, port)
        todo = {name: item["todo"] for name, item in items.items() if item["todo"]}
        self.assertEqual(set(todo), {"custom", "pair", "again"})
        self.assertIn("default", todo["custom"])
        self.assertEqual(todo["pair"], "zip source")
        self.assertEqual(todo["again"], "local mutable reference alias")
        (port / "places_test.blood").write_text("""namespace baport
test "mutable places" {
    let f: B = fresh()
    assert f.n == 0 && f.w == 0.0f32 && f.c[2] == 0
    let b: [B; 4] = many()
    assert bump(mut b, 6, [3, 4, 5]) == 8
    assert b[1].n == 1 && b[1].w == 2.5f32 && b[1].c[0] == 3 && b[1].c[2] == 5 && b[0].n == 0
    assert bump(mut b, 6, [3, 4, 5]) == 9 && b[1].c[1] == 8
    assert give(mut b, 1) == 7 && b[1].n == 7
    let v: Vec<i64> = [1, 2, 3]
    let w: Vec<i64> = [10, -1]
    assert part(mut v, w) == 11 && v[0] == 11 && v[1] == 2 && v[2] == 3
    assert whole(4) == 15
    let vv: Vec<Vec<i64>> = [[1], [2]]
    assert nested(mut vv, 1) == 3 && vv[1].len() == 2 && vv[1][0] == 3 && vv[1][1] == 9 && vv[0].len() == 1
    let c: [u32; 3] = [4, 9, 2]
    assert top(c) == 902
    let none: Vec<i64> = []
    assert both(v, w) == 30 && both(none, w) == -1
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_iterator_parameters_and_array_patterns(self):
        source = self.root / "stream.rs"
        source.write_text("""
pub fn total(xs: impl Iterator<Item = u32>) -> u32 { let mut n = 0; for (i, x) in xs.enumerate() { n += x * (i as u32 + 1); } n }
pub fn first(xs: impl Iterator<Item = u32>) -> u32 { for x in xs { return x; } 0 }
pub fn size<'a>(xs: impl ExactSizeIterator<Item = &'a [u8; 4]>) -> usize { let n = xs.len(); let mut t = 0; for p in xs { t += p[1] as usize; } n * 1000 + t }
pub fn chunks(v: &[u8], step: usize) -> usize { let (p, _) = v.as_chunks::<4>(); size(p.iter().step_by(step)) }
pub fn chunks_direct(v: &[u8], step: usize) -> usize { size(v.as_chunks::<4>().0.iter().step_by(step)) }
pub fn chunks_len(v: &[u8]) -> usize { v.as_chunks::<4>().0.len() }
pub fn chunk_at(v: &[u8], i: usize) -> usize { v.as_chunks::<4>().0[i][1] as usize }
pub fn mapped(v: &[u32]) -> u32 { total(v.iter().map(|x| x * 2)) }
pub fn early(v: &[u32]) -> u32 { first(v.iter().map(|x| 10 / x)) }
pub fn plain(v: &[u32]) -> u32 { first(v.iter().copied()) + total(v.iter().copied()) }
pub fn twice(mut xs: impl Iterator<Item = u32>) -> u32 { let a = xs.next().unwrap(); a + xs.sum::<u32>() }
pub fn sum_range() -> u32 { twice(2..5) }
pub fn some(mut xs: impl Iterator<Item = u32>) -> bool { xs.any(|x| x > 2) }
pub fn up(a: usize, b: usize) -> usize { a.div_ceil(b) }
pub fn arr(x: Option<[u16; 2]>) -> u16 { let Some([a, b]) = x else { return 9; }; a * 10 + b }
pub fn arrm(x: Option<[u16; 2]>) -> u16 { match x { Some([a, _]) if a > 3 => a, Some([_, b]) => b + 100, None => 0 } }
pub fn alt(x: [u8; 2]) -> u8 { match x { [1, b] => b, [_, c] => c + 1 } }
pub fn widen(v: [u8; 3]) -> u32 { let [a, b, c] = v.map(u32::from); a * 65536 + b * 256 + c }
pub fn then(b: i64, n: &mut i64) -> Option<i64> { (b > 2).then(|| { *n += 1; 10 / (b - 2) }) }
""")
        port = self.root / "port"
        _, items = self.translate(source, port)
        self.assertEqual({name: item["todo"] for name, item in items.items() if item["todo"]}, {
            "early": "lazy iterator argument",
            "alt": "pattern",
        })
        oracle = self.root / "oracle"
        source.write_text(source.read_text() + """
fn main() {
    for start in [0, 2, 3, 4, 5] {
        println!("{start} {}", some(start..5));
    }
}
""")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", source, "-o", oracle], check=True)
        rows = subprocess.check_output([oracle], text=True).splitlines()
        self.assertEqual(len(rows), 5)
        comparisons = "\n".join(
            f"    assert some<Cursor>(Cursor {{ pos: {start} }}) == {expected}"
            for start, expected in (row.split() for row in rows)
        )
        generated = (port / "port.blood").read_text()
        self.assertIn("baChunksLen", generated)
        self.assertNotIn("while baBytes", generated)
        self.assertIn("baChunkValue", generated)
        (port / "stream_test.blood").write_text("""namespace baport
struct Cursor { pos: u32 }
impl BaTrait_std_iter_Iterator<u32> for Cursor {

    fn next(mut arg0: Self) -> Option<u32> {
        if arg0.pos >= 5u32 { return Option<u32>.None }
        let current = arg0.pos
        arg0.pos += 1
        Option<u32>.Some(current)
    }
    fn sum_u32(move arg0: Self) -> u32 {
        let remaining: u32 = 0
        let pos = arg0.pos
        while pos < 5u32 {
            remaining += pos
            pos += 1
        }
        remaining
    }
}
test "iterator parameters" {
""" + comparisons + """
    assert sum_range() == 9u32
    assert twice<Cursor>(Cursor { pos: 2 }) == 9u32
    assert twice<Cursor>(Cursor { pos: 4 }) == 4u32
    let v: Vec<u32> = [5, 2, 3]
    let none: Vec<u32> = []
    assert mapped(v) == 36 && mapped(none) == 0 && plain(v) == 23 && plain(none) == 0
    let b: Vec<u8> = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]
    assert chunks(b, 1) == 3018 && chunks(b, 2) == 2012 && chunks(b, 9) == 1002
    assert chunks_direct(b, 1) == 3018 && chunks_direct(b, 2) == 2012 && chunks_direct(b, 9) == 1002
    assert chunks_len(b) == 3 && chunk_at(b, 1) == 6 && chunk_at(b, 2) == 10
    let few: Vec<u8> = [1, 2, 3]
    assert chunks(few, 1) == 0 && chunks_direct(few, 1) == 0 && chunks_len(few) == 0
    assert up(7, 2) == 4 && up(8, 2) == 4 && up(0, 3) == 0 && up(18446744073709551615, 2) == 9223372036854775808
    assert arr(Option<[u16; 2]>.Some([4, 5])) == 45 && arr(Option<[u16; 2]>.None) == 9
    assert arrm(Option<[u16; 2]>.Some([4, 5])) == 4 && arrm(Option<[u16; 2]>.Some([3, 5])) == 105 && arrm(Option<[u16; 2]>.None) == 0
    assert widen([1, 2, 255]) == 66303
    let n: i64 = 0
    assert then(2, mut n).unwrap_or(-1) == -1 && n == 0
    assert then(4, mut n).unwrap_or(-1) == 5 && n == 1
}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(self.root / "stream-db")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                      result.stdout + result.stderr)

    def test_utf16_loop_code_units(self):
        source = self.root / "utf16.rs"
        source.write_text(r"""
pub fn hash(s: &str) -> i32 {
    let mut h = 0i32;
    for unit in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(unit as i32);
    }
    h
}
pub fn probe(n: u32) -> i32 {
    hash(match n % 5 {
        0 => "",
        1 => "abcdef",
        2 => "\u{d7ff}\u{e000}\u{ffff}",
        3 => "\u{10000}\u{10ffff}",
        _ => "a\u{1f680}z\u{1d11e}",
    })
}
pub fn units<T>(s: &str, tag: T) -> (T, Vec<u16>) {
    let mut v = Vec::new();
    let mut calls = 0;
    for unit in { calls += 1; s }.encode_utf16() {
        v.push(unit);
    }
    assert_eq!(calls, 1);
    (tag, v)
}
struct Other(u16);
impl Other {
    fn encode_utf16(&self) -> Vec<u16> { vec![self.0, 7] }
}
pub fn custom(n: u16) -> u32 {
    let mut sum = 0;
    for unit in Other(n).encode_utf16() { sum += unit as u32; }
    sum
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["probe", "custom"])
        (port / "utf16_test.blood").write_text(r"""namespace baport
test "UTF-16 code units in order" {
    let (tag, v) = units<u32>("\u{ffff}\u{10000}\u{10ffff}", 7)
    assert tag == 7 && v.len() == 5
    assert v[0] == 65535
    assert v[1] == 55296 && v[2] == 56320
    assert v[3] == 56319 && v[4] == 57343
    assert hash("abcdef") == -1424385949
}
test "a local encode_utf16 method keeps its own behavior" {
    assert custom(65535) == 65542
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_text_methods_stable_sorting_and_owned_rows(self):
        source = self.root / "texts.rs"
        source.write_text(r"""
pub struct W { pub at: i64, pub end: Option<i64> }
pub struct L { pub start: Option<i64>, pub text: String, pub words: Vec<W> }
pub fn units(s: &str) -> usize { s.encode_utf16().count() }
pub fn control(s: &str) -> bool { s.bytes().any(|b| matches!(b, 0..=8 | 11 | 12 | 14..=31 | 127)) }
pub fn clean(s: &str) -> String { s.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n") }
pub fn markup(s: &str) -> bool { s.trim_start().strip_prefix('<').and_then(|s| s.chars().next()).is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '?' | '!' | '/')) }
pub fn lines(s: &str) -> usize { let mut n = 0; for (i, raw) in s.split('\n').enumerate() { let c = raw.trim(); n = n * 31 + i + c.len(); } n }
pub fn tags(s: &str) -> usize { let mut content = s.trim(); let mut n = 0; while let Some((tag, rest)) = content.strip_prefix('[').and_then(|s| s.split_once(']')) { n = n * 7 + tag.len(); content = rest.trim_start(); } n * 100 + content.len() }
pub fn key(s: &str) -> i64 { match s.to_ascii_lowercase().as_str() { "offset" => 1, "ar" | "al" => 2, _ => 3 } }
pub fn num(s: &str, d: i64) -> i64 { s.trim().parse().unwrap_or(d) }
pub fn cut(v: &mut Vec<L>) -> Option<usize> { let last = v.iter().rposition(|l| !l.text.is_empty())?; v.truncate(last + 1); Some(last) }
pub fn shift(v: &mut Vec<L>, by: i64) { let adjust = |ms: i64| ms.saturating_sub(by).max(0); for l in v { l.start = l.start.map(adjust); for w in &mut l.words { w.at = adjust(w.at); w.end = w.end.map(adjust); } } }
pub fn sorted(v: &mut Vec<L>) { v.sort_by_key(|l| l.start); }
pub fn groups(v: &mut Vec<L>) { let mut group = None; let mut next = None; for l in v.iter_mut().rev() { if l.start != group { next = group; group = l.start; } if let Some(limit) = next && l.words.iter().any(|w| w.at >= limit || w.end.is_some_and(|e| e > limit)) { l.words.clear(); } } }
pub fn moved(times: Vec<i64>, words: &[W], first: i64) -> Vec<L> { let mut out = Vec::new(); for start in times { let relocate = |ms: i64| start.saturating_add(ms - first); let words = words.iter().map(|w| W { at: relocate(w.at), end: w.end.map(relocate) }).collect(); out.push(L { start: Some(start), text: String::new(), words }); } out }
pub fn give(mut v: Vec<L>, s: String) -> Option<(String, Vec<L>)> { if v.is_empty() { return None; } v.clear(); Some((s, v)) }
pub fn arc(s: String) -> std::sync::Arc<str> { std::sync::Arc::<str>::from(s) }
pub fn rows(v: &[Vec<i64>], w: &[Vec<i64>]) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, row) in v.iter().enumerate() { out.push(i * 10 + row.len()); }
    v.iter().zip(w.iter()).for_each(|(a, b)| out.push(a.len() * 100 + b.len()));
    out
}
""")
        port = self.root / "port"
        _, items = self.translate(source, port)
        self.assertEqual([name for name, item in items.items() if item["todo"]], [])
        # Expected values come from running the same Rust source.
        (port / "texts_test.blood").write_text(r"""namespace baport
test "texts" {
    assert units("") == 0 && control("") == false && clean("") == "" && markup("") == false && lines("") == 0 && tags("") == 0 && key("") == 3 && num("", -5) == -5 && arc("") == ""
    assert units("\u{d}\u{d}\u{a}\u{a}") == 4 && control("\u{d}\u{d}\u{a}\u{a}") == false && clean("\u{d}\u{d}\u{a}\u{a}") == "\u{a}\u{a}\u{a}" && markup("\u{d}\u{d}\u{a}\u{a}") == false && lines("\u{d}\u{d}\u{a}\u{a}") == 33 && tags("\u{d}\u{d}\u{a}\u{a}") == 0 && key("\u{d}\u{d}\u{a}\u{a}") == 3 && num("\u{d}\u{d}\u{a}\u{a}", -5) == -5 && arc("\u{d}\u{d}\u{a}\u{a}") == "\u{d}\u{d}\u{a}\u{a}"
    assert units("\u{feff}\u{feff}\u{61}\u{feff}") == 4 && control("\u{feff}\u{feff}\u{61}\u{feff}") == false && clean("\u{feff}\u{feff}\u{61}\u{feff}") == "\u{61}\u{feff}" && markup("\u{feff}\u{feff}\u{61}\u{feff}") == false && lines("\u{feff}\u{feff}\u{61}\u{feff}") == 10 && tags("\u{feff}\u{feff}\u{61}\u{feff}") == 10 && key("\u{feff}\u{feff}\u{61}\u{feff}") == 3 && num("\u{feff}\u{feff}\u{61}\u{feff}", -5) == -5 && arc("\u{feff}\u{feff}\u{61}\u{feff}") == "\u{feff}\u{feff}\u{61}\u{feff}"
    assert units("\u{3c}\u{61}") == 2 && control("\u{3c}\u{61}") == false && clean("\u{3c}\u{61}") == "\u{3c}\u{61}" && markup("\u{3c}\u{61}") == true && lines("\u{3c}\u{61}") == 2 && tags("\u{3c}\u{61}") == 2 && key("\u{3c}\u{61}") == 3 && num("\u{3c}\u{61}", -5) == -5 && arc("\u{3c}\u{61}") == "\u{3c}\u{61}"
    assert units("\u{3c}\u{e9}\u{3e}") == 3 && control("\u{3c}\u{e9}\u{3e}") == false && clean("\u{3c}\u{e9}\u{3e}") == "\u{3c}\u{e9}\u{3e}" && markup("\u{3c}\u{e9}\u{3e}") == true && lines("\u{3c}\u{e9}\u{3e}") == 4 && tags("\u{3c}\u{e9}\u{3e}") == 4 && key("\u{3c}\u{e9}\u{3e}") == 3 && num("\u{3c}\u{e9}\u{3e}", -5) == -5 && arc("\u{3c}\u{e9}\u{3e}") == "\u{3c}\u{e9}\u{3e}"
    assert units("\u{3c}\u{4e2d}") == 2 && control("\u{3c}\u{4e2d}") == false && clean("\u{3c}\u{4e2d}") == "\u{3c}\u{4e2d}" && markup("\u{3c}\u{4e2d}") == true && lines("\u{3c}\u{4e2d}") == 4 && tags("\u{3c}\u{4e2d}") == 4 && key("\u{3c}\u{4e2d}") == 3 && num("\u{3c}\u{4e2d}", -5) == -5 && arc("\u{3c}\u{4e2d}") == "\u{3c}\u{4e2d}"
    assert units("\u{3c}") == 1 && control("\u{3c}") == false && clean("\u{3c}") == "\u{3c}" && markup("\u{3c}") == false && lines("\u{3c}") == 1 && tags("\u{3c}") == 1 && key("\u{3c}") == 3 && num("\u{3c}", -5) == -5 && arc("\u{3c}") == "\u{3c}"
    assert units("\u{5b}\u{61}\u{5d}\u{62}") == 4 && control("\u{5b}\u{61}\u{5d}\u{62}") == false && clean("\u{5b}\u{61}\u{5d}\u{62}") == "\u{5b}\u{61}\u{5d}\u{62}" && markup("\u{5b}\u{61}\u{5d}\u{62}") == false && lines("\u{5b}\u{61}\u{5d}\u{62}") == 4 && tags("\u{5b}\u{61}\u{5d}\u{62}") == 101 && key("\u{5b}\u{61}\u{5d}\u{62}") == 3 && num("\u{5b}\u{61}\u{5d}\u{62}", -5) == -5 && arc("\u{5b}\u{61}\u{5d}\u{62}") == "\u{5b}\u{61}\u{5d}\u{62}"
    assert units("\u{5b}\u{61}\u{5d}\u{5b}") == 4 && control("\u{5b}\u{61}\u{5d}\u{5b}") == false && clean("\u{5b}\u{61}\u{5d}\u{5b}") == "\u{5b}\u{61}\u{5d}\u{5b}" && markup("\u{5b}\u{61}\u{5d}\u{5b}") == false && lines("\u{5b}\u{61}\u{5d}\u{5b}") == 4 && tags("\u{5b}\u{61}\u{5d}\u{5b}") == 101 && key("\u{5b}\u{61}\u{5d}\u{5b}") == 3 && num("\u{5b}\u{61}\u{5d}\u{5b}", -5) == -5 && arc("\u{5b}\u{61}\u{5d}\u{5b}") == "\u{5b}\u{61}\u{5d}\u{5b}"
    assert units("\u{5b}\u{5d}") == 2 && control("\u{5b}\u{5d}") == false && clean("\u{5b}\u{5d}") == "\u{5b}\u{5d}" && markup("\u{5b}\u{5d}") == false && lines("\u{5b}\u{5d}") == 2 && tags("\u{5b}\u{5d}") == 0 && key("\u{5b}\u{5d}") == 3 && num("\u{5b}\u{5d}", -5) == -5 && arc("\u{5b}\u{5d}") == "\u{5b}\u{5d}"
    assert units("\u{78}\u{a}\u{79}\u{a}") == 4 && control("\u{78}\u{a}\u{79}\u{a}") == false && clean("\u{78}\u{a}\u{79}\u{a}") == "\u{78}\u{a}\u{79}\u{a}" && markup("\u{78}\u{a}\u{79}\u{a}") == false && lines("\u{78}\u{a}\u{79}\u{a}") == 1025 && tags("\u{78}\u{a}\u{79}\u{a}") == 3 && key("\u{78}\u{a}\u{79}\u{a}") == 3 && num("\u{78}\u{a}\u{79}\u{a}", -5) == -5 && arc("\u{78}\u{a}\u{79}\u{a}") == "\u{78}\u{a}\u{79}\u{a}"
    assert units("\u{a}") == 1 && control("\u{a}") == false && clean("\u{a}") == "\u{a}" && markup("\u{a}") == false && lines("\u{a}") == 1 && tags("\u{a}") == 0 && key("\u{a}") == 3 && num("\u{a}", -5) == -5 && arc("\u{a}") == "\u{a}"
    assert units("\u{8}") == 1 && control("\u{8}") == true && clean("\u{8}") == "\u{8}" && markup("\u{8}") == false && lines("\u{8}") == 1 && tags("\u{8}") == 1 && key("\u{8}") == 3 && num("\u{8}", -5) == -5 && arc("\u{8}") == "\u{8}"
    assert units("\u{e}") == 1 && control("\u{e}") == true && clean("\u{e}") == "\u{e}" && markup("\u{e}") == false && lines("\u{e}") == 1 && tags("\u{e}") == 1 && key("\u{e}") == 3 && num("\u{e}", -5) == -5 && arc("\u{e}") == "\u{e}"
    assert units("\u{9}\u{b}") == 2 && control("\u{9}\u{b}") == true && clean("\u{9}\u{b}") == "\u{9}\u{b}" && markup("\u{9}\u{b}") == false && lines("\u{9}\u{b}") == 0 && tags("\u{9}\u{b}") == 0 && key("\u{9}\u{b}") == 3 && num("\u{9}\u{b}", -5) == -5 && arc("\u{9}\u{b}") == "\u{9}\u{b}"
    assert units("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == 6 && control("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == false && clean("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == "\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}" && markup("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == false && lines("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == 6 && tags("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == 6 && key("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == 1 && num("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}", -5) == -5 && arc("\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}") == "\u{4f}\u{46}\u{46}\u{53}\u{45}\u{54}"
    assert units("\u{41}\u{4c}\u{c9}") == 3 && control("\u{41}\u{4c}\u{c9}") == false && clean("\u{41}\u{4c}\u{c9}") == "\u{41}\u{4c}\u{c9}" && markup("\u{41}\u{4c}\u{c9}") == false && lines("\u{41}\u{4c}\u{c9}") == 4 && tags("\u{41}\u{4c}\u{c9}") == 4 && key("\u{41}\u{4c}\u{c9}") == 3 && num("\u{41}\u{4c}\u{c9}", -5) == -5 && arc("\u{41}\u{4c}\u{c9}") == "\u{41}\u{4c}\u{c9}"
    assert units("\u{20}\u{2d}\u{39}\u{20}") == 4 && control("\u{20}\u{2d}\u{39}\u{20}") == false && clean("\u{20}\u{2d}\u{39}\u{20}") == "\u{20}\u{2d}\u{39}\u{20}" && markup("\u{20}\u{2d}\u{39}\u{20}") == false && lines("\u{20}\u{2d}\u{39}\u{20}") == 2 && tags("\u{20}\u{2d}\u{39}\u{20}") == 2 && key("\u{20}\u{2d}\u{39}\u{20}") == 3 && num("\u{20}\u{2d}\u{39}\u{20}", -5) == -9 && arc("\u{20}\u{2d}\u{39}\u{20}") == "\u{20}\u{2d}\u{39}\u{20}"
}
test "lists 2" {
    let sortedv: Vec<L> = [L { start: Option<i64>.Some(3), text: "\u{74}\u{30}", words: [W { at: 0, end: Option<i64>.None }] }, L { start: Option<i64>.None, text: "\u{74}\u{31}", words: [W { at: 7, end: Option<i64>.Some(5) }] }, L { start: Option<i64>.Some(1), text: "", words: [W { at: 3, end: Option<i64>.None }] }, L { start: Option<i64>.Some(3), text: "\u{74}\u{33}", words: [W { at: 10, end: Option<i64>.Some(2) }] }, L { start: Option<i64>.None, text: "\u{74}\u{34}", words: [W { at: 6, end: Option<i64>.None }] }, L { start: Option<i64>.Some(-2), text: "", words: [W { at: 2, end: Option<i64>.Some(12) }] }]
    sorted(mut sortedv)
    assert sortedv.len() == 6
    assert sortedv[0].start == Option<i64>.None && sortedv[0].text == "\u{74}\u{31}" && sortedv[0].words.len() == 1
    assert sortedv[0].words[0].at == 7 && sortedv[0].words[0].end == Option<i64>.Some(5)
    assert sortedv[1].start == Option<i64>.None && sortedv[1].text == "\u{74}\u{34}" && sortedv[1].words.len() == 1
    assert sortedv[1].words[0].at == 6 && sortedv[1].words[0].end == Option<i64>.None
    assert sortedv[2].start == Option<i64>.Some(-2) && sortedv[2].text == "" && sortedv[2].words.len() == 1
    assert sortedv[2].words[0].at == 2 && sortedv[2].words[0].end == Option<i64>.Some(12)
    assert sortedv[3].start == Option<i64>.Some(1) && sortedv[3].text == "" && sortedv[3].words.len() == 1
    assert sortedv[3].words[0].at == 3 && sortedv[3].words[0].end == Option<i64>.None
    assert sortedv[4].start == Option<i64>.Some(3) && sortedv[4].text == "\u{74}\u{30}" && sortedv[4].words.len() == 1
    assert sortedv[4].words[0].at == 0 && sortedv[4].words[0].end == Option<i64>.None
    assert sortedv[5].start == Option<i64>.Some(3) && sortedv[5].text == "\u{74}\u{33}" && sortedv[5].words.len() == 1
    assert sortedv[5].words[0].at == 10 && sortedv[5].words[0].end == Option<i64>.Some(2)
    let groupsv: Vec<L> = [L { start: Option<i64>.Some(3), text: "\u{74}\u{30}", words: [W { at: 0, end: Option<i64>.None }] }, L { start: Option<i64>.None, text: "\u{74}\u{31}", words: [W { at: 7, end: Option<i64>.Some(5) }] }, L { start: Option<i64>.Some(1), text: "", words: [W { at: 3, end: Option<i64>.None }] }, L { start: Option<i64>.Some(3), text: "\u{74}\u{33}", words: [W { at: 10, end: Option<i64>.Some(2) }] }, L { start: Option<i64>.None, text: "\u{74}\u{34}", words: [W { at: 6, end: Option<i64>.None }] }, L { start: Option<i64>.Some(-2), text: "", words: [W { at: 2, end: Option<i64>.Some(12) }] }]
    groups(mut groupsv)
    assert groupsv.len() == 6
    assert groupsv[0].start == Option<i64>.Some(3) && groupsv[0].text == "\u{74}\u{30}" && groupsv[0].words.len() == 1
    assert groupsv[0].words[0].at == 0 && groupsv[0].words[0].end == Option<i64>.None
    assert groupsv[1].start == Option<i64>.None && groupsv[1].text == "\u{74}\u{31}" && groupsv[1].words.len() == 0
    assert groupsv[2].start == Option<i64>.Some(1) && groupsv[2].text == "" && groupsv[2].words.len() == 0
    assert groupsv[3].start == Option<i64>.Some(3) && groupsv[3].text == "\u{74}\u{33}" && groupsv[3].words.len() == 1
    assert groupsv[3].words[0].at == 10 && groupsv[3].words[0].end == Option<i64>.Some(2)
    assert groupsv[4].start == Option<i64>.None && groupsv[4].text == "\u{74}\u{34}" && groupsv[4].words.len() == 0
    assert groupsv[5].start == Option<i64>.Some(-2) && groupsv[5].text == "" && groupsv[5].words.len() == 1
    assert groupsv[5].words[0].at == 2 && groupsv[5].words[0].end == Option<i64>.Some(12)
    let c: Vec<L> = [L { start: Option<i64>.Some(3), text: "\u{74}\u{30}", words: [W { at: 0, end: Option<i64>.None }] }, L { start: Option<i64>.None, text: "\u{74}\u{31}", words: [W { at: 7, end: Option<i64>.Some(5) }] }, L { start: Option<i64>.Some(1), text: "", words: [W { at: 3, end: Option<i64>.None }] }, L { start: Option<i64>.Some(3), text: "\u{74}\u{33}", words: [W { at: 10, end: Option<i64>.Some(2) }] }, L { start: Option<i64>.None, text: "\u{74}\u{34}", words: [W { at: 6, end: Option<i64>.None }] }, L { start: Option<i64>.Some(-2), text: "", words: [W { at: 2, end: Option<i64>.Some(12) }] }]
    assert cut(mut c) == Option<u64>.Some(4)
    assert c.len() == 5
    assert c[0].start == Option<i64>.Some(3) && c[0].text == "\u{74}\u{30}" && c[0].words.len() == 1
    assert c[0].words[0].at == 0 && c[0].words[0].end == Option<i64>.None
    assert c[1].start == Option<i64>.None && c[1].text == "\u{74}\u{31}" && c[1].words.len() == 1
    assert c[1].words[0].at == 7 && c[1].words[0].end == Option<i64>.Some(5)
    assert c[2].start == Option<i64>.Some(1) && c[2].text == "" && c[2].words.len() == 1
    assert c[2].words[0].at == 3 && c[2].words[0].end == Option<i64>.None
    assert c[3].start == Option<i64>.Some(3) && c[3].text == "\u{74}\u{33}" && c[3].words.len() == 1
    assert c[3].words[0].at == 10 && c[3].words[0].end == Option<i64>.Some(2)
    assert c[4].start == Option<i64>.None && c[4].text == "\u{74}\u{34}" && c[4].words.len() == 1
    assert c[4].words[0].at == 6 && c[4].words[0].end == Option<i64>.None
    let h: Vec<L> = [L { start: Option<i64>.Some(3), text: "\u{74}\u{30}", words: [W { at: 0, end: Option<i64>.None }] }, L { start: Option<i64>.None, text: "\u{74}\u{31}", words: [W { at: 7, end: Option<i64>.Some(5) }] }, L { start: Option<i64>.Some(1), text: "", words: [W { at: 3, end: Option<i64>.None }] }, L { start: Option<i64>.Some(3), text: "\u{74}\u{33}", words: [W { at: 10, end: Option<i64>.Some(2) }] }, L { start: Option<i64>.None, text: "\u{74}\u{34}", words: [W { at: 6, end: Option<i64>.None }] }, L { start: Option<i64>.Some(-2), text: "", words: [W { at: 2, end: Option<i64>.Some(12) }] }]
    shift(mut h, 3)
    assert h.len() == 6
    assert h[0].start == Option<i64>.Some(0) && h[0].text == "\u{74}\u{30}" && h[0].words.len() == 1
    assert h[0].words[0].at == 0 && h[0].words[0].end == Option<i64>.None
    assert h[1].start == Option<i64>.None && h[1].text == "\u{74}\u{31}" && h[1].words.len() == 1
    assert h[1].words[0].at == 4 && h[1].words[0].end == Option<i64>.Some(2)
    assert h[2].start == Option<i64>.Some(0) && h[2].text == "" && h[2].words.len() == 1
    assert h[2].words[0].at == 0 && h[2].words[0].end == Option<i64>.None
    assert h[3].start == Option<i64>.Some(0) && h[3].text == "\u{74}\u{33}" && h[3].words.len() == 1
    assert h[3].words[0].at == 7 && h[3].words[0].end == Option<i64>.Some(0)
    assert h[4].start == Option<i64>.None && h[4].text == "\u{74}\u{34}" && h[4].words.len() == 1
    assert h[4].words[0].at == 3 && h[4].words[0].end == Option<i64>.None
    assert h[5].start == Option<i64>.Some(0) && h[5].text == "" && h[5].words.len() == 1
    assert h[5].words[0].at == 0 && h[5].words[0].end == Option<i64>.Some(9)
}
test "row lengths" {
    let a: Vec<Vec<i64>> = [[1, 2], [3], []]
    let b: Vec<Vec<i64>> = [[], [4, 5, 6]]
    let r: Vec<u64> = rows(a, b)
    assert r.len() == 5 && r[0] == 2 && r[1] == 11 && r[2] == 20 && r[3] == 200 && r[4] == 103
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_partial_slices_and_nth(self):
        source = self.root / "slices.rs"
        source.write_text("""
pub fn ordered(n: u32) -> u32 {
    let mut order = 0;
    let xs = [3, 5, 7, 9];
    let hit = xs[{ order += 1; 1usize }..{ order *= 3; 4usize }]
        .iter().copied().nth({ order += 5; n as usize });
    order * 100 + hit.unwrap_or(0)
}
pub fn reversed(n: u32) -> u32 {
    let mut order = 1;
    let xs = [n, 2, 3, 4];
    let size = xs[std::ops::Range {
        end: { order += 3; 4usize }, start: { order *= 5; 1usize }
    }].len();
    order * 10 + size as u32
}
pub fn effects(n: u32) -> u32 {
    let mut calls = 0;
    let mut xs = [1, 2, 3, 4, 5];
    let hit = xs.iter_mut().map(|x| { calls += 1; *x += 1; *x })
        .filter(|x| *x % 2 == 0).nth((n % 4) as usize);
    calls * 100 + xs[4] * 10 + hit.unwrap_or(0)
}
pub fn moved(n: u32) -> u32 {
    let mut state = 10;
    let hit = (0..5).map(move |i| { state += 1; i + state })
        .nth((n % 6) as usize);
    state * 100 + hit.unwrap_or(0)
}
fn write(xs: &mut [u32]) { xs[0] = 8; }
fn copy_head<T: Copy>(xs: &[T]) -> Vec<T> { xs[..2].to_vec() }
pub fn sliced(n: u32) -> u32 {
    let mut xs = vec![1, 2, 3, 4];
    let first = copy_head(&xs);
    write(&mut xs[(n % 4) as usize..]);
    first[0] + xs[0] * 10 + xs[1]
}
pub fn unicode(n: u32) -> u32 {
    "aé水".chars().nth(n as usize).unwrap_or('!') as u32
}
fn alias(xs: &mut [u32]) { xs[..1][0] += 1; }
fn mutable(xs: &mut [u32]) { for x in &mut xs[..1] { *x += 1; } }
pub fn mutable_probe(n: u32) -> u32 {
    let mut xs = [n % 100, 3];
    mutable(&mut xs);
    xs[0] * 10 + xs[1]
}
fn cells(xs: &[std::cell::Cell<u32>]) -> usize { xs[..1].len() }
fn borrowed(xs: &mut [u32]) -> u32 { *xs.iter_mut().nth(0).unwrap() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"],
                              ["ordered", "reversed", "effects", "moved", "sliced", "unicode", "mutable_probe"])
        self.assertEqual(report["verified_samples"], 224)
        self.assertIsNone(items["copy_head"]["todo"])
        self.assertIn("assignment through partial slice", items["alias"]["todo"])
        self.assertIsNone(items["mutable"]["todo"])
        self.assertIn("non-Copy slice element", items["cells"]["todo"])
        self.assertIsNotNone(items["borrowed"]["todo"])

    def test_move_captures_and_array_iteration(self):
        source = self.root / "captures.rs"
        source.write_text("""
pub fn captured(n: i32) -> i32 {
    let mut offset = n;
    let total = (0..3).map(move |i| { offset += 1; i + offset }).sum::<i32>();
    total + offset
}
pub fn ordered(n: i32) -> i32 {
    let mut value = n;
    (0..2).map(move |i| i + value)
        .fold({ value = 7; 0 }, move |acc, i| acc + i + value)
}
pub fn copied(n: i32) -> i32 {
    let mut data = [n, 2, 3];
    data.into_iter().map(|i| { data[1] = 99; i }).sum::<i32>() + data[1]
}
pub fn projected(n: i32) -> i32 {
    let pair = (n, 2);
    (0..2).map(move |i| i + pair.0).sum()
}
pub fn computed(n: i32) -> i32 {
    let mut x = n;
    let data = [1, 2];
    ({ x += 1; &data }).iter().map(move |i| *i + x).sum()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["captured", "ordered", "copied", "computed"])
        self.assertIn("iterator capture by value", items["projected"]["todo"])
        self.assertIsNone(items["computed"]["todo"])

    def test_reassignable_cell_alias_blocks_callers(self):
        source = self.root / "alias.rs"
        source.write_text("""
use std::cell::Cell;
fn set(x: &Cell<i32>) { x.set(42); }
fn reassigned(n: i32) -> i32 {
    let a = Cell::new(n);
    let b = Cell::new(1);
    let mut r = &a;
    if n > 0 { r = &b; }
    set(r);
    a.get()
}
pub fn caller(n: i32) -> i32 { reassigned(n) }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["symbols"], ["set"])
        self.assertIn("reassignable reference", items["reassigned"]["todo"])
        self.assertIn("blocked by reassigned", items["caller"]["todo"])

    def test_custom_drop_blocks_implicit_calls(self):
        source = self.root / "guard.rs"
        source.write_text("""
struct Guard(i32);
impl Drop for Guard {
    fn drop(&mut self) { assert!(self.0 >= 0); }
}
fn guarded(x: i32) -> i32 { let _guard = Guard(x); x }
struct Outer { guard: Guard }
pub fn early(x: i32) -> i32 {
    let outer = Outer { guard: Guard(x) };
    if x < 0 { return x; }
    outer.guard.0
}
pub fn caller(x: i32) -> i32 { guarded(x) }
pub fn independent(x: i32) -> i32 { x }
pub fn collections(v: Vec<i32>, s: String) -> usize { v.len() + s.len() }
""")
        report, items = self.translate(source, self.root / "port")
        port = self.root / "port"
        self.assertIn("defer Guard_drop(mut _guard)", (port / "port.blood").read_text())
        self.assertEqual(items["early"]["todo"], "unregistered observable drop")
        self.assertCountEqual(report["symbols"], ["Guard_drop", "guarded", "caller", "independent", "collections"])
        (port / "guard_test.blood").write_text("""
namespace baport
test "registered drop" { assert caller(7) == 7 }
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)

    def test_result_items_do_not_fail_the_enclosing_function(self):
        source = self.root / "errors.rs"
        source.write_text("""
fn bad(x: i32) -> Result<i32, i32> { Err(x) }
pub fn count(n: i32) -> Result<usize, i32> {
    Ok([n].into_iter().map(|x| Ok::<i32, i32>(bad(x)?)).count())
}
pub fn direct(n: i32) -> usize { (0..n).map(|x| bad(x)).count() }
#[test]
fn counts_failed_item() { assert_eq!(count(-1), Ok(1)); }
""")
        binary = self.root / "count"
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "--test", source, "-o", binary],
            check=True,
        )
        subprocess.run([binary], check=True)
        report, items = self.translate(source, self.root / "port")
        for name in ("count", "direct"):
            self.assertIn("Result-valued iterator callback", items[name]["todo"])
        self.assertEqual(report["symbols"], ["bad"])

    def test_mutable_dispatch_restores_payload_on_error(self):
        source = self.root / "dispatch.rs"
        source.write_text("""
pub trait Update { fn add(&mut self, n: i32) -> Result<i32, i32>; }
pub struct Store(i32);
impl Update for Store {
    fn add(&mut self, n: i32) -> Result<i32, i32> {
        self.0 += n;
        if n < 0 { Err(n) } else { Ok(self.0) }
    }
}
pub fn change(store: &mut dyn Update, n: i32) -> Result<i32, i32> {
    store.add(n)
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        (port / "behavior.blood").write_text('''namespace baport

test "failed mutation remains visible" {
    let d = DynUpdate.AsStore(Store { field0: 3 })
    assert (try change(mut d, -1)).is_err()
    assert (try change(mut d, 2)).ok().unwrap_or(0) == 4
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_invalid_input_is_not_published(self):
        source = self.root / "bad.rs"
        source.write_text("pub fn bad() -> i32 { false }")
        port = self.root / "port"
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("mismatched types", result.stderr)
        self.assertFalse(port.exists())

    def test_generic_index_output_projection(self):
        source = self.root / "matrix_projection.rs"
        source.write_text("""
use std::ops::Index;
struct Matrix<T> { data: Vec<T> }
impl<T: Copy> Matrix<T> {
    fn new(data: Vec<T>) -> Self { Self { data } }
}
impl<T: Copy> Index<usize> for Matrix<T> {
    type Output = T;
    fn index(&self, index: usize) -> &Self::Output { &self.data[index] }
}
pub fn at(x: u32) -> u32 {
    let m = Matrix::new(vec![x, 5, 9]);
    *m.index(2)
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["at"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(functions["Matrix_T__index"]["todo"])

    def test_concrete_trait_projections(self):
        source = self.root / "projections.rs"
        source.write_text("""
trait Half {
    type Part;
    const SHIFT: u32;
    fn high(self) -> Self::Part;
}
impl Half for u32 {
    type Part = u16;
    const SHIFT: u32 = 16;
    fn high(self) -> Self::Part { (self >> Self::SHIFT) as u16 }
}
fn abstract_part<T: Half>(x: T) -> T::Part { x.high() }
pub fn high_word(x: u32) -> u16 { x.high() }
""")
        out = self.root / "port"
        report, items = self.translate(source, out, "--verify", "--edges")
        self.assertIsNone(items["abstract_part"]["todo"])
        self.assertEqual(report["verified_symbols"], ["high_word"])
        (out / "half_test.blood").write_text("""
namespace baport
test "associated part" {
    let x: u32 = 2882400001
    assert abstract_part(x) == 43981 && abstract_part(x) == high_word(x)
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_projected_reference_and_result_effects(self):
        source = self.root / "effects.rs"
        source.write_text("""
use std::cell::Cell;
trait Slots<'a> {
    type Slot;
    type Output;
    fn store(slot: Self::Slot);
    fn checked(n: i32) -> Self::Output;
}
fn gate(n: i32) -> Result<i32, i32> { if n < 0 { Err(n) } else { Ok(n) } }
impl<'a> Slots<'a> for i32 {
    type Slot = &'a Cell<i32>;
    type Output = Result<i32, i32>;
    fn store(slot: Self::Slot) { slot.set(41); }
    fn checked(n: i32) -> Self::Output { Ok(gate(n)?) }
}
fn forward(c: &Cell<i32>) { i32::store(c) }
pub fn read(n: i32) -> i32 { let c = Cell::new(n); forward(&c); c.get() }
pub fn recover(n: i32) -> i32 { match i32::checked(n) { Ok(x) => x, Err(_) => 42 } }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(items["i32_store"]["mut_params"], [0])
        self.assertEqual(items["forward"]["mut_params"], [0])
        self.assertEqual(items["i32_checked"]["fails"], ["BaError0"])
        self.assertCountEqual(report["verified_symbols"], ["read", "recover"])

    def test_integer_try_from_predicates(self):
        source = self.root / "bounds.rs"
        source.write_text("""
pub fn narrow(x: i64) -> i32 { i8::try_from(x).is_ok() as i32 }
pub fn unsigned(x: i32) -> i32 { u8::try_from(x).is_err() as i32 }
pub fn sign(x: u64) -> i32 { i64::try_from(x).is_ok() as i32 }
pub fn once(x: i32) -> i32 {
    let mut calls = 0;
    if i64::try_from({ calls += 1; x }).is_ok() { calls } else { 0 }
}
pub fn guarded(x: i32) -> u8 {
    let n = x & 255;
    debug_assert!(u8::try_from(n).is_ok(), "invalid {n}");
    n as u8
}
fn side_effect(x: i32) {
    debug_assert!(x > 0, "{}", { panic!("side effect"); 1 });
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["narrow", "unsigned", "sign", "once", "guarded"]
        )
        self.assertTrue(items["side_effect"]["todo"])
        self.assertIn("assert ", (port / "port.blood").read_text())

    def test_callee_effects_before_conversion_arguments(self):
        source = self.root / "callee.rs"
        source.write_text("""
pub fn ok(n: i32) -> i32 {
    let mut k = 1;
    let fits = ({ k += 10; u8::try_from })(n).is_ok();
    k + fits as i32
}
pub fn err(n: i32) -> i32 {
    let mut k = 1;
    let failed = ({ k += 2; { k *= 3; i8::try_from } })({ k += 1; n }).is_err();
    k + failed as i32
}
fn identity(n: i32) -> i32 { n }
pub fn direct(n: i32) -> i32 {
    let mut k = n & 15;
    ({ k += 1; identity })(k)
}
fn computed(n: i32) -> bool {
    let mut k = 0;
    (if n > 0 { k += 1; i8::try_from } else { i8::try_from })(k).is_ok()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["ok", "err", "direct"])
        self.assertIn("computed callee", items["computed"]["todo"])

    def test_assertions_and_pointer_width_shifts(self):
        source = self.root / "assertions.rs"
        source.write_text("""
pub fn checked(x: u32) -> u64 {
    let mut n = 0usize;
    debug_assert!({ n += 1; n == 1 });
    assert!({ n += 1; n == 2 });
    let mut bits = 1u64 << n;
    bits <<= n;
    bits | x as u64
}
fn formatted(x: i32) { assert!(x > 0, "bad value: {}", x); }
fn fail_at_zero(x: i32) { assert!(x != 0); }
fn literal(x: i32) { if x == 0 { panic!("zero input") } }
fn diagnostic(x: i32) { assert!(x > 0, "positive input required"); }
pub fn copies(x: i32) -> i32 {
    let values = [x % 7, 2];
    let mut v = values[..].to_owned();
    let old = v.to_owned();
    v[0] += 1;
    let text = "abc".to_owned();
    literal(v[1]);
    diagnostic(old[1]);
    old[0] + v[0] + text.len() as i32
}
fn effect(x: i32) {
    let mut count = x;
    panic!("input {}", {count += 1; count});
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify")
        self.assertCountEqual(report["verified_symbols"], ["checked", "copies"])
        # Formatted panic arguments are evaluated before the trap. Since the
        # panic is unconditional, their local effects are not externally visible.
        self.assertIsNone(items["effect"]["todo"])
        self.assertIsNone(items["formatted"]["todo"])
        self.assertIsNone(items["fail_at_zero"]["todo"])
        (port / "negative_test.blood").write_text('''namespace baport
test "zero must fail" { fail_at_zero(0) }
test "literal panic" { literal(0) }
test "assert with literal" { diagnostic(-1) }
''')
        failed = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("failed=3", failed.stderr + failed.stdout)

    def test_signed_byte_order_and_small_magnitudes(self):
        source = self.root / "signed.rs"
        source.write_text("""
pub fn swap8(x: i8) -> i8 { x.swap_bytes() }
pub fn swap16(x: i16) -> i16 { i16::swap_bytes(x) }
pub fn swap32(x: i32) -> i32 { x.swap_bytes() }
pub fn swap64(x: i64) -> i64 { x.swap_bytes() }
pub fn magnitude8(x: i8) -> u8 { i8::unsigned_abs(x) }
pub fn magnitude16(x: i16) -> u16 { x.unsigned_abs() }
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 192)

    def test_integer_methods_require_builtin_deref(self):
        source = self.root / "deref.rs"
        source.write_text("""
struct Wrapper(i32);
impl std::ops::Deref for Wrapper {
    type Target = i32;
    fn deref(&self) -> &i32 { &self.0 }
}
pub fn wrapped(x: i32) -> i32 { Wrapper(x).wrapping_neg() }
pub fn borrowed(x: i32) -> i32 { (&&x).wrapping_neg() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIn("overloaded dereference", items["wrapped"]["todo"])
        self.assertEqual(report["verified_symbols"], ["borrowed"])

    def test_compound_assignment_rhs_before_destination(self):
        source = self.root / "order.rs"
        source.write_text("""
pub fn left(mut x: u8) -> u8 {
    x <<= { x = 3; 1u32 };
    x
}
pub fn right(mut x: u16) -> u16 {
    x >>= { x = 16; 2u16 };
    x
}
pub fn add(mut x: i32) -> i32 {
    x += { x = 17; 4 };
    x
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_samples"], 96)

    def test_wide_integer_conversions(self):
        source = self.root / "wide.rs"
        source.write_text("""
pub fn signed(n: i64) -> i128 { n.into() }
pub fn unsigned(n: u64) -> u128 { u128::from(n) }
pub fn scalar(n: char) -> u128 { n as u128 }
pub fn low(n: u128) -> u16 { n as u16 }
pub fn fits(n: i128) -> bool { i8::try_from(n).is_ok() }
pub fn negative(n: i128) -> bool { u128::try_from(n).is_err() }
pub fn too_high(n: u128) -> bool { i128::try_from(n).is_err() }
pub fn narrow(n: u128) -> u8 {
    debug_assert!(u8::try_from(n).is_ok(), "bad cast {n}");
    n as u8
}
pub fn order(n: i32) -> i32 {
    let mut k = 0;
    let x = ({ k += 2; i128::from })({ k *= 3; n }) as i32;
    if u128::try_from({ k += 1; x }).is_ok() { k } else { -k }
}
pub fn quotient(a: u128, b: u128) -> u128 { a / b }
pub fn unsupported(a: i128, b: i128) -> i128 { a / b }
pub fn float(a: u128) -> f64 { a as f64 }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["order"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertEqual(report["blocked"], 0)
        self.assertIsNone(items["unsupported"]["todo"])
        self.assertIsNone(items["quotient"]["todo"])
        self.assertIsNone(items["float"]["todo"])
        (port / "wide_test.blood").write_text("""namespace baport
test "word order and signs" {
    let ones = 18446744073709551615u64
    let a = signed(-2)
    assert a.0 == ones - 1 && a.1 == ones
    let b = unsigned(ones)
    assert b.0 == ones && b.1 == 0
    assert scalar(128578).0 == 128578
    assert low((65539u64, 42u64)) == 3
    assert fits((ones - 127, ones)) && !fits((ones - 128, ones))
    assert fits((127u64, 0u64)) && !fits((128u64, 0u64))
    assert !fits((0u64, 1u64)) && negative((0u64, ones))
    assert too_high((0u64, 9223372036854775808u64))
    assert !too_high((ones, 9223372036854775807u64))
    assert narrow((255u64, 0u64)) == 255
    assert quotient((0u64, 1u64), (2u64, 0u64)) == (9223372036854775808u64, 0u64)
    assert float((0u64, 0u64)).to_bits() == 0u64
    assert float((1u64, 0u64)).to_bits() == 4607182418800017408u64
    assert float((0u64, 1u64)).to_bits() == 4895412794951729152u64
    assert float((ones, ones)).to_bits() == 5183643171103440896u64
}
test "low overflow" { let ignored = narrow((256u64, 0u64)) }
test "high overflow" { let ignored = narrow((0u64, 1u64)) }
test "zero divisor" { let ignored = quotient((1u64, 0u64), (0u64, 0u64)) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=3", result.stdout + result.stderr)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_wide_unsigned_arithmetic(self):
        source = self.root / "arithmetic128.rs"
        source.write_text("""
pub fn product(a: u64, b: u64) -> u64 {
    let p = u128::from(a) * u128::from(b);
    (p >> 64) as u64 ^ p as u64
}
pub fn order(n: u64) -> u64 {
    let mut k = 1u64;
    let z = ({ k += 3; n } as u128) * ({ k *= 5; k } as u128);
    z as u64 ^ k
}
pub fn add(a: u128, b: u128) -> u128 { a + b }
pub fn sub(a: u128, b: u128) -> u128 { a - b }
pub fn mul(a: u128, b: u128) -> u128 { a * b }
pub fn signed(a: i128, b: i128) -> i128 { a * b }
pub fn widened(a: i64, b: i64) -> i64 {
    let mut k = 1i64;
    let p = ({ k += 1; a } as i128) * ({ k *= 3; b } as i128);
    ((p >> 64) as i64) ^ (p as i64) ^ k ^ ((p < 0) as i64)
}
pub fn too_large(a: u64, b: u64) -> i128 { (a as i128) * (b as i128) }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["product", "order", "widened"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["signed"]["todo"])
        self.assertIsNone(items["too_large"]["todo"])
        (port / "arithmetic_test.blood").write_text("""namespace baport
test "carry, borrow and cross products" {
    let ones = 18446744073709551615u64
    let sum = add((ones, 2u64), (1u64, 3u64))
    assert sum.0 == 0 && sum.1 == 6
    let difference = sub(sum, (1u64, 3u64))
    assert difference.0 == ones && difference.1 == 2
    let square = mul((ones, 0u64), (ones, 0u64))
    assert square.0 == 1 && square.1 == ones - 1
    let cross = mul((ones, 1u64), (2u64, 0u64))
    assert cross.0 == ones - 1 && cross.1 == 3
    let signed_small = signed((6u64, 0u64), (7u64, 0u64))
    assert signed_small.0 == 42 && signed_small.1 == 0
    let widened_small = too_large(6, 7)
    assert widened_small.0 == 42 && widened_small.1 == 0
}
test "carry overflow" { let ignored = add((18446744073709551615u64, 18446744073709551615u64), (1u64, 0u64)) }
test "borrow overflow" { let ignored = sub((0u64, 0u64), (1u64, 0u64)) }
test "high product overflow" { let ignored = mul((0u64, 1u64), (0u64, 1u64)) }
test "cross product overflow" { let ignored = mul((0u64, 9223372036854775808u64), (2u64, 0u64)) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=4", result.stdout + result.stderr)

    def test_wide_overflow_and_comparisons(self):
        source = self.root / "overflow.rs"
        source.write_text("""
const MAX: u128 = u128::MAX;
fn subtract(x: i128, y: i128) -> (i128, bool) { x.overflowing_sub(y) }
pub fn signed(n: i64) -> i64 {
    let (x, flag) = subtract(i128::MIN, n as i128);
    (x >> 64) as i64 ^ (flag as i64) ^ ((x < 0) as i64)
}
pub fn unsigned(n: u64) -> u64 {
    let result = MAX.overflowing_add(n as u128);
    let x = result.0.wrapping_neg().wrapping_mul(MAX);
    x as u64 ^ (result.1 as u64) ^ ((x >= MAX) as u64)
}
pub fn ordering(n: u64) -> u64 {
    let mut order = 1u64;
    let less = ({ order += 2; n } as u128) < ({ order *= 5; order } as u128);
    let x = ({ order += 3; n } as u128).wrapping_sub({ order *= 7; order } as u128);
    order ^ (less as u64) ^ (x as u64)
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["signed", "unsigned", "ordering"])
        self.assertEqual(report["verified_samples"], 96)

    def test_wide_shifts(self):
        source = self.root / "shifts128.rs"
        source.write_text("""
pub fn ordered(n: u64) -> u64 {
    let mut k = 0;
    let a = ((({ k += 3; n } as u128) << { k *= 2; 64u32 }) >> 64) as u64;
    a ^ k
}
pub fn rotate(n: i64) -> i64 {
    (n as i128).rotate_right((n as u32) % 130) as i64
}
pub fn checked(n: u128, count: i64) -> u128 { n << count }
pub fn small(n: u128, count: i8) -> u128 { n >> count }
pub fn logarithm(n: i128) -> u32 { n.ilog2() }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 64)
        (port / "shifts_test.blood").write_text("""namespace baport
test "carry" {
    let pair = checked((1u64, 0u64), 127)
    assert pair.0 == 0 && pair.1 == 9223372036854775808u64
    assert small(pair, 127).0 == 1
    assert logarithm((0u64, 1u64)) == 64
}
test "large shift" { let ignored = checked((1u64, 0u64), 128) }
test "negative shift" { let ignored = checked((1u64, 0u64), -1) }
test "negative log" { let ignored = logarithm((0u64, 9223372036854775808u64)) }
test "zero log" { let ignored = logarithm((0u64, 0u64)) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=4", result.stdout + result.stderr)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_wide_literal_shift_counts(self):
        source = self.root / "literal_shift.rs"
        source.write_text("""
#![allow(arithmetic_overflow)]
pub fn left(n: u32) -> u32 { n << 3u128 }
pub fn right(mut n: i32) -> i32 { n >>= 31i128; n }
pub fn too_large(n: u8) -> u8 { n << 256u128 }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["left", "right"])
        self.assertIn("unsupported width", items["too_large"]["todo"])

    def test_shift_counts_checked_before_narrowing(self):
        source = self.root / "shifts.rs"
        source.write_text("""
pub fn wide(n: u32) -> u8 { let mut v = 1u8; v <<= n; v }
pub fn negative(n: i32) -> u8 { let mut v = 128u8; v >>= n; v }
pub fn binary(n: u32) -> u8 { 1u8 << n }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        (port / "counts_test.blood").write_text('''namespace baport
test "valid" { assert wide(7) == 128 }
test "large" { let ignored = wide(256) }
test "negative count" { let ignored = negative(-256) }
test "width" { let ignored = binary(8) }
''')
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=3", result.stdout + result.stderr)

    def test_readable_integer_expressions_and_generic_body(self):
        source = self.root / "readable.rs"
        source.write_text("""
pub fn mix(seed: u32, step: u32) -> u32 {
    let initial = seed.wrapping_add(5);
    let mixed = initial.wrapping_mul(17).rotate_left(36);
    mixed.wrapping_sub(step).wrapping_add(3u32.wrapping_mul(seed))
}
pub fn narrow(n: u32) -> u64 {
    let byte = n as u8;
    let wrapped = 255u8.wrapping_add(byte);
    let flags = (wrapped == 0, byte == 1);
    let (zero, one) = flags;
    if zero & one { 42 } else { (wrapped as u64).wrapping_add(n.rotate_right(4) as u64) }
}
pub fn carry<T>(item: T, seed: u32) -> (T, u32) {
    let code = seed.wrapping_mul(7).wrapping_add(1);
    (item, code)
}
#[allow(non_snake_case)]
pub fn caller(n: u32) -> u32 {
    let carry__u32 = n.wrapping_add(1);
    carry(n, carry__u32).1
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "64")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["mix", "narrow", "caller"])
        generated = (port / "port.blood").read_text() + (port / "module.blood").read_text()
        self.assertIn("let initial: u32 = seed.wrapping_add(5u32)", generated)
        self.assertIn("initial.wrapping_mul(17u32).rotate_left(4u32)", generated)
        self.assertIn("mixed.wrapping_sub(step).wrapping_add(3u32.wrapping_mul(seed))", generated)
        self.assertIn("let byte: u8 = n.to_u8()", generated)
        self.assertIn("255u8.wrapping_add(byte)", generated)
        self.assertIn("wrapped.to_u64().wrapping_add(n.rotate_right(4u32).to_u64())", generated)
        self.assertIn("(zero && one)", generated)
        self.assertNotIn("let carry__u32:", generated)
        self.assertNotRegex(generated, r"_ba\d+|ba(?:Lhs|Rhs|Left|Right|Cast)")
        (port / "direct_test.blood").write_text("""namespace baport
test "direct carry" {
    let (bytes, code) = carry<Vec<u8>>([4, 8], 4294967295u32)
    assert bytes[1] == 8 && code == 4294967290u32
}
""")
        subprocess.run(["blood", "test", "direct carry"], cwd=port, check=True)

    def test_receiver_and_explicit_this_parameter(self):
        source = self.root / "receiver.rs"
        source.write_text("""
pub struct LightingState { mask: u32 }
impl LightingState {
    pub fn test_vision_adjacent(&self, this: u32, this_2: u32) -> u32 {
        self.mask.wrapping_add(this).rotate_left(this_2)
    }
    pub fn adjust(&self, mut this: u32) -> u32 {
        this = this.wrapping_sub(self.mask);
        this
    }
}
pub fn probe(mask: u32, n: u32, shift: u32) -> u32 {
    let state = LightingState { mask };
    state.test_vision_adjacent(n, shift) ^ state.adjust(n)
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertIn("probe", report["verified_symbols"])
        generated = (port / "module.blood").read_text()
        self.assertIn("test_vision_adjacent(this: LightingState, this_3: u32, this_2: u32)", generated)
        self.assertIn("adjust(this: LightingState, this_2: u32)", generated)

    def test_operand_snapshots_and_local_name_collisions(self):
        source = self.root / "snapshots.rs"
        source.write_text("""
#![allow(non_snake_case)]
fn bump(n: u32) -> u32 { n.wrapping_add(3) }
pub fn names(value: u32) -> u32 {
    let value_2 = value.wrapping_mul(5);
    let value = value.wrapping_add(value_2);
    let bump = value.wrapping_sub(7);
    let r#match = crate::bump(bump);
    let baLhs7 = r#match.wrapping_add(2);
    let local_baLhs7 = baLhs7.rotate_left(3);
    let π = local_baLhs7 ^ value;
    π.wrapping_add(baLhs7)
}
pub fn ordered(n: u32) -> u32 {
    let mut state = n;
    let sum = state.wrapping_add(3u32.wrapping_mul({
        state = state.wrapping_add(1);
        state
    }));
    let difference = { state = state.wrapping_add(9); state }
        .abs_diff({ state = state.wrapping_mul(5); state });
    sum ^ difference ^ state
}
pub fn eager(n: u32) -> u32 {
    let mut count = 0;
    let flag = n > 0;
    let both = flag & { count += 1; n < 9 };
    let either = flag | { count += 2; n == 0 };
    count + (both as u32) * 10 + (either as u32) * 100
}
pub fn power(n: u32) -> u32 {
    let base = n % 6;
    let exponent = n % 5;
    let value = base.pow(exponent);
    value + base * 100 + exponent * 1000
}
fn maybe(n: u32) -> Option<u32> {
    Some(n.wrapping_add(n.checked_sub(3)?))
}
pub fn exits(n: u32) -> u32 {
    let value = maybe(n).unwrap_or(17);
    value.wrapping_add({ if n == 0 { return 7; } n })
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["names", "ordered", "eager", "power", "exits"])
        generated = (port / "port.blood").read_text()
        self.assertIn("let value_2: u32", generated)
        self.assertNotIn("let bump:", generated)
        self.assertNotIn("let match:", generated)
        self.assertNotIn("let baLhs7:", generated)

    def test_primitive_integer_operations(self):
        source = self.root / "integers.rs"
        source.write_text("""
pub fn add(x: i8, y: i8) -> i8 { i8::wrapping_add(x, y) }
pub fn sat(x: i64, y: i64) -> i64 { x.saturating_sub(y) }
pub fn sub(x: u32, y: u32) -> u32 { x.saturating_sub(y) }
pub fn shift(x: i8, y: u32) -> i8 { x.wrapping_shr(y) }
pub fn negative(x: i64) -> i64 { x.wrapping_neg() }
pub fn checked(x: i32, y: i32) -> i32 { x.checked_add(y).unwrap_or(76) }
pub fn trailing(x: i8) -> u32 { x.trailing_zeros() }
pub fn multiple(x: u32, y: u32) -> i32 { x.is_multiple_of(y) as i32 }
pub fn order(x: i32) -> i32 {
    let mut n = x;
    n.overflowing_add({ n = 4; n }).0
}
pub fn mask(x: i32) -> u64 { x as u64 & ((-1i32 as u64) << 32) }
pub fn bit_count(x: i32) -> u32 { x.count_ones() }
pub fn checked_product(x: i16, y: i16) -> i16 { x.checked_mul(y).unwrap_or(17) }
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 384)

    def test_enum_discriminants(self):
        source = self.root / "tags.rs"
        source.write_text("""
#[repr(i8)]
#[derive(Clone, Copy)]
enum Tag { Negative = -128, Next, Positive = 127 }
#[repr(u16)]
enum Code { High = 65535, Low = 256 }
pub fn signed(x: u32) -> i64 {
    let tag = match x % 3 { 0 => Tag::Negative, 1 => Tag::Next, _ => Tag::Positive };
    tag as i64 + (tag as u32) as i64
}
pub fn narrow(x: u32) -> i32 {
    let mut calls = 0;
    let value = ({ calls += 1; if x > 0 { Code::High } else { Code::Low } }) as i8;
    calls * 10 + value as i32
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["signed", "narrow"])
        self.assertEqual(report["verified_samples"], 64)

    def test_for_each_captured_state(self):
        source = self.root / "each.rs"
        source.write_text("""
pub fn ordered(n: u32) -> u32 {
    let mut out = 0;
    (0..(n % 9)).filter(|x| x % 2 == 0).for_each(|x| out = 10 * out + x + 1);
    out
}
pub fn indexed(n: u32) -> u32 {
    let mut out = n;
    [0u32, 1, 42].iter().enumerate().for_each(|(i, &x)| {
        out = out.wrapping_mul(5).wrapping_add(x + i as u32);
    });
    out
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["ordered", "indexed"])
        self.assertEqual(report["verified_samples"], 64)

    def test_vector_literal_evaluation(self):
        source = self.root / "vector.rs"
        source.write_text("""
pub fn order(x: u32) -> u32 {
    let mut step = 0;
    let v = vec![{step += 1; step}, {step *= 2; step}, {step += 1; x ^ step}];
    step * 100 + v[0] * 10 + v[1] + (v[2] ^ x)
}
pub fn single(x: u32) -> u32 {
    let mut empty: Vec<u32> = vec![];
    let v = vec![x];
    empty.push(v[0]);
    empty[0]
}
pub fn boxed(x: u32) -> Vec<u32> { vec![x].into_boxed_slice().into_vec() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["order", "single"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertTrue(items["boxed"]["todo"])

    def test_scalar_collections_and_unicode(self):
        source = self.root / "scalars.rs"
        source.write_text(r"""
fn score(s: &str) -> u32 {
    let chars: Vec<char> = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let mut score = 0u32;
    for c in chars { score = score.wrapping_mul(31).wrapping_add(c as u32); }
    score.wrapping_add(s.chars().count() as u32)
}
pub fn unicode(x: u32) -> u32 {
    score(if x & 1 == 0 { "e\u{301} é𝕊\t€" } else { "" })
}
pub fn order(x: u32) -> u32 {
    let mut calls = 0;
    let n = ({ calls += 1; if x > 0 { "é" } else { "" } })
        .chars().fold({ calls *= 2; calls }, |a, c| a + c as u32);
    let mut v = ({ calls += 1; Vec::<u32>::with_capacity })({ calls *= 2; (x % 2) as usize });
    v.push(n);
    v.push(calls);
    v[0] * 10 + v[1]
}
pub fn values(x: u32) -> u32 {
    let v: Vec<u8> = (0..4).map(|i| x.wrapping_add(i) as u8).collect();
    v[0] as u32 + v[3] as u32
}
pub fn nested(x: &[u32]) -> Vec<Vec<u32>> {
    x.iter().map(|c| vec![*c; 2]).collect()
}
pub fn alphabetic(s: &str) -> bool { s.chars().all(|c| c.is_alphabetic()) }
pub fn other(s: &str) -> String { s.chars().collect() }
struct Branch<T> { key: T, children: Vec<Branch<T>> }
fn children<T>(n: usize) -> Vec<Branch<T>> { Vec::with_capacity(n) }
pub fn recursive(n: u32) -> u32 { children::<u8>(n as usize).len() as u32 }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["unicode", "order", "values"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["nested"]["todo"])
        self.assertIsNone(items["alphabetic"]["todo"])
        self.assertIsNone(items["other"]["todo"])
        self.assertEqual(items["children"]["todo"], "recursive generic vector capacity")
        instances = {f["name"]: f for f in report["instances"]}
        self.assertEqual(instances["children__u8"]["todo"], "recursive generic vector capacity")
        self.assertEqual(items["recursive"]["todo"], "blocked by children__u8")

    def test_specialized_associated_constants_and_float_signs(self):
        source = self.root / "masks.rs"
        source.write_text("""
trait Mask {
    type Word: Copy + std::ops::BitXor<Output = Self::Word>;
    const BITS: u32;
    const HIGH: u32 = 1 << (Self::BITS - 1);
    const LOW: Self::Word;
}
impl Mask for u8 {
    type Word = u32;
    const BITS: u32 = 8;
    const LOW: u32 = 7;
}
impl Mask for u16 {
    type Word = u32;
    const BITS: u32 = 16;
    const LOW: u32 = 15;
}
fn apply<T: Mask<Word=u32>>(x: u32) -> u32 { x ^ T::LOW ^ T::HIGH }
pub fn masks(x: u32) -> u32 { apply::<u16>(apply::<u8>(x)) }
pub fn signs(x: u64) -> u32 {
    let n = f64::from_bits(x);
    (n.is_sign_negative() as u32) + 2 * (f64::is_sign_positive(n) as u32)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["masks", "signs"])
        self.assertCountEqual(items["masks"]["calls"], ["apply__u16", "apply__u8"])
        self.assertEqual(report["verified_samples"], 64)

    def test_ascii_predicates(self):
        source = self.root / "ascii.rs"
        methods = [
            "is_ascii", "is_ascii_digit", "is_ascii_uppercase", "is_ascii_lowercase",
            "is_ascii_alphabetic", "is_ascii_alphanumeric", "is_ascii_hexdigit",
            "is_ascii_whitespace", "is_ascii_control", "is_ascii_punctuation", "is_ascii_graphic",
        ]
        flags = " | ".join(f"((c.{method}() as u32) << {i})" for i, method in enumerate(methods))
        source.write_text(f"""
fn byte(c: u8) -> u32 {{ {flags} }}
fn scalar(c: char) -> u32 {{ {flags} }}
pub fn flags(seed: u32) -> u32 {{
    let mut h = seed;
    for i in 0u32..256 {{
        let c = i as u8;
        h = h.wrapping_mul(31).wrapping_add(byte(c));
        h = h.wrapping_mul(31).wrapping_add(scalar(c as char));
    }}
    h.wrapping_add(scalar('Ł')).wrapping_add(scalar('𝕊'))
}}
pub fn boundaries(x: u32) -> u32 {{
    let mut count = 0;
    let ws = ({{ count += 1; if x == 0 {{ '\\x0b' }} else {{ '\\x0c' }} }}).is_ascii_whitespace();
    count * 10 + ws as u32
}}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["flags", "boundaries"])
        self.assertEqual(report["verified_samples"], 64)

    def test_ordered_generics_and_slice_swap(self):
        source = self.root / "order.rs"
        source.write_text("""
fn before<T: Ord>(a: &T, b: &T) -> bool { a != b && a < b }
fn pair<T: Ord>(values: &mut [T]) {
    if before(&values[1], &values[0]) { values.swap(0, 1); }
}
pub fn first(a: i32, b: i32) -> i32 {
    let mut values = [a, b];
    pair(&mut values);
    values[0]
}
pub fn flags(a: i32, b: i32) -> i32 { before(&(a < 0), &(b < 0)) as i32 }
fn exchange(values: &mut [i32]) {
    let mut i = 0;
    values.swap({ i += 1; i }, { i -= 1; i });
}
pub fn indices(a: i32, b: i32) -> i32 {
    let mut values = [a, b];
    exchange(&mut values);
    values[0]
}
pub fn partial<T: PartialOrd>(a: T, b: T) -> bool { a < b }
pub fn custom(a: i32, b: i32) -> bool {
    before(&std::cmp::Reverse(a), &std::cmp::Reverse(b))
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIn("unsupported ordering", items["custom"]["todo"])
        self.assertIsNone(items["partial"]["todo"])
        self.assertCountEqual(report["verified_symbols"], ["first", "flags", "indices"])
        self.assertEqual(report["verified_samples"], 96)

    def test_ordering_methods_evaluate_once(self):
        source = self.root / "comparison.rs"
        source.write_text("""
struct BaOrdering { code: i32 }
fn sign<T: Ord>(x: &T, y: &T) -> i32 {
    match x.cmp(y) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
pub fn order(x: i32, y: i32) -> i32 {
    let mut n = 1;
    let low = { n += 1; x }.min({ n *= 3; y });
    let high = { n -= 1; x }.max({ n *= 2; y });
    let cmp = { n += 2; low }.cmp(&{ n *= 3; high });
    let code = match cmp {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
        std::cmp::Ordering::Greater => 3,
    };
    BaOrdering { code }.code + 10 * n + sign(&x, &y)
}
pub fn flags(x: u8, y: u8) -> i32 { sign(&(x > 0), &(y > 0)) }
pub fn custom(x: i32, y: i32) -> i32 {
    sign(&std::cmp::Reverse(x), &std::cmp::Reverse(y))
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertIn("unsupported ordering", items["custom"]["todo"])
        self.assertCountEqual(report["verified_symbols"], ["order", "flags"])
        self.assertEqual(report["verified_samples"], 64)

    def test_integer_selection_and_text_ownership(self):
        source = self.root / "selection.rs"
        source.write_text("""
pub fn lowest(x: i8) -> i8 { x.isolate_lowest_one() }
pub fn unsigned(x: u64) -> u64 { x.isolate_lowest_one() }
pub fn compare(x: i32, y: i32) -> i32 { std::cmp::min(x, y) }
pub fn ordered(x: i32) -> i32 {
    let mut state = 0;
    let result = ({ state += 1; std::cmp::max })(
        { state *= 2; if x > 0 { 3 } else { 1 } },
        { state += 1; state }
    );
    state * 10 + result
}
pub fn owned(x: i32) -> i32 {
    let mut calls = 0;
    let a = { calls += 1; if x < 0 { "é" } else { "xyz" } }.to_string();
    let b = a.to_string();
    calls * 10 + a.len() as i32 + b.len() as i32
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 160)

    def test_arithmetic_constants_verify(self):
        # Small verification inputs only: edge inputs would overflow the
        # Rust oracle first, since it runs with overflow-checks=yes.
        source = self.root / "arithmetic.rs"
        source.write_text("""
const SCALE: i32 = 3;
const NEG: i64 = -17;
const FLAG: bool = true;

pub fn scaled(x: i32) -> i32 { x * SCALE }
pub fn negated(x: i64) -> i64 { x + NEG }
pub fn gated(x: i32) -> i32 {
    const LOCAL: i32 = 5;
    if FLAG { x + LOCAL } else { 0 }
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify")
        self.assertCountEqual(report["verified_symbols"], ["scaled", "negated", "gated"])
        code = (port / "port.blood").read_text()
        self.assertIn("(-17i64)", code)
        self.assertIn("if true", code)

    def test_scalar_constants_verify_bitwise(self):
        source = self.root / "constants.rs"
        source.write_text("""
const DENOM: f64 = 3.0;
const THIRD: f64 = 1.0 / DENOM;
const NEG_ZERO: f64 = -0.0;
const NAN_PAYLOAD: f64 = f64::from_bits(0x7FF8123456789ABC);

pub fn third(x: f64) -> f64 { x * THIRD }
pub fn negative_zero(x: f64) -> f64 { x * NEG_ZERO }
pub fn nan_payload(x: f64) -> f64 { if x.is_nan() { x } else { NAN_PAYLOAD } }
pub fn maxed(x: i32) -> i32 { if x > i32::MAX - 1 { i32::MAX } else { x } }
pub fn mined() -> i32 { i32::MIN }
pub fn lowest() -> i64 { i64::MIN }
pub fn bits(x: u32) -> u32 { x | u32::MAX & 0xff }
pub fn wide(x: u64) -> u64 { x ^ u64::MAX }
pub fn inf_check(x: f64) -> f64 { if x > f64::MAX / 2.0 { f64::INFINITY } else { x } }
pub fn eps() -> f64 { f64::EPSILON }
pub fn tiny() -> f64 { f64::MIN_POSITIVE }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        names = [
            "third", "negative_zero", "nan_payload", "maxed", "mined", "lowest",
            "bits", "wide", "inf_check", "eps", "tiny",
        ]
        self.assertCountEqual(report["verified_symbols"], names)
        # The verification compares floats bitwise, so these assertions only
        # pass if the emitted constants reproduce the exact bit patterns.
        code = (port / "port.blood").read_text()
        self.assertIn("f64.from_bits(4599676419421066581)", code)  # 1.0 / 3.0
        self.assertIn("f64.from_bits(9223372036854775808)", code)  # -0.0
        self.assertIn("f64.from_bits(9221140253039434428)", code)  # NaN payload
        self.assertIn("f64.from_bits(9218868437227405312)", code)  # infinity
        self.assertIn("f64.from_bits(4372995238176751616)", code)  # epsilon
        self.assertIn("(-2147483648i32)", code)  # i32::MIN
        self.assertIn("(-9223372036854775808i64)", code)  # i64::MIN
        self.assertIn("18446744073709551615", code)  # u64::MAX
        self.assertIn("(4294967295", code)  # u32::MAX

    def test_literal_float_divisions(self):
        source = self.root / "division.rs"
        source.write_text("""
pub fn invalid32() -> u32 { (0.0f32 / 0.0).to_bits() }
pub fn invalid64() -> u64 { (0.0 / 0.0f64).to_bits() }
pub fn rounded() -> u32 { (16_777_217.0f32 / 5.0).to_bits() }
pub fn negative_zero() -> u64 { (-0.0f64 / 3.0).to_bits() }
pub fn infinity() -> u64 { (1.0f64 / -0.0).to_bits() }
pub fn runtime(x: f64) -> f64 { x / 3.0 }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], [
            "invalid32", "invalid64", "rounded", "negative_zero", "infinity", "runtime",
        ])
        code = (port / "port.blood").read_text()
        self.assertIn("f32.from_bits(2143289344)", code)
        self.assertIn("f64.from_bits(9221120237041090560)", code)
        self.assertIn("x / 3.0", code)

    def test_exact_denominators_and_negative_fractions(self):
        source = self.root / "fractions.rs"
        source.write_text("""
const SIXTH: f64 = 1.0 / 6.0;
const NEG_SEVENTH: f64 = -1.0 / 7.0;
const RATIO: f32 = 2.0 / -5.0;

pub fn sixth(x: f64) -> f64 { x * SIXTH }
pub fn seventh(x: f64) -> f64 { x * NEG_SEVENTH }
pub fn ratio(x: f32) -> f32 { x * RATIO }
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["sixth", "seventh", "ratio"])

    def test_unsigned_and_small_width_constants(self):
        source = self.root / "widths.rs"
        source.write_text("""
const SMALL: u8 = 255;
const NEG_SMALL: i8 = -128;
const MID: u16 = 65535;
const NEG_MID: i16 = -32768;

pub fn small(x: u8) -> u8 { x % SMALL }
pub fn neg_small(x: i8) -> i8 { if x == NEG_SMALL { 0 } else { x } }
pub fn mid(x: u16) -> u16 { x & MID }
pub fn neg_mid(x: i16) -> i16 { if x == NEG_MID { 0 } else { x } }
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(
            report["verified_symbols"], ["small", "neg_small", "mid", "neg_mid"]
        )

    def test_range_match_evaluates_subject_once(self):
        source = self.root / "range_match.rs"
        source.write_text("""
pub fn ranges(n: i32) -> i32 {
    let mut calls = 0;
    let v = match { calls += 1; n } {
        ..=-4 => 1,
        -3..0 => 2,
        0..=2 => 3,
        5.. => 4,
        _ => 5,
    };
    calls * 10 + v
}
pub fn complete(n: u8) -> i32 {
    match n { 0..=127 => 1, 128..=255 => 2 }
}
struct Wrapper<T>(T);
impl<T> Wrapper<T> { const K: u8 = 3; }
pub fn assoc(n: u8) -> u8 {
    match n { 0..=Wrapper::<u8>::K => 1, 4..=255 => 2 }
}
pub fn guarded_effect(n: u8) -> u8 {
    let mut calls = 0u8;
    (match { calls += 1; n } {
        x @ 0..=127 if x < 100 => 1,
        0..=127 => 2,
        128..=255 => 3,
    }) + calls
}
fn increment(n: &mut u8) -> bool { *n += 1; true }
pub fn mutating_call(n: u8, count: &mut u8) -> u8 {
    match n { 0 if increment(count) => 1, 0..=127 => 2, 128..=255 => 3 }
}
pub fn mutating_guard(n: u8) -> u8 {
    let mut calls = 0u8;
    (match { calls += 1; n } {
        0..=127 if { calls += 10; false } => 1,
        0..=127 => 2,
        128..=255 => 3,
    }) + calls
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(
            report["verified_symbols"],
            ["ranges", "complete", "assoc", "guarded_effect"],
        )
        self.assertIsNone(items["complete"]["todo"])
        self.assertIsNone(items["assoc"]["todo"])
        self.assertIsNone(items["guarded_effect"]["todo"])
        for name in ("mutating_guard", "mutating_call"):
            self.assertIn("effectful range match guard", items[name]["todo"])

    def test_tuple_bindings_and_boolean_assignments(self):
        source = self.root / "tuples.rs"
        source.write_text("""
use std::cell::Cell;
fn next(n: &mut i32) -> (i32, (i32, i32)) {
    *n += 1;
    (*n, (2, 3))
}
#[allow(non_snake_case)]
fn sum((mut a, _): (i32, i32), baTuple0: i32) -> i32 {
    a += baTuple0;
    a
}
pub fn once(mut n: i32) -> i32 {
    let (a, (_, c)) = next(&mut n);
    sum((a, 0), c) + n
}
pub fn borrowed(n: i32) -> i32 {
    let t = (n, 3);
    let (a, b) = &t;
    *a + *b
}
pub fn eager(n: i32) -> i32 {
    let mut calls = 0;
    let mut b = false;
    b &= { calls += 1; n == 0 };
    b |= { calls += 2; n > 0 };
    b ^= { calls += 4; n == 1 };
    calls * 10 + b as i32
}
pub fn alias(n: i32) -> i32 {
    let c = Cell::new(n);
    let (a, _) = (&c, 0);
    a.set(7);
    c.get()
}
pub fn write(n: i32) -> i32 {
    let mut t = (n, 1);
    let (ref mut a, _) = t;
    *a += 2;
    t.0
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["once", "borrowed", "eager", "write"])
        self.assertIn("tuple binding", items["alias"]["todo"])

    def test_option_constructor_type_before_method_call(self):
        source = self.root / "option_method.rs"
        source.write_text("""
pub fn present(n: i32) -> i32 {
    match Some(n).unwrap_or(0) { 0 => 7, x => x }
}
pub fn absent(n: i32) -> i32 {
    match None::<i32>.unwrap_or(n) { 0 => 7, x => x }
}
pub fn nested(n: i32) -> i32 {
    match Some(Some(n)).unwrap_or(None) { Some(v) => v, None => 7 }
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["present", "absent", "nested"])
        self.assertEqual(report["verified_samples"], 96)

    def test_enum_alternatives_share_bindings(self):
        source = self.root / "alternatives.rs"
        source.write_text("""
#[derive(Clone, Copy)]
enum Event { Idle, Closed, Single(i32), Pair(i32, i32) }
impl Event {
    fn read(self) -> i32 {
        match self {
            Self::Idle | Self::Closed => -1,
            Self::Single(x) | Self::Pair(_, x) => x,
        }
    }
}
pub fn read(n: i32) -> i32 {
    let mut calls = 0;
    let value = match { calls += 1; n & 3 } {
        0 => Event::Idle,
        1 => Event::Closed,
        2 => Event::Single(n),
        _ => Event::Pair(100, n),
    };
    calls + value.read()
}
pub fn conditional(n: i32) -> i32 {
    let event = if n > 0 { Event::Single(1) } else { Event::Pair(3, 4) };
    if let Event::Single(x) | Event::Pair(x, _) = event { x } else { 0 }
}
pub fn nested(n: i32) -> i32 {
    match Some(n & 3) { Some(0 | 1) => 1, _ => 0 }
}
pub fn mutable(n: i32) -> i32 {
    let mut event = Event::Single(n);
    match &mut event {
        Event::Single(x) | Event::Pair(_, x) => *x += 5,
        _ => (),
    }
    event.read()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["read", "conditional", "nested"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIn("mutable pattern alias", items["mutable"]["todo"])

    def test_string_constants(self):
        source = self.root / "text.rs"
        source.write_text("""
const TEXT: &str = concat!("caf", "é");
const EMPTY: &str = "";
const TEMPLATE: &str = "$name";
pub fn textual(x: i32) -> i32 { if TEXT.len() == 5 && EMPTY.is_empty() { x } else { 0 } }
pub fn template() -> &'static str { TEMPLATE }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["textual"])
        self.assertIsNone(items["template"]["todo"])

    def test_deferred_scalar_initialization_matches_rust(self):
        source = self.root / "locals.rs"
        source.write_text("""
pub fn branches(n: i32) -> i32 {
    let x: i32;
    if n < 0 {
        x = -n;
    } else if n == 0 {
        x = 7;
    } else {
        x = n * 2;
    }
    x + 1
}
pub fn early(n: i32) -> i32 {
    let x: i32;
    if n == 0 {
        return 0;
    }
    x = n * 3;
    x
}
pub fn diverging(n: i32) -> i32 {
    let x: i32;
    if n < 0 {
        x = -n + 4;
    } else {
        return n + 8;
    }
    x
}
pub fn nested_return(n: i32) -> i32 {
    let x: i32;
    if n < 0 {
        if n == -1 {
            return -100;
        }
        x = n - 1;
    } else {
        if n == 0 {
            return 100;
        }
        x = n + 1;
    }
    x * 2
}
pub fn inferred(n: i32) -> i32 {
    let x;
    x = n + 2;
    x * 2
}
pub fn shadowed(n: i32) -> i32 {
    let x: i32;
    if n > 0 { x = n; } else { x = 0; }
    let x = x + 1;
    let y: i32;
    if x > 2 { y = x * 2; } else { y = x; }
    y
}
pub fn boolean(n: i32) -> i32 {
    let flag: bool;
    flag = n > 0;
    if flag { 1 } else { 0 }
}
pub fn floating(n: i32) -> i32 {
    let x: f64;
    if n > 0 { x = 1.5; } else { x = -2.5; }
    if x > 0.0 { 1 } else { 0 }
}
pub fn character(n: i32) -> i32 {
    let c: char;
    if n > 0 { c = 'a'; } else { c = 'b'; }
    if c == 'a' { 1 } else { 0 }
}
pub fn unsigned(n: u32) -> u32 {
    let x: u32;
    if n % 2 == 0 { x = n + 1; } else { x = n * 2; }
    x
}
pub fn loop_initialized(n: i32) -> i32 {
    let mut x: i32;
    let mut i = 0;
    loop {
        x = n + i;
        i += 1;
        if i > 1 {
            break;
        }
    }
    x * 2
}
pub fn match_initialized(n: i32) -> i32 {
    let x: i32;
    match n {
        0 => { x = 7; }
        1 => { x = 11; }
        _ => { x = n * 2; }
    }
    x + 1
}
pub fn shift_assignment(n: u32) -> u32 {
    let mut x: u32;
    let shift: i32;
    if n > 3 {
        x = n;
        shift = 3;
    } else {
        x = n + 1;
        shift = 1;
    }
    x <<= shift;
    x
}
pub fn bool_xor(n: i32) -> i32 {
    let a: bool;
    let b: bool;
    a = n > 0;
    b = n % 2 == 0;
    if a ^ b { 1 } else { 0 }
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--count", "32")
        self.assertEqual(report["translated"], 14)
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "branches",
                "early",
                "diverging",
                "nested_return",
                "inferred",
                "shadowed",
                "boolean",
                "floating",
                "character",
                "unsigned",
                "loop_initialized",
                "match_initialized",
                "shift_assignment",
                "bool_xor",
            ],
        )
        self.assertEqual(report["verified_samples"], 448)

    def test_specialized_numeric_updates_and_clamp_order(self):
        source = self.root / "updates.rs"
        source.write_text("""
fn product<T: std::ops::MulAssign>(mut x: T, y: T) -> T { x *= y; x }
fn shift<T: std::ops::ShrAssign<i32>>(mut x: T, n: i32) -> T { x >>= n; x }
pub fn scale(n: i32) -> f64 { product(n as f64, -0.5) }
pub fn shifted(x: u64) -> u64 { shift(x, (x % 64) as i32) }
pub fn ordered(n: i32) -> i32 {
    let mut state = 1;
    let v = ({ state += 2; n }).clamp({ state *= 5; -state }, { state += 7; state });
    v + state
}
fn inverted(n: i32) -> i32 { n.clamp(5, 2) }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["translated"], 6)
        self.assertCountEqual(report["verified_symbols"], ["scale", "shifted", "ordered"])
        self.assertEqual(report["verified_samples"], 96)
        (port / "clamp_test.blood").write_text("""namespace baport
test "invalid bounds" { let ignored = inverted(3) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_scalar_struct_constants_and_integer_assignment(self):
        source = self.root / "flags.rs"
        source.write_text("""
#[derive(Copy, Clone)]
struct Status(u8);
impl Status {
    const HIGH: Self = Self(1 << 7);
    const LOW: Self = Self(1);
}
#[derive(Copy, Clone)]
struct Bias { value: i16 }
const OFFSET: Bias = Bias { value: -123 };
fn toggle<T: Copy + std::ops::BitXorAssign>(mut x: T, y: T) -> T {
    x ^= y;
    x
}
pub fn flags(x: u8) -> i16 {
    let status;
    if x == 0 { status = Status::LOW; } else { status = Status::HIGH; }
    toggle(x, status.0) as i16 + OFFSET.value
}
pub fn words(x: u64) -> u64 { toggle(x, 1u64 << 63) }
fn indexed<T: Copy + std::ops::BitXorAssign>(xs: &mut [T], y: T) {
    xs[0] ^= y;
}
pub fn flip(x: u8) -> u8 {
    let mut xs = [x, 42];
    indexed(&mut xs, 10);
    xs[0]
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["flags", "words", "flip"])
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["indexed"]["todo"])
        port = self.root / "port"
        (port / "indexed_test.blood").write_text("""namespace baport
test "indexed xor" {
    let xs = [7u8, 42u8]
    indexed<u8>(mut xs, 10)
    assert xs[0] == 13 && xs[1] == 42
    indexed__u8(mut xs, 10)
    assert xs[0] == 7 && xs[1] == 42
    assert flip(7) == 13
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)

    def test_nested_enum_struct_constants(self):
        source = self.root / "aggregate_constants.rs"
        source.write_text("""
#[derive(Copy, Clone)]
enum Sign { Negative = -2, Zero = 0, Positive = 7 }
#[derive(Copy, Clone)]
struct Nested { sign: Sign, score: u16 }
#[derive(Copy, Clone)]
struct Outer { inner: Nested, flag: bool, level: u8 }
const OUTER: Outer = Outer {
    inner: Nested { sign: Sign::Negative, score: 513 },
    flag: true,
    level: 9,
};
pub fn read_constant(x: u32) -> u32 {
    let sign = match OUTER.inner.sign {
        Sign::Negative => 1u32,
        Sign::Zero => 2,
        Sign::Positive => 3,
    };
    let flag = if OUTER.flag { 16u32 } else { 0 };
    sign + OUTER.inner.score as u32 + OUTER.level as u32 + flag + (x % 3)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["read_constant"])
        self.assertIsNone(items["read_constant"]["todo"])

    def test_deferred_copy_enum_with_sparse_discriminants(self):
        source = self.root / "enum_local.rs"
        source.write_text("""
#[derive(Clone, Copy)]
enum State { Ready = -3, Busy = 11 }
pub fn select(n: i32) -> i32 {
    let state;
    match n {
        0 => return 42,
        1 => state = State::Ready,
        _ => state = State::Busy,
    }
    match state { State::Ready => -3, State::Busy => 11 }
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertIsNone(items["select"]["todo"])
        self.assertEqual(report["verified_symbols"], ["select"])
        self.assertIn("let state: State = State.Ready", (port / "port.blood").read_text())

    def test_deferred_wide_locals(self):
        source = self.root / "wide_locals.rs"
        source.write_text("""
pub fn wide_local(n: i32) -> i32 {
    let x: u128;
    x = n as u128;
    x as i32
}
pub fn signed_high(n: i32) -> i32 {
    let x: i128;
    if n < 0 { x = n as i128; } else { x = (n as i128) << 64; }
    (x >> 64) as i32
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["wide_local", "signed_high"])
        self.assertEqual(report["verified_samples"], 64)

    def test_deferred_non_scalars_stay_blocked(self):
        source = self.root / "blocked.rs"
        source.write_text("""
struct Pair(i32);
#[derive(Clone, Copy)]
enum Payload { Number(i32), Flag(bool) }
pub fn enum_local(n: i32) -> i32 {
    let p: Payload;
    p = Payload::Number(n);
    match p { Payload::Number(v) => v, Payload::Flag(_) => 0 }
}
pub fn struct_local(n: i32) -> i32 {
    let p: Pair;
    p = Pair(n);
    p.0
}
pub fn vec_local(n: i32) -> i32 {
    let v: Vec<i32>;
    v = Vec::new();
    v.len() as i32 + n
}
pub fn reference_local(n: i32) -> i32 {
    let x = n;
    let r: &i32;
    r = &x;
    *r
}
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["translated"], 0)
        self.assertIn("uninitialized non-scalar", items["struct_local"]["todo"])
        self.assertIn("uninitialized non-scalar", items["enum_local"]["todo"])
        self.assertIn("uninitialized non-scalar", items["vec_local"]["todo"])
        self.assertIn("uninitialized non-scalar", items["reference_local"]["todo"])

    def test_numeric_tables_verify_bitwise(self):
        source = self.root / "tables.rs"
        source.write_text("""
const TABLE: [u32; 4] = [10, 20, 30, 40];
const NEGS: [i32; 3] = [-1, -2, i32::MIN];
const FLOATS: [f64; 3] = [1.0 / 3.0, -0.0, f64::INFINITY];
const MASKS: [u64; 2] = [u64::MAX, 0xFFFF];

pub fn lookup(x: u32) -> u32 { TABLE[(x as usize) % 4] + TABLE[0] }
pub fn negs(x: i32) -> i32 { NEGS[(x as usize) % 3] }
pub fn floats(x: f64) -> f64 {
    let i: usize = if x > 0.0 { 0 } else { 1 };
    FLOATS[i] * x
}
pub fn masks(x: u64) -> u64 { x & MASKS[0] | MASKS[1] }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["lookup", "negs", "floats", "masks"]
        )
        code = (port / "port.blood").read_text()
        # Integer tables suffix the first element so inline literals typecheck.
        self.assertIn("[10u32, 20, 30, 40]", code)
        self.assertIn("[(-1i32), (-2), (-2147483648)]", code)
        self.assertIn("[18446744073709551615u64, 65535]", code)
        # Float elements keep their exact bit patterns: 1/3, -0.0, infinity.
        self.assertIn(
            "[f64.from_bits(4599676419421066581), f64.from_bits(9223372036854775808),"
            " f64.from_bits(9218868437227405312)]",
            code,
        )

    def test_bool_and_small_width_tables(self):
        source = self.root / "small.rs"
        source.write_text("""
const FLAGS: [bool; 2] = [true, false];
const SMALLS: [u8; 3] = [1, 2, 255];
const WIDES: [i16; 2] = [i16::MIN, 32767];
const F32S: [f32; 2] = [0.5, -1.0 / 3.0];

pub fn flags(x: i32) -> i32 { if FLAGS[0] && !FLAGS[1] { x } else { 0 } }
pub fn smalls(x: u8) -> u8 { SMALLS[(x % 3) as usize] }
pub fn wides(x: i16) -> i16 { if x == WIDES[0] { WIDES[1] } else { x } }
pub fn f32s(x: f32) -> f32 { x * F32S[0] + F32S[1] }
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(
            report["verified_symbols"], ["flags", "smalls", "wides", "f32s"]
        )

    def test_immutable_static_tables_and_scalars(self):
        source = self.root / "statics.rs"
        source.write_text("""
static STATIC_TABLE: [u32; 3] = [100, 200, 300];
static STATIC_SCALAR: i32 = -5;
static STATIC_FLOATS: [f64; 2] = [1.0 / 7.0, -0.0];

pub fn static_table(x: u32) -> u32 { STATIC_TABLE[(x % 3) as usize] + x }
pub fn static_scalar(x: i32) -> i32 { x + STATIC_SCALAR }
pub fn static_floats(x: f64) -> f64 { x * STATIC_FLOATS[0] + STATIC_FLOATS[1] }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify")
        self.assertCountEqual(
            report["verified_symbols"], ["static_table", "static_scalar", "static_floats"]
        )
        code = (port / "port.blood").read_text()
        self.assertIn("[100u32, 200, 300]", code)
        self.assertIn("(-5i32)", code)
        # 1.0 / 7.0 and -0.0 keep their exact bit patterns inside the table.
        self.assertIn("f64.from_bits(4594314991293244562)", code)
        self.assertIn("f64.from_bits(9223372036854775808)", code)

    def test_mutable_statics_remain_todo(self):
        source = self.root / "mutable.rs"
        source.write_text("""
static mut COUNTER: [u32; 2] = [1, 2];
pub fn mutable(x: u32) -> u32 {
    unsafe { COUNTER[(x % 2) as usize] }
}
pub fn free(x: i32) -> i32 { x }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertIsNotNone(items["mutable"]["todo"])
        self.assertEqual(report["symbols"], ["free"])

    def test_ryu_tuple_table_verify_bitwise(self):
        # Rows copied from ryu's DOUBLE_POW5_INV_SPLIT plus edge rows with
        # zero limbs and u64::MAX in both positions.
        source = self.root / "ryu_table.rs"
        source.write_text("""
static DOUBLE_POW5_INV_SPLIT: [(u64, u64); 6] = [
    (1, 2305843009213693952),
    (11068046444225730970, 1844674407370955161),
    (5165088340638674453, 1475739525896764129),
    (0, 0),
    (u64::MAX, u64::MAX),
    (9774590264567735146, 1934281311383406679),
];

pub fn lo(x: u64) -> u64 { DOUBLE_POW5_INV_SPLIT[(x % 6) as usize].0 }
pub fn hi(x: u64) -> u64 { DOUBLE_POW5_INV_SPLIT[(x % 6) as usize].1 }
pub fn first(x: u64) -> u64 { lo(x).wrapping_add(hi(x)) }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["lo", "hi", "first"])
        code = (port / "port.blood").read_text()
        # The first tuple anchors inference: every leaf carries the suffix.
        self.assertIn("[(1u64, 2305843009213693952u64),", code)
        # Edge limbs decode exactly: zero pairs and u64::MAX in both positions.
        self.assertIn("(0, 0)", code)
        self.assertIn("(18446744073709551615, 18446744073709551615)", code)

    def test_tuple_table_with_padding(self):
        source = self.root / "padded.rs"
        source.write_text("""
const TABLE: [(u8, u64, i16); 2] = [(7, 111, -15), (2, 222, 42)];
pub fn mixed(x: u64) -> i64 {
    let row = TABLE[(x % 2) as usize];
    row.0 as i64 + row.1 as i64 + row.2 as i64
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["mixed"])

    def test_position_and_reverse_ranges(self):
        source = self.root / "scans.rs"
        source.write_text("""
pub fn forward(n: u32) -> u32 {
    let mut seen = 0;
    let pos = [3, 1, 4, 1, 5, 9].iter().copied()
        .filter(|x| *x < 5).skip(1).position(|x| {
            seen = seen * 10 + x;
            x == n % 5
        });
    seen * 100 + pos.unwrap_or(99) as u32
}
pub fn backward(n: u32) -> u32 {
    let mut seen = 0;
    let pos = [3, 1, 4, 1].iter().rposition(|x| {
        seen = seen * 10 + *x;
        *x == n % 5
    });
    seen * 100 + pos.unwrap_or(99) as u32
}
pub fn snapshot(n: u32) -> u32 {
    let mut data = [1, 2, 1, 3];
    let pos = data.into_iter().rposition(|x| {
        data[2] = 4;
        x == n % 5
    });
    data[2] * 100 + pos.unwrap_or(99) as u32
}
pub fn reverse(n: u32) -> u32 {
    let mut trace = 0;
    let range_end = n % 6;
    for i in (std::ops::Range {
        end: { trace += 1; range_end },
        start: { trace *= 2; 1 },
    }).rev() {
        if i == 2 { continue; }
        trace = trace * 10 + i;
    }
    for i in (0..=range_end).rev() {
        if i == 1 { continue; }
        trace = trace * 10 + i;
    }
    trace
}
pub fn edges(n: u32) -> u32 {
    let mut count = n % 10;
    for _ in (i32::MIN..=i32::MIN).rev() { count += 1; }
    for _ in (u32::MAX..=u32::MAX).rev() { count += 1; }
    for _ in (4..=0).rev() { count += 1; }
    count
}
fn shared(x: &[std::cell::Cell<i32>]) -> Option<usize> {
    x.iter().position(|c| c.get() == 1)
}
fn mutable(x: &mut [i32]) -> Option<usize> {
    x.iter_mut().rposition(|c| *c == 1)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        for name in ["forward", "backward", "snapshot", "reverse", "edges"]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(report["verified_samples"], 160)
        for name in ["shared", "mutable"]:
            self.assertTrue(items[name]["todo"], name)

    def test_primitive_from_and_into(self):
        source = self.root / "conversions.rs"
        source.write_text("""
pub fn ordering(n: u8) -> u64 {
    let mut seq = 1u64;
    let wide = ({ seq += 1; u64::from })({ seq *= 3; n });
    let again: u64 = { seq += 1; n }.into();
    wide + again + seq
}
pub fn flags(n: i32) -> f64 {
    f64::from(n) + f64::from(n > 0) + f64::from(f32::from(n < 0))
}
pub fn code(n: u8) -> u32 {
    u32::from(char::from(n)) + Into::<u32>::into(n % 2 == 0)
}
mod local {
    pub trait Different { fn from(n: u8) -> u32; fn into(self) -> u32; }
    impl Different for u8 {
        fn from(n: u8) -> u32 { (n as u32) + 10 }
        fn into(self) -> u32 { (self as u32) + 20 }
    }
}
pub fn custom(n: u8) -> u32 {
    use local::Different;
    <u8 as Different>::from(n) + Different::into(n)
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 128)

    def test_immutable_text_snapshots(self):
        source = self.root / "borrowed.rs"
        source.write_text("""
struct Label<'a> { text: &'a str }
impl<'a> Label<'a> {
    fn read(&self) -> &'a str { self.text }
    fn replace(&mut self, next: &'a str) { self.text = next; }
}
fn label(text: &str) -> Label<'_> { Label { text } }
fn select<'a>(first: &'a str, second: &'a str, flag: bool) -> &'a str {
    if flag { return first; }
    second
}
pub fn snapshot(n: u32) -> u32 {
    let source = select("abc", "é水", n % 2 == 0);
    let mut item = label(source);
    let previous = item.read();
    item.replace("x");
    let mut hash = 0;
    for c in previous.chars() { hash = hash * 3 + c as u32; }
    hash + item.read().len() as u32 + source.len() as u32
}
fn mutable(s: &mut str) -> &mut str { s }
fn mutable_static(s: &'static mut str) -> &'static mut str { s }
fn nested(s: &str) -> Option<&str> { Some(s) }
#[derive(Clone, Copy)]
struct CopyLabel<'a> { text: &'a str }
fn copy_label(text: &str) -> CopyLabel<'_> { CopyLabel { text } }
struct Wrapper { value: String }
impl std::ops::Deref for Wrapper {
    type Target = str;
    fn deref(&self) -> &str { "different" }
}
fn coerced(w: &Wrapper) -> &str { w }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 32)
        self.assertEqual(items["mutable"]["todo"], "escaping borrow")
        self.assertEqual(items["mutable_static"]["todo"], "escaping borrow")
        self.assertIsNone(items["nested"]["todo"])
        self.assertIsNone(items["copy_label"]["todo"])
        self.assertIn("custom string coercion", items["coerced"]["todo"])

    def test_string_edits(self):
        source = self.root / "edits.rs"
        source.write_text(r"""
const TABLE: &[u8; 4] = b"A\x00\x80\xff";
const END: char = '界';
fn append(s: &mut String, n: usize) {
    s.push(END);
    s.push_str(&"é".repeat(n));
}
fn insert(at: usize) -> String {
    let mut text = "é水".to_string();
    text.insert(at, 'ß');
    text
}
pub fn edit(n: u32) -> u32 {
    let mut order = 0;
    let mut s = "é水".to_string();
    s.insert({ order += 1; 2 }, { order *= 3; 'ß' });
    s.insert_str(s.len(), "!");
    append(&mut s, (n % 4) as usize);
    let mut hash = order;
    for ch in s.chars() { hash = hash * 3 + ch as u32; }
    hash + TABLE[(n % 4) as usize] as u32
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 32)
        self.assertEqual(items["append"]["mut_params"], [0])
        (port / "index_test.blood").write_text("""namespace baport
test "edges" { assert insert(0) == "ßé水" && insert(5) == "é水ß" }
test "inside scalar" { let ignored = insert(1) }
test "outside string" { let ignored = insert(6) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=2", result.stdout + result.stderr)
        self.assertIn("utf8_boundary", result.stdout + result.stderr)

    def test_string_replace_range(self):
        source = self.root / "replace.rs"
        source.write_text("""
#![allow(dead_code)]
fn splice(start: usize, end: usize, part: &str) -> String {
    let mut s = "é水".to_string();
    s.replace_range(start..end, part);
    s
}
fn inclusive(end: usize) -> String {
    let mut s = "é水".to_string();
    s.replace_range(..=end, "");
    s
}
fn change<T: Copy>(s: &mut String, value: T) -> T {
    s.replace_range(2..=4, "β");
    value
}
fn custom(s: &mut String, range: impl std::ops::RangeBounds<usize>) {
    s.replace_range(range, "!");
}
fn before_check(stop: bool) -> u32 {
    let mut s = String::new();
    s.replace_range(1..3, { if stop { return 7; } "!" });
    0
}
pub fn probe(n: u32) -> u32 {
    let mut order = 0u32;
    let mut v = vec!["é水!".to_string()];
    v[{ order += 1; 0 }].replace_range(
        { order = order * 10 + 2; 2 }..{ order = order * 10 + 3; 5 },
        { order = order * 10 + 4; if n % 2 == 0 { "木" } else { "花" } },
    );
    let mut s = v.pop().unwrap();
    let mut hash = order;
    for ch in s.chars() { hash = hash * 3 + ch as u32; }
    let value = change(&mut s, n);
    let tail = 4..s.len();
    s.replace_range(tail, "");
    ({ hash += 1; String::replace_range })(&mut s, ..2, "x");
    s.replace_range(s.len().., "!");
    for ch in s.chars() { hash = hash * 3 + ch as u32; }
    s.replace_range(.., "");
    value ^ hash ^ s.len() as u32 ^ before_check(true)
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 32)
        self.assertEqual(report["blocked"], 1)
        self.assertTrue(items["custom"]["todo"])
        (port / "replace_test.blood").write_text("""namespace baport
test "edges" {
    assert splice(0, 0, "a") == "aé水"
    assert splice(5, 5, "!") == "é水!"
    assert splice(0, 5, "") == ""
    assert splice(2, 5, "😀") == "é😀"
    assert inclusive(1) == "水"
    let s: str = "é水"
    let x: u64 = change<u64>(mut s, 9u64)
    assert s == "éβ" && x == 9
}
test "inside start" { let ignored = splice(1, 2, "") }
test "inside end" { let ignored = splice(0, 3, "") }
test "reversed" { let ignored = splice(5, 2, "") }
test "outside" { let ignored = splice(2, 6, "") }
test "overflow" { let ignored = inclusive(18446744073709551615u64) }
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        log = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=5", log)
        self.assertEqual(log.count("blood trap: utf8_boundary"), 2)
        self.assertEqual(log.count("blood trap: assertion_failed"), 3)

    def test_string_tables(self):
        source = self.root / "names.rs"
        source.write_text("""
const WORDS: [&str; 3] = ["", "Éa", "aBc"];
static OTHER: [&str; 3] = ["", "éA", "AbC"];
static INDIRECT: [&str; 1] = [WORDS[2]];
static ESCAPED: [&str; 1] = ["$value"];
fn word(i: usize) -> &'static str { WORDS[i] }
fn indirect() -> &'static str { INDIRECT[0] }
fn escaped() -> &'static str { ESCAPED[0] }
pub fn compare(x: u32) -> u32 {
    let i = (x % 3) as usize;
    word(i).eq_ignore_ascii_case(OTHER[i]) as u32
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_samples"], 32)
        self.assertIn("nonliteral string table", items["indirect"]["todo"])
        self.assertIsNone(items["escaped"]["todo"])

    def test_iteration_over_constant_table(self):
        source = self.root / "iterate.rs"
        source.write_text("""
const NEGS: [i32; 3] = [-1, -2, i32::MIN];

pub fn sum_first(x: i32) -> i32 {
    let mut total = x;
    for v in NEGS { total = total.wrapping_add(v); }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["verified_symbols"], ["sum_first"])

    def test_computed_table_expressions(self):
        source = self.root / "computed.rs"
        source.write_text("""
const BASE: u32 = 7;
const COMPUTED: [u32; 3] = [BASE, BASE * 2, BASE + 100];
const NESTED_REF: [u32; 2] = [COMPUTED[1] as u32, 3];

pub fn computed(x: u32) -> u32 { COMPUTED[(x % 3) as usize] * x }
pub fn nested(x: u32) -> u32 { NESTED_REF[(x % 2) as usize] + x }
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["computed", "nested"])

    def test_enumerate_zip_and_tuple_patterns_differentially(self):
        source = self.root / "iterators.rs"
        source.write_text("""
use std::cell::Cell;

fn zip_slices(a: &[i32], b: &[i32]) -> i32 {
    a.iter().zip(b.iter()).map(|(x, y)| *x * 10 + *y).sum()
}
pub fn zip_slices_export(n: i32) -> i32 {
    let a = [n, 2, 3];
    let b = [4, 5];
    zip_slices(&a, &b)
}

pub fn enumerate_tuple(n: i32) -> i32 {
    (0..4).enumerate().map(|(i, x)| i as i32 * 10 + x + n).sum()
}
pub fn enumerate_effect_order(n: i32) -> i32 {
    let filters = Cell::new(0);
    let maps = Cell::new(0);
    let sum = (0..5)
        .enumerate()
        .filter(|(i, x)| {
            filters.set(filters.get() + 1);
            (*x + *i as i32) % 2 == 0
        })
        .map(|(i, x)| {
            maps.set(maps.get() + 1);
            i as i32 * 10 + x + n
        })
        .sum::<i32>();
    filters.get() * 1000 + maps.get() * 100 + sum
}
pub fn enumerate_after_filter(n: i32) -> i32 {
    (0..5)
        .filter(|x| x % 2 == 0)
        .enumerate()
        .map(|(i, x)| i as i32 * 10 + x + n)
        .sum()
}
pub fn enumerate_wildcard(n: i32) -> i32 {
    (0..4).enumerate().map(|(_, x)| x + n).sum()
}
pub fn tuple_rest(n: i32) -> i32 {
    (0..3).enumerate().map(|(i, ..)| i as i32 + n).sum()
}
pub fn zip_nested_tuple(n: i32) -> i32 {
    let a = [n, 2, 3];
    let b = [4, 5];
    a.iter()
        .zip(b.iter())
        .enumerate()
        .map(|(i, (x, y))| i as i32 * 100 + *x * 10 + *y)
        .sum()
}
pub fn zip_short_left(n: i32) -> i32 {
    let a = [n, 2];
    let b = [4, 5, 6, 7];
    a.iter().zip(b.iter()).map(|(x, y)| *x * 10 + *y).sum()
}
pub fn zip_borrowed_slice(n: i32) -> i32 {
    let a = [n, 2, 3];
    let b = [4, 5];
    a.iter().zip(&b[..]).map(|(x, y)| *x * 10 + *y).sum()
}
pub fn zip_evaluation_order(n: i32) -> i32 {
    let log = Cell::new(0);
    let a = [n, 1, 2];
    let b = [4, 5];
    let total = ({ log.set(1); a })
        .into_iter()
        .zip({ log.set(log.get() * 10 + 2); b })
        .fold({ log.set(log.get() * 10 + 3); 0 }, |acc, (x, y)| acc + x * 10 + y);
    total * 1000 + log.get()
}
pub fn zip_any_short(n: i32) -> i32 {
    let calls = Cell::new(0);
    let found = [0, 2, 3]
        .iter()
        .zip([4, 5].iter())
        .any(|(x, y)| {
            calls.set(calls.get() + 1);
            *x + *y >= n
        });
    calls.get() * 10 + if found { 1 } else { 0 }
}
pub fn zip_all_short(n: i32) -> i32 {
    let calls = Cell::new(0);
    let yes = [0, 2, 3]
        .iter()
        .zip([4, 5].iter())
        .all(|(x, y)| {
            calls.set(calls.get() + 1);
            *x + *y < n
        });
    calls.get() * 10 + if yes { 1 } else { 0 }
}
pub fn zip_wildcard(n: i32) -> i32 {
    [n, 2].iter().zip([4, 5].iter()).map(|(x, _)| *x).sum()
}
pub fn zip_empty(n: i32) -> i32 {
    let empty: [i32; 0] = [];
    (empty.iter().zip([n].iter()).count() + [n].iter().zip(empty.iter()).count()) as i32 + n
}
pub fn zip_tuple_items(n: i32) -> i32 {
    let a = [(n, 1), (2, 3)];
    let b = [4, 5];
    a.iter().zip(b.iter()).map(|((x, y), z)| x * 100 + y * 10 + z).sum()
}
pub fn zip_move_capture(n: i32) -> i32 {
    let mut offset = n;
    let total = [1, 2]
        .iter()
        .zip([3, 4].iter())
        .map(move |(x, y)| {
            offset += 1;
            *x + *y + offset
        })
        .sum::<i32>();
    total * 10 + offset
}
pub fn zip_capture_after_argument(n: i32) -> i32 {
    let mut value = n;
    let total = [1]
        .into_iter()
        .zip({ value += 7 - n; [2] })
        .map(move |(x, y)| x + y + value)
        .sum::<i32>();
    total * 10 + value
}
pub fn for_tuple_patterns(n: i32) -> i32 {
    let mut total = n;
    for (i, (x, y)) in [n, 2, 3].iter().zip([4, 5].iter()).enumerate() {
        total += i as i32 * 100 + *x * 10 + *y;
    }
    total
}
pub fn for_wildcard(n: i32) -> i32 {
    let mut total = n;
    for (_, y) in [n, 2].iter().zip([4, 5].iter()) {
        total += *y;
    }
    total
}
pub fn nested_tuple_rest(n: i32) -> i32 {
    let data = [(n, 1, 2), (3, 4, 5)];
    let mut total = 0;
    for (x, .., z) in data {
        total += x * 10 + z;
    }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "zip_slices_export",
                "enumerate_tuple",
                "enumerate_effect_order",
                "enumerate_after_filter",
                "enumerate_wildcard",
                "tuple_rest",
                "zip_nested_tuple",
                "zip_short_left",
                "zip_borrowed_slice",
                "zip_evaluation_order",
                "zip_any_short",
                "zip_all_short",
                "zip_wildcard",
                "zip_empty",
                "zip_tuple_items",
                "zip_move_capture",
                "zip_capture_after_argument",
                "for_tuple_patterns",
                "for_wildcard",
                "nested_tuple_rest",
            ],
        )
        self.assertEqual(report["verified_samples"], 640)

    def test_zip_rejects_adapted_or_mutable_iterables(self):
        source = self.root / "zip_limits.rs"
        source.write_text("""
use std::cell::Cell;

pub fn zip_after_map(n: i32) -> i32 {
    [n, 2].iter().map(|x| *x).zip([4, 5].iter()).count() as i32
}
pub fn zip_mutable(n: i32) -> i32 {
    let mut a = [n, 2];
    let b = [4, 5];
    a.iter_mut().zip(b.iter()).count() as i32
}
pub fn zip_range(n: i32) -> i32 {
    (0..3).zip(4..6).count() as i32 + n
}
pub fn zip_adapted_right(n: i32) -> i32 {
    [n, 2].iter().zip([4, 5].iter().map(|x| *x)).count() as i32
}
pub struct ZipPair(pub i32);
pub fn zip_nonscalar_adapted_right(n: i32) -> i32 {
    [n, 2].iter().zip([ZipPair(4), ZipPair(5)].iter().map(|x| x.0)).count() as i32
}
pub fn zip_chars_effect_left(n: i32) -> u32 {
    let mut calls = 0u32;
    let total: u32 = [1u32, 2, 3].iter().map(|x| {
        calls += 1;
        *x
    }).zip("x".chars()).map(|(a, b)| a + b as u32).sum();
    total * 100 + calls + n as u32
}
pub fn zip_interior_mutability(n: i32) -> i32 {
    let a = [Cell::new(n)];
    let b = [4];
    a.iter().zip(b.iter()).map(|(x, y)| {
        x.set(*y);
        0
    }).sum()
}
pub fn enumerate_interior_mutability(n: i32) -> i32 {
    [Cell::new(n)].iter().enumerate().map(|(_, x)| {
        x.set(4);
        0
    }).sum()
}
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["symbols"], ["zip_after_map", "zip_adapted_right"])
        self.assertEqual(report["blocked"], 6)
        self.assertIsNone(items["zip_after_map"]["todo"])
        self.assertIn("zip source", items["zip_mutable"]["todo"])
        self.assertIn("zip source", items["zip_range"]["todo"])
        self.assertIsNone(items["zip_adapted_right"]["todo"])
        self.assertIn("zip iterable", items["zip_nonscalar_adapted_right"]["todo"])
        self.assertIn("zip iterable", items["zip_chars_effect_left"]["todo"])
        self.assertIn("non-scalar iterator tuple", items["zip_interior_mutability"]["todo"])
        self.assertIn("non-scalar iterator tuple", items["enumerate_interior_mutability"]["todo"])

    def test_whole_tuple_iterator_bindings(self):
        source = self.root / "rows.rs"
        source.write_text("""
use std::cell::Cell;
pub fn whole(n: i32) -> i32 {
    let rows = [(Some(n), 2), (None, 4)];
    let mut total = 0;
    for row in rows {
        total += row.0.unwrap_or(3) + row.1;
    }
    total
}
pub fn borrowed(n: i32) -> i32 {
    let rows = [(Some(n), 2), (None, 4)];
    rows.iter().map(|row| row.0.unwrap_or(3) + row.1).sum()
}
pub fn indirect(n: i32) -> i32 {
    let cell = Cell::new(n);
    for row in [(Some(&cell), 1)] {
        row.0.unwrap_or(&cell).set(3);
    }
    cell.get()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["whole", "borrowed"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIn("non-scalar iterator tuple", items["indirect"]["todo"])

    def test_mutable_tuple_bindings_and_float_identities(self):
        source = self.root / "tuple_items.rs"
        source.write_text("""
pub fn by_value(n: i32) -> i32 {
    let rows = [(n, 1)];
    let mut total = 0;
    for &(mut x, y) in rows.iter() {
        x += 5;
        total += x + y;
    }
    total + rows[0].0
}
pub fn by_reference(n: i32) -> i32 {
    let mut rows = [(n, 1)];
    for (x, y) in rows.iter_mut() { *x += *y; }
    rows[0].0
}
pub fn mapped(n: i32) -> i32 {
    [(n, 2)].iter().map(|&(mut x, y)| { x += y; x }).sum()
}
pub fn sum_bits(n: u32) -> u64 {
    [1.0f64].iter().zip([2.0f64]).filter(|_| n != 0)
        .map(|(x, y)| *x * y).sum::<f64>().to_bits()
}
pub fn product_bits(n: u32) -> u32 {
    [1.0f32].iter().filter(|_| n != 0).product::<f32>().to_bits()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 160)

    def test_const_expression_lengths_and_checked_table_reads(self):
        source = self.root / "table_reads.rs"
        source.write_text("""
const WIDTH: usize = 2;
const A: [u32; WIDTH * 2] = [11, 22, 33, 44];
static B: [(u8, u64); WIDTH] = [(4, 0), (7, u64::MAX - 1)];
fn combine(x: u64, y: u64) -> u64 { x ^ y }
pub fn safe(n: u32) -> u32 { A[(n % 4) as usize] }
pub fn scalar(n: u32) -> u32 { unsafe { *A.get_unchecked((n % 4) as usize) } }
fn at(index: usize) -> u32 { unsafe { *A.get_unchecked(index) } }
pub fn projected(n: u64) -> u64 {
    let i = n & 1;
    unsafe { combine(n, B.get_unchecked(i as usize).1 + 1) }
}
pub fn generic<const N: usize>(data: [u32; N]) -> u32 { data[0] }
static mut DATA: [u32; WIDTH] = [2, 3];
pub fn mutable(n: u32) -> u32 {
    #[allow(static_mut_refs)]
    unsafe { *DATA.get_unchecked((n % 2) as usize) }
}
pub fn local(n: u32) -> u32 {
    let data = [n, n];
    unsafe { *data.get_unchecked(0) }
}
pub fn side_effect(n: u32) -> u32 {
    let mut i = 0;
    (unsafe { *A.get_unchecked({ i += 1; i }) }) ^ n
}
pub fn mixed(n: u32) -> u32 {
    unsafe { let x = std::ptr::read(&n); *A.get_unchecked((x % 4) as usize) }
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(
            report["verified_symbols"], ["safe", "scalar", "projected", "local", "side_effect"]
        )
        self.assertIsNone(items["generic"]["todo"])
        for name in ["mutable", "mixed"]:
            self.assertTrue(items[name]["todo"])
        self.assertIsNone(items["at"]["todo"])
        # Only Blood runs the invalid index. Rust requires an in-bounds read.
        (port / "bounds.blood").write_text('''namespace baport
struct One {}
impl BaConst_usize for One { fn value() -> u64 { 1 } }
test "last entry" { assert at(3) == 44 && generic<One>([7]) == 7 }
test "past end" { let ignored = at(4) }
''')
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=1", result.stdout + result.stderr)

    def test_mutable_slice_chunks_ranges_and_fnmut(self):
        source = self.root / "mutable_slices.rs"
        source.write_text("""
pub fn fixed_chunks(n: u32) -> u64 {
    let len = (n % 13) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((i * 7 + n as usize) % 251) as u8; i += 1; }
    for p in xs.as_chunks_mut::<3>().0 { p.swap(0, 2); }
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64; }
    out
}
pub fn zipped_chunks(n: u32) -> u64 {
    let len = (n % 10) as usize * 3;
    let mut rgb = vec![0u8; len];
    let luma = vec![7u8; len / 3];
    for (pix, v) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(luma.iter()) {
        pix[0] = *v; pix[1] = v.wrapping_add(1); pix[2] = v.wrapping_add(2);
    }
    let mut out = len as u64;
    for x in rgb { out = out.wrapping_mul(31) + x as u64; }
    out
}
pub fn exact_chunks(n: u32) -> u64 {
    let len = (n % 17) as usize;
    let width = (n % 4) as usize + 1;
    let count = (n % 5) as usize;
    let row = [9u8, 8, 7, 6];
    let mut xs = vec![0u8; len];
    for dst in xs.chunks_exact_mut(width).take(count) {
        dst.copy_from_slice(&row[..width]);
    }
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64; }
    out
}
pub fn tuple_chunks(n: u32) -> u64 {
    let len = (n % 17) as usize;
    let mut xs = vec![0u8; len];
    let (chunks, rest) = xs.as_chunks_mut::<4>();
    for (x, dst) in chunks.iter_mut().enumerate() {
        dst[0] = x as u8;
        dst[3] = 9u8;
    }
    let done = chunks.len() * 4;
    for (x, dst) in rest.iter_mut().enumerate() { *dst = (done + x) as u8; }
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64; }
    out
}
pub fn range_iteration(n: u32) -> u64 {
    let mut xs = [1u8, 2, 3, 4];
    for v in xs[..3].iter_mut() { *v = v.wrapping_add((n % 20) as u8); }
    xs[0] as u64 + xs[1] as u64 * 31 + xs[2] as u64 * 37 + xs[3] as u64 * 41
}
pub fn mutable_range_alias(n: u32) -> u64 {
    let mut xs = [0u8; 16];
    let end = if n % 2 == 0 { 16 } else { 12 };
    let view = &mut xs[..end];
    for x in view { *x = (n % 251) as u8; }
    let mut out = 0u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64; }
    out
}
pub fn get_mut_places(n: u32) -> u64 {
    let mut xs = vec![1u8, 2, 3];
    let i = (n % 3) as usize;
    if let Some(v) = xs.get_mut(i) { *v = v.wrapping_add(1); }
    *xs.get_mut((n % 3) as usize).unwrap() = xs[(n % 3) as usize].wrapping_add(2);
    xs[0] as u64 + xs[1] as u64 * 31 + xs[2] as u64 * 37
}
fn apply_twice<F: FnMut(u8) -> u8>(mut f: F, x: u8) -> u8 {
    f(x).wrapping_add(f(x))
}
pub fn fnmut_capture(n: u32) -> u64 {
    let mut state = 1u8;
    let result = apply_twice(|v| { state = state.wrapping_add(v); state }, (n % 20) as u8);
    result as u64 + state as u64 * 31
}
""")
        report, functions = self.translate(source, self.root / "port", "--verify", "--edges")
        names = [
            "fixed_chunks", "zipped_chunks", "exact_chunks", "tuple_chunks",
            "range_iteration", "mutable_range_alias", "get_mut_places", "fnmut_capture",
        ]
        self.assertCountEqual(report["verified_symbols"], names)
        for name in names:
            self.assertIsNone(functions[name].get("todo"))
        self.assertEqual(report["verified_samples"], 256)

    def test_mutable_window_panics_match_rust(self):
        source = self.root / "window_panics.rs"
        source.write_text("""
pub fn zero_width() -> u64 {
    let mut xs = [1u8, 2];
    for x in xs.chunks_exact_mut(0) { x[0] = 3; }
    xs[0] as u64
}
pub fn missing_get() -> u64 {
    let mut xs = vec![1u8, 2];
    *xs.get_mut(7).unwrap() = 3;
    xs[0] as u64
}
""")
        port = self.root / "port"
        self.translate(source, port)
        (port / "panic_test.blood").write_text("""namespace baport
test "zero chunk width" { let ignored = zero_width() }
test "missing get_mut" { let ignored = missing_get() }
""")
        blood = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(blood.returncode, 0)
        self.assertIn("failed=2", blood.stdout + blood.stderr)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + "\nfn main() { zero_width(); }\n")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
        rust = subprocess.run([binary], capture_output=True, text=True)
        self.assertNotEqual(rust.returncode, 0)
        oracle.write_text(source.read_text() + "\nfn main() { missing_get(); }\n")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
        rust = subprocess.run([binary], capture_output=True, text=True)
        self.assertNotEqual(rust.returncode, 0)

    def test_nested_and_empty_array_constants(self):
        source = self.root / "matrices.rs"
        source.write_text("""
const MATRIX: [[u32; 2]; 2] = [[1, 2], [3, 4]];
const EMPTY: [u16; 0] = [];
pub fn matrix<T: Copy>(value: T, i: u32) -> (T, u32) {
    (value, MATRIX[((i >> 1) & 1) as usize][(i & 1) as usize])
}
pub fn lookup(x: u32) -> u32 {
    let mut calls = 0;
    let pair = matrix({ calls += 1; x }, { calls = calls * 10 + 2; x });
    let literal = matrix(7, 2);
    pair.0 ^ (pair.1 + calls * 100 + literal.0 + literal.1 + EMPTY.len() as u32)
}
struct Transform { rows: [[f32; 2]; 2] }
impl Transform {
    const BASE: Self = Self {
        rows: [[-0.0, 1.0 / 3.0], [f32::from_bits(0x7fc0ab12), 10.5]],
    };
}
pub fn bits(x: u32) -> u32 {
    let mut mat = Transform::BASE;
    mat.rows[1][1] = 3.5;
    mat.rows[((x >> 1) & 1) as usize][(x & 1) as usize].to_bits()
        ^ Transform::BASE.rows[1][1].to_bits()
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["lookup", "bits"])
        (port / "matrix_test.blood").write_text("""namespace baport
test "generic matrix lookup" {
    let calls = 0u32
    let pair = matrix<u16>({ calls += 1; 9 }, { calls = calls * 10 + 2; 3 })
    assert calls == 12 && pair.0 == 9 && pair.1 == 4
    let literal = matrix<u16>(7, 2)
    assert literal.0 == 7 && literal.1 == 3
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_aggregate_constant_variants_and_layout(self):
        source = self.root / "rows.rs"
        source.write_text("""
use std::num::NonZeroU32;
#[derive(Clone, Copy)]
struct Entry<T> { tag: u8, value: T, tail: i16 }
impl<T> Entry<T> {
    const WIDTH: Entry<u32> = Entry { tag: 3, value: std::mem::size_of::<T>() as u32, tail: -9 };
}
#[derive(Clone, Copy)]
enum Row { Empty, Pair(u8, i64), Record { val: Entry<u32> } }
static ROWS: [Row; 3] = [
    Row::Empty, Row::Pair(4, -5), Row::Record { val: Entry::<u32>::WIDTH },
];
pub fn rows(x: u32) -> i64 {
    let score = match ROWS[(x % 3) as usize] {
        Row::Empty => 10,
        Row::Pair(a, b) => a as i64 + b,
        Row::Record { val } => val.tag as i64 + val.value as i64 + val.tail as i64,
    };
    score + Entry::<i16>::WIDTH.value as i64
}
const VALUES: [Option<NonZeroU32>; 2] = [None, NonZeroU32::new(7)];
const MIN: [NonZeroU32; 1] = [NonZeroU32::MIN];
pub fn niche(x: u32) -> u32 {
    match VALUES[(x & 1) as usize] { Some(n) => n.get(), None => MIN[0].get() }
}
const WORDS: [(u128, [i16; 2]); 2] = [(u128::MAX, [1, -2]), (2, [3, 4])];
pub fn wide(x: u32) -> u64 {
    let row = WORDS[(x & 1) as usize];
    (row.0 >> 64) as u64 ^ row.1[1] as u64
}
const OUTCOME: Result<(u32,), u8> = Ok((123,));
const SPAN: std::ops::Range<u32> = 4..11;
pub fn stored() -> u32 {
    let ok = match OUTCOME { Ok(x) => x.0, Err(e) => e as u32 };
    ok + SPAN.end - SPAN.start
}
use std::ops::Bound;
const BOUND: Bound<[u8; 2]> = Bound::Included([1, 2]);
pub fn bound() -> u8 { match BOUND { Bound::Included(v) => v[0], _ => 0 } }
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["rows", "niche", "wide", "stored", "bound"])

    def test_constant_scalar_and_enum_slices(self):
        source = self.root / "tables.rs"
        source.write_text("""
#[derive(Clone, Copy)]
#[repr(i16)]
enum Kind { Low = -7, High = 501, Mid = 6 }
impl Kind {
    const TABLE: &'static [Self] = &[Self::High, Self::Low, Self::Mid, Self::High];
}
static WEIGHTS: &[i32] = &[-33, 12, -5];
static EMPTY: &[Kind] = &[];
const TAIL: &[Kind] = Kind::TABLE.split_at(1).1;
pub fn score(x: u32) -> i32 {
    let mut calls = 0;
    let i = { calls += 1; (x % 3) as usize };
    let code = TAIL[i] as i32;
    code * WEIGHTS[i] + Kind::TABLE[i] as i32 + calls + EMPTY.len() as i32
}
#[derive(Clone, Copy)]
enum Unit { Only }
const LARGE: &[Unit] = &[Unit::Only; 100001];
pub fn excessive() -> usize { LARGE.len() }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["score"], items)
        self.assertEqual(report["verified_samples"], 32)
        self.assertEqual(items["excessive"]["todo"], "constant array too large")

    def test_unsupported_aggregate_constants_remain_todo(self):
        source = self.root / "unsupported.rs"
        source.write_text("""
#[derive(Clone, Copy)]
struct Borrow { value: &'static u32 }
const BAD: [Borrow; 2] = [Borrow { value: &9 }; 2];
pub fn borrowed(i: u32) -> u32 { *BAD[(i & 1) as usize].value }
const UNKNOWN: [std::mem::MaybeUninit<u8>; 2] = [std::mem::MaybeUninit::uninit(); 2];
fn unknown() -> [std::mem::MaybeUninit<u8>; 2] { UNKNOWN }
const GIANT: [(); 100001] = [(); 100001];
pub fn giant() -> usize { GIANT.len() }
static mut MUTABLE: [[u8; 2]; 2] = [[1, 2]; 2];
pub fn mutable() -> u8 { unsafe { MUTABLE[0][1] } }
pub fn free(x: i32) -> i32 { x }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertIn("constant type &u32", items["borrowed"]["todo"])
        self.assertIn("MaybeUninit", items["unknown"]["todo"])
        self.assertEqual(items["giant"]["todo"], "constant array too large")
        self.assertIn("mutable static", items["mutable"]["todo"])
        self.assertEqual(report["symbols"], ["free"])
