"""Preserve the order and arguments of stateful slice comparisons."""

from pathlib import Path
import tempfile
import unittest

from fold_witness import streamed
from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_typed import installed
from witness_stubs import complete


ORACLE = r"""
use itertools::Itertools;
fn main() {
    for data in [
        vec![], vec![7], vec![7, 3, 5, 6, 8, 2, 0],
        vec![9, 6, 3, 0, 3], (0..15).collect(), (0..16).rev().collect(),
    ] {
        let start = || std::iter::once(99u64).chain(data.iter().copied()).skip(1);
        let mut calls = Vec::new();
        macro_rules! probe {
            ($name:ident, $($arg:expr),*) => {{
                calls.clear();
                let result = start().$name($($arg),*).collect::<Vec<_>>();
                println!("{}|{data:?}|{result:?}|{calls:?}", stringify!($name));
            }};
        }
        macro_rules! compare {
            () => { |x: &u64, y: &u64| {
                calls.push(*x);
                calls.push(*y);
                (x % 3).cmp(&(y % 3))
            } };
        }
        macro_rules! key {
            () => { |x: &u64| { calls.push(*x); x % 3 } };
        }
        probe!(sorted_by, compare!());
        probe!(sorted_unstable_by, compare!());
        probe!(sorted_by_key, key!());
        probe!(sorted_unstable_by_key, key!());
        probe!(sorted_by_cached_key, key!());
        for k in [0, 1, 2, 3, 5, 7, 17] {
            println!("limit {k}");
            probe!(k_smallest_relaxed, k);
            probe!(k_largest_relaxed, k);
            probe!(k_smallest_relaxed_by, k, compare!());
            probe!(k_largest_relaxed_by, k, compare!());
            probe!(k_smallest_relaxed_by_key, k, key!());
            probe!(k_largest_relaxed_by_key, k, key!());
        }
    }
}
"""


def compare(name):
    key = name.endswith("_key")
    args = "u64, OrderFeed" + (", u64" if key else "")
    params = ["move OrderFeed { data: move input, at: 1 }"]
    if name.startswith("k_"):
        params.append("k")
    if name.endswith("_by"):
        params.append("""{ (a: u64, b: u64) -> Ext_std__cmp__Ordering => {
        calls.push(a)
        calls.push(b)
        orderCmp(a % 3, b % 3)
    } }""")
    elif key:
        params.append("{ (a: u64) -> u64 => { calls.push(a)\n a % 3 } }")
    return f"""
fn check_{name}(move input: Vec<u64>, k: u64, result: [u64], trace: [u64]) {{
    let calls: Vec<u64> = []
    let actual = {name}<{args}>({", ".join(params)})
    assert actual == result
    assert calls == trace
}}
"""


@unittest.skipUnless(installed(), "requires Blood and rustc")
class IteratorSliceOrder(unittest.TestCase):
    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_pinned_sorts_and_relaxed_selection(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            methods = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(methods["k_smallest::k_smallest_relaxed_general"])
            fixture = Path(__file__).with_name("slice_order.blood").read_text()
            fixture = complete((out / "port.blood").read_text(), fixture)
            fixture += streamed("OrderFeed", "u64")
            probes = {}
            cases = []
            k = 0
            for line in itertools_oracle(root, ORACLE):
                if line.startswith("limit "):
                    k = int(line.split()[1])
                    continue
                name, data, result, trace = line.split("|")
                self.assertIsNone(methods["Itertools::" + name], name)
                probes[name] = compare(name)
                values = "[99]" if data == "[]" else "[99, " + data[1:]
                cases.append(f'test "{name} {len(cases)}" {{ check_{name}({values}, {k}, {result}, {trace}) }}')
            self.assertEqual(len(probes), 11)
            self.assertEqual(len(cases), 282)
            native(self, out, fixture + "".join(probes.values()) + "\n".join(cases), len(cases))

    def test_consumed_partition_and_custom_dispatch_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
use std::cmp::Ordering;

pub fn select<I: Iterator, F: FnMut(&I::Item, &I::Item) -> Ordering>(
    it: I, index: usize, cmp: F
) -> Vec<I::Item> {
    let mut v = Vec::from_iter(it);
    v.select_nth_unstable_by(index, cmp);
    v
}
pub fn borrow<I: Iterator, F: FnMut(&I::Item, &I::Item) -> Ordering>(
    it: I, index: usize, cmp: F
) -> usize {
    let mut v = Vec::from_iter(it);
    let (left, _, _) = v.select_nth_unstable_by(index, cmp);
    left.len()
}
pub trait NotSlice<T> {
    fn sort_by<F: FnMut(&T, &T) -> Ordering>(&mut self, f: F);
}
impl<T> NotSlice<T> for Vec<T> {
    fn sort_by<F: FnMut(&T, &T) -> Ordering>(&mut self, _: F) { self.clear(); }
}
pub fn custom<I: Iterator, F: FnMut(&I::Item, &I::Item) -> Ordering>(it: I, cmp: F) -> Vec<I::Item> {
    let mut v = Vec::from_iter(it);
    v.sort_by(cmp);
    v
}
""")
            out = root / "port"
            report = translate(source, out)
            methods = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(methods["select"])
            self.assertTrue(methods["borrow"])
            text = (out / "port.blood").read_text()
            self.assertIn("BaSelectNthUnstableBy.apply<I>", text)
            self.assertNotIn("BaSortBy.apply", text)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_capacity_requires_a_full_prefix_and_matching_refills(self):
        original = (ITERTOOLS / "src/k_smallest.rs").read_text()
        name = "k_smallest_relaxed_general"
        start = original.index("fn " + name)
        body = original[start:original.index("\n}", start) + 2]
        variants = [
            ("valid", "2 * k", "2 * k"),
            ("larger", "buf.len() == 2 * k", "buf.len() == 3 * k"),
            ("shorter", "take(2 * k)", "take(k)"),
            ("no_trim", "buf.truncate(k)", "buf.truncate(2 * k)"),
            ("extra", "buf.push(val)", "buf.clear(); buf.push(val)"),
            ("observed", "buf.capacity()", "buf.capacity() + 1"),
        ]
        code = "use std::cmp::Ordering;\n"
        for label, old, new in variants:
            self.assertIn(old, body)
            code += "pub " + body.replace(name, label).replace(old, new) + "\n"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(code)
            report = translate(source, root / "port")
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["valid"])
            for label, _, _ in variants[1:]:
                self.assertIn("capacity", items[label] or "", label)
