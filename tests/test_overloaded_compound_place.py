import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

ORDER_SOURCE = r'''
use std::ops::AddAssign;
#[derive(Clone, Copy)]
pub struct Acc(pub u64);
impl AddAssign<u64> for Acc {
    fn add_assign(&mut self, rhs: u64) { self.0 = self.0 * 10 + rhs; }
}
fn index_effect(order: &mut u64, at: usize) -> usize { *order = *order * 10 + 1; at }
fn rhs_effect(order: &mut u64, value: u64) -> u64 { *order = *order * 10 + 2; value }
fn text_effect(order: &mut u64) -> &'static str { *order = *order * 10 + 2; "x" }
pub fn overloaded_index_probe(n: i32) -> u64 {
    let mut values = [Acc(1), Acc(10)];
    let mut order = 0u64;
    let at = (n.rem_euclid(2)) as usize;
    values[index_effect(&mut order, at)] += rhs_effect(&mut order, (n.rem_euclid(4) + 1) as u64);
    order * 10000 + values[0].0 * 100 + values[1].0
}
pub fn nested_field_probe(n: i32) -> u64 {
    struct Row { flows: Vec<Acc> }
    let mut row = Row { flows: vec![Acc(2), Acc(20)] };
    let at = (n.rem_euclid(2)) as usize;
    row.flows[at] += 3;
    row.flows[at ^ 1] += 4;
    row.flows[0].0 * 100 + row.flows[1].0
}
pub struct PlainRow { pub flow: Acc }
pub fn plain_field_probe(n: i32) -> u64 {
    let mut row = PlainRow { flow: Acc(2) };
    row.flow += (n.rem_euclid(4) + 1) as u64;
    row.flow.0
}
pub struct NoCopy(u64);
impl AddAssign<u64> for NoCopy {
    fn add_assign(&mut self, rhs: u64) { self.0 += rhs; }
}
pub fn nocopy_probe(n: i32) -> u64 {
    let mut values = vec![NoCopy(1), NoCopy(2)];
    values[(n.rem_euclid(2)) as usize] += 3;
    values[0].0 * 10 + values[1].0
}
pub struct DerefRows(Vec<Acc>);
impl std::ops::Deref for DerefRows {
    type Target = Vec<Acc>;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for DerefRows {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}
pub fn overloaded_deref_probe(n: i32) -> u64 {
    let mut rows = DerefRows(vec![Acc(1)]);
    rows[(n.rem_euclid(1)) as usize] += 2;
    rows[0].0
}
pub fn string_index_probe(n: i32) -> u64 {
    let mut values = vec![String::from("a"), String::from("b")];
    let mut order = 0u64;
    let at = (n.rem_euclid(2)) as usize;
    values[index_effect(&mut order, at)] += text_effect(&mut order);
    order * 100 + values[0].len() as u64 * 10 + values[1].len() as u64
}


pub fn assign<T: AddAssign<u64>>(v: &mut [T], at: usize, order: &mut u64) {
    v[index_effect(order, at)] += rhs_effect(order, 4);
}
pub fn caller(n:i32) -> u64 {
    let mut v = [Acc(1), Acc(10)];
    let mut order = 0;
    assign(&mut v, n.rem_euclid(2) as usize, &mut order);
    order * 10000 + v[0].0 * 100 + v[1].0
}
pub fn early(n:i32) -> u64 {
    let mut order=0;
    let mut v = [Acc(1), Acc(10)];
    v[index_effect(&mut order, 1)] += if n < 0 { return order; } else { 3 };
    order + v[1].0
}
'''

