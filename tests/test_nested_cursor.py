import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))


def constructors():
    # Keep the actual constructors and layouts, omitting unrelated formatting,
    # cloning and reduction implementations that would expand the host traits.
    product = (ITERTOOLS / "src/adaptors/multi_product.rs").read_text()
    merge = (ITERTOOLS / "src/kmerge_impl.rs").read_text()
    heap = (ITERTOOLS / "src/heap.rs").read_text()
    return (
        "use Option::{self as State, Some as ProductInProgress};\n"
        "use Option::{self as CurrentItems, None as NotYetPopulated};\n"
        + product[product.index("pub struct MultiProduct<"):product.index("impl<I> std::fmt::Debug")]
        + product[product.index("pub fn multi_cartesian_product"):product.index("impl<I> Iterator")]
        + "mod heap {\n" + heap + "}\nuse heap::heapify;\n"
        + merge[merge.index("struct HeadTail<"):merge.index("    /// Get the next")] + "}\n"
        + merge[merge.index("pub type KMerge<"):merge.index("impl<I, F> fmt::Debug")]
        + merge[merge.index("pub fn kmerge_by<"):merge.index("impl<I, F> Clone")]
    )


NEGATIVE = """
pub trait Other {
    type Item;
    type IntoIter;
}
pub fn unrelated<H: Iterator>(_: H, x: <H::Item as Other>::IntoIter)
    -> <H::Item as Other>::IntoIter where H::Item: Other { x }
pub fn constrained<H: Iterator>(_: H, x: <H::Item as IntoIterator>::IntoIter)
    -> <H::Item as IntoIterator>::IntoIter where H::Item: IntoIterator<Item=i32> { x }
"""

ORACLE = """
struct Row(i32);
struct Count { at: i32, end: i32, clones: i32 }
impl IntoIterator for Row {
    type IntoIter = Count;
    type Item = i32;
    fn into_iter(self) -> Count {
        let start = 10 - self.0;
        Count { at: start, end: start + self.0 % 3, clones: 0 }
    }
}
impl Iterator for Count {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.at >= self.end { return None }
        self.at += 1;
        Some(self.at - 1)
    }
}
impl Clone for Count {
    fn clone(&self) -> Self {
        Self { at: self.at, end: self.end, clones: self.clones + 1 }
    }
}
struct Compare { calls: i32 }
impl KMergePredicate<i32> for Compare {
    fn kmerge_pred(&mut self, a: &i32, b: &i32) -> bool {
        self.calls += 1;
        a < b
    }
}
fn main() {
    for n in 0..8 {
        let p = multi_cartesian_product((0..n).map(Row)).0.unwrap();
        println!("{}", p.iters.len());
        for v in p.iters {
            println!("{} {} {} {}", v.iter.at, v.iter_orig.at, v.iter.clones, v.iter_orig.clones);
        }
        let m = kmerge_by((0..n).map(Row), Compare { calls: 0 });
        println!("{} {}", m.heap.len(), m.less_than.calls);
        for v in m.heap {
            println!("{} {} {}", v.head, v.tail.at, v.tail.end);
        }
    }
}
"""

WITNESSES = """namespace baport

struct Row { n: i32 }
struct Rows { at: i32, end: i32 }
struct Count { at: i32, end: i32, clones: i32 }

impl BaTrait_std_iter_Iterator<Row> for Rows {
    fn size_hint(arg0: Self) -> (u64, Option<u64>) { (0, .None) }
    fn next(mut arg0: Self) -> Option<Row> {
        if arg0.at >= arg0.end { return .None }
        arg0.at += 1
        .Some(Row { n: arg0.at - 1 })
    }
}
impl BaTrait_std_iter_IntoIterator<i32, Count> for Row {
    fn into_iter_next(mut arg0: Count) -> Option<i32> {
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn into_iter(move arg0: Self) -> Count {
        let start = 10 - arg0.n
        Count { at: start, end: start + arg0.n % 3, clones: 0 }
    }
}
impl BaTrait_std_iter_Iterator<i32> for Count {
    fn size_hint(arg0: Self) -> (u64, Option<u64>) { (0, .None) }
    fn next(mut arg0: Self) -> Option<i32> {
        if arg0.at >= arg0.end { return .None }
        arg0.at += 1
        .Some(arg0.at - 1)
    }
}
impl BaTrait_std_iter_IntoIterator<Row, Rows> for Rows {
    fn into_iter(move arg0: Self) -> Rows { arg0 }
    fn into_iter_next(mut arg0: Rows) -> Option<Row> {
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
}
@derive(Copy)
struct Compare { calls: i32 }
impl BaTrait_KMergePredicate<i32> for Compare {
    fn kmerge_pred_T(mut arg0: Self, arg1: i32, arg2: i32) -> bool {
        arg0.calls += 1
        arg1 < arg2
    }
}
impl BaTrait_std_clone_Clone for Count {
    fn clone_op(arg0: Self) -> Self {
        Count { at: arg0.at, end: arg0.end, clones: arg0.clones + 1 }
    }
}
"""


@unittest.skipUnless(installed() and (ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
class NestedCursor(unittest.TestCase):
    def test_real_constructors(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = constructors()
            (root / "oracle.rs").write_text(source + ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rows = iter(subprocess.check_output([root / "oracle"], text=True).splitlines())
            (root / "input.rs").write_text(source + NEGATIVE)
            port = root / "port"
            translation = subprocess.run([*CLI, root / "input.rs", port], capture_output=True, text=True)
            self.assertEqual(translation.returncode, 0, translation.stdout + translation.stderr)
            items = {f["name"]: f["todo"] for f in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertTrue(items["unrelated"])
            self.assertTrue(items["constrained"])
            self.assertIsNone(items["multi_cartesian_product"], items)
            self.assertIsNone(items["kmerge_by"], items)
            checks = [WITNESSES, 'test "nested cursor construction" {']
            for n in range(8):
                call = f"multi_cartesian_product<Row, Rows, Count, i32>(Rows {{ at: 0, end: {n} }})"
                checks.append(f"    match move {call}.field0 {{ .None => {{ assert false }}, .Some(p) => {{")
                size = int(next(rows))
                checks.append(f"        assert p.iters.len() == {size}")
                for i in range(size):
                    at, orig, clones, old = next(rows).split()
                    item = f"p.iters[{i}]"
                    checks.append(f"        assert {item}.iter.at == {at} && {item}.iter_orig.at == {orig}")
                    checks.append(f"        assert {item}.iter.clones == {clones} && {item}.iter_orig.clones == {old}")
                checks.append("    } }")
                size, calls = next(rows).split()
                merge = f"heap{n}"
                args = f"Rows {{ at: 0, end: {n} }}, Compare {{ calls: 0 }}"
                checks.append(f"    let {merge} = kmerge_by<Row, Rows, Rows, Compare, Count, i32>({args})")
                checks.append(f"    assert {merge}.heap.len() == {size} && {merge}.less_than.calls == {calls}")
                for i in range(int(size)):
                    head, at, end = next(rows).split()
                    item = f"{merge}.heap[{i}]"
                    checks.append(f"    assert {item}.head == {head} && {item}.tail.at == {at} && {item}.tail.end == {end}")
            checks.append("}")
            test = port / "cursor_test.blood"
            test.write_text("\n".join(checks) + "\n")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", test],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("passed=1", run.stdout + run.stderr)
