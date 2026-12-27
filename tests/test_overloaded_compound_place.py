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
'''

FENWICK_SOURCE = r'''
#[path="/home/ubuntu/repos/clones/Rust/src/data_structures/fenwick_tree.rs"]
mod fenwick_tree;
pub use fenwick_tree::FenwickTree;
'''

DINIC_SOURCE = r'''
#[path="/home/ubuntu/repos/clones/Rust/src/graph/dinic_maxflow.rs"]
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
            env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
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
                "BLOOD_CC": "/usr/bin/clang-19",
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
            env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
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
                ["overloaded_index_probe", "nested_field_probe", "plain_field_probe", "nocopy_probe", "string_index_probe"],
            )
            self.assertEqual(report["verified_samples"], 160)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["overloaded_deref_probe"]["todo"], "overloaded compound place")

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
    let mut f = FenwickTree::with_capacity(10);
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
    let mut empty = DinicMaxFlow::new(1, 3, 3);
    empty.add_edge(1, 2, 7i64);
    println!("{}", empty.find_maxflow(100));
}
''',
            )
            self.assertEqual(lines, ["5", "0"])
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
    let empty = baport.dinic__DinicMaxFlow_T__new<i64>(1u64, 3u64, 3u64)
    baport.dinic__DinicMaxFlow_T__add_edge<i64>(mut empty, 1u64, 2u64, 7)
    assert baport.dinic__DinicMaxFlow_T__find_maxflow<i64>(mut empty, 100) == 0
}
''',
            )


if __name__ == "__main__":
    unittest.main()