FENWICK_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/data_structures/fenwick_tree.rs")) + r''']
mod fenwick_tree;
pub use fenwick_tree::FenwickTree;
'''

DINIC_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/graph/dinic_maxflow.rs")) + r''']
mod dinic;
pub use dinic::DinicMaxFlow;
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OverloadedCompoundPlace(unittest.TestCase):
    def translate(self, source, target, *extra):
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def check_clean(self, port, root, name):
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / name],
            cwd=port,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def oracle(self, root, source, main, args=()):
        oracle = root / "oracle.rs"
        oracle.write_text(source + main)
        binary = root / "oracle-bin"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr)
        run = subprocess.run([binary, *args], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout.splitlines()

    def test_copied_trait_slice_items_in_mutable_zip(self):
        source = r'''
use std::ops::AddAssign;

pub trait Parts: Copy {
    type Item: Copy;
    fn parts(&self) -> &[Self::Item];
    fn checked(&self) -> &[Self::Item];
}
#[derive(Copy, Clone)]
pub struct Pair<T>(pub [T; 2]);
impl<T: Copy> Parts for Pair<T> {
    type Item = T;
    fn parts(&self) -> &[T] { &self.0 }
    fn checked(&self) -> &[T] { assert!(std::mem::size_of::<T>() != 0); &self.0[1..] }
}

fn identity<T: Copy>(val: T) -> T { val }
pub fn accumulate<T: Copy + AddAssign, P: Parts<Item = T>>(dst: &mut [T], src: P) {
    for (out, &val) in dst.iter_mut().zip(src.parts()) {
        *out += identity(val);
    }
}
pub fn apply(a: u32, b: u32) -> u32 {
    let mut dst = [5u32, 10, 15];
    accumulate(&mut dst, Pair([a, b]));
    dst[0] + 10 * dst[1] + 100 * dst[2]
}
pub fn effect<T: Copy, P: Parts<Item = T>>(p: P) -> usize { p.checked().len() }
pub fn mutable<T: Copy, P: Parts<Item = T>>(mut p: P) -> usize { p.parts().len() }

pub trait Cast: Copy {
    fn cast<T: Copy>(val: T) -> Self;
}
pub trait Channel: Copy {
    type Acc: Copy + Cast;
}
pub fn widen<T: Channel>(v: T) -> T::Acc { T::Acc::cast(v) }
pub fn repeat<T: Channel>(v: T::Acc) -> T::Acc { T::Acc::cast(v) }
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(source)
            port = root / "port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["Pair_T__checked"], "size_of of a generic type")
            self.assertIsNone(todos["effect"])
            self.assertIsNone(todos["mutable"])
            self.assertEqual(todos["repeat"], "ambiguous projected operation argument")
            self.assertIsNone(todos["widen"])
            self.assertIsNone(todos["accumulate"])
            self.assertIsNone(todos["apply"])
            self.check_clean(port, root, "check.db")
            self.assertEqual(self.oracle(root, source, r'''
fn main() {
    let src = Pair([3u32, 7]);
    println!("{} {} {}", apply(3, 7), effect(src), mutable(src));
}
'''), ["1678 1 2"])
            self.native(port, "parts_test.blood", r'''namespace baport

impl BaTrait_Parts<u32> for Pair<u32> {
    fn checked(arg0: Self) -> [u32] { arg0.field0[1..2] }
    fn parts(arg0: Self) -> [u32] { Pair_T__parts<u32>(arg0) }
}
impl BaTrait_Channel<u32> for u8 {
    fn acc_cast_Self(move arg0: u8) -> u32 { arg0.to_u32() }
}
test "shared items are copied before compound assignment" {
    assert widen<u32, u8>(move 255u8) == 255u32
    let dst = [5u32, 10u32, 15u32]
    let src = Pair<u32> { field0: [3u32, 7u32] }
    assert effect<u32, Pair<u32>>(move src) == 1
    assert mutable<u32, Pair<u32>>(move src) == 2
    accumulate<u32, Pair<u32>>(mut dst, move src)
    assert dst[0] == 8 && dst[1] == 17 && dst[2] == 15
    let short = [1u32]
    accumulate<u32, Pair<u32>>(mut short, move src)
    assert short[0] == 4
    accumulate__u32_Pair_u32_(mut dst, src)
    assert dst[0] == 11 && dst[1] == 24 && dst[2] == 15
    assert apply(3, 7) == 1678
}
''')

    def test_receiver_order_nested_fields_noncopy_and_deref_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(ORDER_SOURCE)
            port = root / "order-port"
            self.translate(fixture, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                report["verified_symbols"],
                ["overloaded_index_probe", "nested_field_probe", "plain_field_probe", "nocopy_probe", "string_index_probe", "caller", "early"],
            )
            self.assertEqual(report["verified_samples"], 224)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["overloaded_deref_probe"]["todo"], "overloaded compound place")
            self.native(port, "order_test.blood", r'''namespace baport

impl BaTrait_std_ops_AddAssign for Acc {
    fn add_assign_u64(mut value: Acc, move rhs: u64) { Acc_add_assign(mut value, rhs) }
}
test "indexed generic, specialization and caller" {
    let first = [Acc { field0: 1 }, Acc { field0: 10 }]
    let order = 0u64
    assign<Acc>(mut first, 1, mut order)
    assert order == 12 && first[0].field0 == 1 && first[1].field0 == 104
    let second = [Acc { field0: 1 }, Acc { field0: 10 }]
    order = 0
    assign__Acc(mut second, 1, mut order)
    assert order == 12 && second[0].field0 == 1 && second[1].field0 == 104
    assert caller(1) == 120204
}
''')

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
    def test_real_fenwick_oracle_and_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(FENWICK_SOURCE)
            port = root / "fenwick-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["fenwick_tree::FenwickTree::<T>::update"]["todo"])
            self.assertIsNone(functions["fenwick_tree::FenwickTree::<T>::set"]["todo"])
            self.check_clean(port, root, "fenwick-check.db")
            lines = self.oracle(
                root,
                FENWICK_SOURCE,
                r'''
fn main() {
    let mut f = FenwickTree::<i64>::with_capacity(10);
    for (i, v) in [(0, 5), (1, 3), (2, -2), (3, 6), (4, -4), (5, 7)] {
        f.update(i, v).unwrap();
    }
    f.set(3, 10).unwrap();
    println!("{}", f.point_query(3).unwrap());
    println!("{}", f.prefix_query(2).unwrap());
    println!("{}", f.range_query(1, 3).unwrap());
    println!("{}", f.update(10, 11).is_err());
}
''',
            )
            self.assertEqual(lines, ["10", "6", "11", "true"])
            self.native(
                port,
                "fenwick_direct_test.blood",
                '''impl baport.BaTrait_std_default_Default for i64 {
    fn default() -> i64 { 0 }
}
test "direct generic Fenwick update and set" {
    let fw = baport.fenwick_tree__FenwickTree_T__with_capacity<i64>(10u64)
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 0u64, 5)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 1u64, 3)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 2u64, -2)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 3u64, 6)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 4u64, -4)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 5u64, 7)).is_ok()
    assert (try baport.fenwick_tree__FenwickTree_T__set<i64>(mut fw, 3u64, 10)).is_ok()
    let q3 = (try baport.fenwick_tree__FenwickTree_T__point_query<i64>(fw, 3u64))
    assert match q3 { .Ok(v) => v == 10, .Err(_) => false }
    let p2 = (try baport.fenwick_tree__FenwickTree_T__prefix_query<i64>(fw, 2u64))
    assert match p2 { .Ok(v) => v == 6, .Err(_) => false }
    let r = (try baport.fenwick_tree__FenwickTree_T__range_query<i64>(fw, 1u64, 3u64))
    assert match r { .Ok(v) => v == 11, .Err(_) => false }
    assert (try baport.fenwick_tree__FenwickTree_T__update<i64>(mut fw, 10u64, 11)).is_err()
}
''',
            )

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
    def test_real_dinic_oracle_and_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(DINIC_SOURCE)
            port = root / "dinic-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["dinic::DinicMaxFlow::<T>::dfs"]["todo"])
            self.assertIsNone(functions["dinic::DinicMaxFlow::<T>::find_maxflow"]["todo"])
            self.assertIsNone(functions["dinic::DinicMaxFlow::<T>::get_flow_edges"]["todo"])
            self.check_clean(port, root, "dinic-check.db")
            lines = self.oracle(
                root,
                DINIC_SOURCE,
                r'''
fn main() {
    let mut flow = DinicMaxFlow::new(1, 4, 4);
    flow.add_edge(1, 2, 3i64);
    flow.add_edge(1, 3, 2);
    flow.add_edge(2, 3, 1);
    flow.add_edge(2, 4, 2);
    flow.add_edge(3, 4, 4);
    println!("{}", flow.find_maxflow(100));
    for edge in flow.get_flow_edges(100) {
        println!("{} {} {}", edge.source, edge.sink, edge.flow);
    }
    let mut empty = DinicMaxFlow::new(1, 3, 3);
    empty.add_edge(1, 2, 7i64);
    println!("{}", empty.find_maxflow(100));
}
''',
            )
            self.assertEqual(lines, ["5", "1 2 3", "1 3 2", "2 3 1", "2 4 2", "3 4 3", "0"])
            self.native(
                port,
                "dinic_direct_test.blood",
                '''impl baport.BaTrait_std_default_Default for i64 {
    fn default() -> i64 { 0 }
}
test "direct generic Dinic maxflow" {
    let flow = baport.dinic__DinicMaxFlow_T__new<i64>(1u64, 4u64, 4u64)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut flow, 1u64, 2u64, 3)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut flow, 1u64, 3u64, 2)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut flow, 2u64, 3u64, 1)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut flow, 2u64, 4u64, 2)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut flow, 3u64, 4u64, 4)
    assert baport.dinic__DinicMaxFlow_T__find_maxflow<i64>(mut flow, 100) == 5
    let edges = baport.dinic__DinicMaxFlow_T__get_flow_edges<i64>(mut flow, 100)
    assert edges.len() == 5
    assert edges[0].source == 1 && edges[0].sink == 2 && edges[0].flow == 3
    assert edges[1].source == 1 && edges[1].sink == 3 && edges[1].flow == 2
    assert edges[2].source == 2 && edges[2].sink == 3 && edges[2].flow == 1
    assert edges[3].source == 2 && edges[3].sink == 4 && edges[3].flow == 2
    assert edges[4].source == 3 && edges[4].sink == 4 && edges[4].flow == 3
    let empty = baport.dinic__DinicMaxFlow_T__new<i64>(1u64, 3u64, 3u64)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut empty, 1u64, 2u64, 7)
    assert baport.dinic__DinicMaxFlow_T__find_maxflow<i64>(mut empty, 100) == 0
}
''',
            )


if __name__ == "__main__":
    unittest.main()
