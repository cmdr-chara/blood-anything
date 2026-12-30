"""Owned fold adapters preserve the outer and projected iterator dispatch."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_cursor_loan import ITERTOOLS
from test_structural_clone import check_and_native
from test_typed import CLI, ROOT, TOOLCHAIN, installed
from tests.fold_witness import streamed


ORACLE = """
use itertools::Itertools;

fn main() {
    for back in [false, true] {
        for (left, right) in [(0, 0), (1, 0), (0, 1), (1, 1), (2, 1), (3, 3),
                              (4, 1), (1, 5), (4, 4), (7, 2), (12, 0), (0, 12)] {
            let mut stream = [Ok(1..4), Err(7), Ok(4..4), Ok(4..6), Err(8), Ok(6..8)]
                .into_iter().flatten_ok();
            for _ in 0..left { stream.next(); }
            for _ in 0..right { stream.next_back(); }
            let mut calls = 0i64;
            let trace = |acc: i64, item: Result<i32, i32>| {
                calls += 1;
                acc * 37 + calls + i64::from(match item { Ok(n) => n, Err(n) => n + 10 })
            };
            let value = if back { stream.rfold(1, trace) } else { stream.fold(1, trace) };
            println!("{} {left} {right} {value} {calls}", if back { "rfold" } else { "fold" });
        }
    }
}
"""

WITNESS = """
pub struct Rows { data: Vec<std.Result<RangeProbe, i32>> }
impl BaTrait_std_iter_Iterator<std.Result<RangeProbe, i32>> for Rows {
    fn all_G(mut arg0: Self, arg1: (move std.Result<RangeProbe, i32>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn next(mut it: Self) -> Option<std.Result<RangeProbe, i32>> {
        match (try it.data.remove(0)) { .Ok(row) => .Some(row), .Err(_) => .None }
    }
    fn size_hint(it: Self) -> (u64, Option<u64>) { (it.data.len(), Option<u64>.Some(it.data.len())) }
    fn count(move it: Self) -> u64 { it.data.len() }
    fn item_clone(a: std.Result<RangeProbe, i32>) -> std.Result<RangeProbe, i32> { assert false }
    fn item_cmp(a: std.Result<RangeProbe, i32>, b: std.Result<RangeProbe, i32>) -> Ext_std__cmp__Ordering { assert false }
    fn item_eq(a: std.Result<RangeProbe, i32>, b: std.Result<RangeProbe, i32>) -> bool { assert false }
    fn item_ne(a: std.Result<RangeProbe, i32>, b: std.Result<RangeProbe, i32>) -> bool { assert false }
    fn item_lt(a: std.Result<RangeProbe, i32>, b: std.Result<RangeProbe, i32>) -> bool { assert false }
    fn item_collect_Vec_Self_Item_(move it: Self) -> Vec<std.Result<RangeProbe, i32>> { it.data }
    fn last(move it: Self) -> Option<std.Result<RangeProbe, i32>> { assert false }
    fn nth(mut it: Self, move n: u64) -> Option<std.Result<RangeProbe, i32>> { assert false }
}
impl BaTrait_std_iter_DoubleEndedIterator<std.Result<RangeProbe, i32>> for Rows {
    fn next_back(mut it: Self) -> Option<std.Result<RangeProbe, i32>> {
        match (try it.data.pop()) { .Ok(row) => .Some(row), .Err(_) => .None }
    }
    fn nth_back(mut it: Self, move n: u64) -> Option<std.Result<RangeProbe, i32>> { assert false }
}
impl BaTrait_std_iter_DoubleEndedIterator<i32> for RangeProbe {
    fn next_back(mut it: Self) -> Option<i32> {
        if it.at == it.limit { .None } else { it.limit -= 1; .Some(it.limit) }
    }
    fn nth_back(mut it: Self, move n: u64) -> Option<i32> { assert false }
}
fn input_rows() -> Rows {
    let rows: Vec<std.Result<RangeProbe, i32>> = []
    rows.push(std.Result<RangeProbe, i32>.Ok(range_probe(1, 4)))
    rows.push(std.Result<RangeProbe, i32>.Err(7))
    rows.push(std.Result<RangeProbe, i32>.Ok(range_probe(4, 4)))
    rows.push(std.Result<RangeProbe, i32>.Ok(range_probe(4, 6)))
    rows.push(std.Result<RangeProbe, i32>.Err(8))
    rows.push(std.Result<RangeProbe, i32>.Ok(range_probe(6, 8)))
    Rows { data: move rows }
}
"""

FIXTURE = """
pub fn wrap<T: IntoIterator, E, B, F: FnMut(B, Result<T::Item, E>) -> B>(
    x: T, init: B, mut f: F
) -> B {
    x.into_iter().fold(init, |a, v| f(a, Ok(v)))
}
pub fn extra<T: IntoIterator, E, B, F: FnMut(B, Result<T::Item, E>) -> B>(
    x: T, init: B, mut f: F, n: &mut u32
) -> B {
    x.into_iter().fold(init, |a, v| { *n += 1; f(a, Ok(v)) })
}
pub struct Source;
impl Iterator for Source {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn fold<B, F: FnMut(B, u32) -> B>(self, init: B, mut f: F) -> B {
        let x = f(init, 4);
        f(x, 7)
    }
}
pub fn append(x: u32, d: Result<u32, u32>) -> u32 { x * 10 + d.unwrap_or(0) }
pub fn concrete(n: u32) -> u32 { wrap(Source, n, append) }
pub fn digit(x: u32, d: u32) -> u32 { x * 10 + d }
pub fn via<I: Iterator<Item=u32>>(it: I, n: u32) -> u32 { it.fold(n, digit) }
pub fn specialized(n: u32) -> u32 { via(Source, n) }
"""


@unittest.skipUnless(installed(), "requires Blood and rustc")
class FlattenFold(unittest.TestCase):
    def translate(self, root, source):
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, capture_output=True)
        report = json.loads((port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def native(self, root, text, count):
        port = root / "port"
        with (port / "port.blood").open("a") as output:
            output.write("\n" + text)
        native, check = check_and_native(port, root, "port.blood")
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", native.stdout)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_projected_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(FIXTURE)
            main = root / "main.rs"
            main.write_text(FIXTURE + """
fn main() {
    for n in [0, 2, 11, 91] {
        assert_eq!(concrete(n), specialized(n));
        println!("{n} {}", concrete(n));
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(root, source)
            self.assertIsNone(todo["wrap"])
            self.assertIsNone(todo["specialized"])
            self.assertTrue(todo["extra"])
            self.assertIsNone(todo["concrete"])
            tests = ""
            for row in rows:
                n, result = row.split()
                tests += f"""
test "custom reduction from {n}" {{
    assert wrap<u32, Source, Source, u32, u32>(move Source {{}}, move {n}u32,
        {{ (move a: u32, move v: std.Result<u32, u32>) -> u32 => append(a, v) }}) == {result}
    assert via__Source(move Source {{}}, {n}) == {result}
    assert specialized({n}) == {result}
    assert concrete({n}) == {result}
}}
"""
            self.native(root, tests, 4)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_folds(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="flatten_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            todo = self.translate(root, ITERTOOLS / "Cargo.toml")
            prefix = "flatten_ok__FlattenOk_I__T__E__"
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("@derive(Copy)\npub struct RangeProbe")
            tests = fixtures[start:fixtures.index("@derive(Copy)\npub struct CloneProbe", start)] + WITNESS
            for method, witness, trait, step in (
                ("fold", "BaIteratorFold", "BaTrait_std_iter_Iterator", "next"),
                ("rfold", "BaIteratorRFold", "BaTrait_std_iter_DoubleEndedIterator", "next_back"),
            ):
                self.assertIsNone(todo[prefix + method])
                for cursor, item in (("Rows", "std.Result<RangeProbe, i32>"), ("RangeProbe", "i32")):
                    if method == "fold":
                        tests += streamed(cursor, item)
                        continue
                    tests += f"""
impl {witness}<{item}, i64> for {cursor} {{
    fn {method}(move it: Self, move init: i64, f: (move i64, move {item}) -> i64) -> i64 {{
        let acc = init
        while {trait}.{step}(mut it) is .Some(value) {{
            acc = f(move acc, move value)
        }}
        acc
    }}
}}
"""
            types = "Rows, i32, RangeProbe, RangeProbe, i32"
            for row in rows:
                method, left, right, result, calls = row.split()
                tests += f"""
test "flatten {method} after {left} front and {right} back" {{
    let state = flatten_ok<{types}>(move input_rows())
"""
                tests += f"    {prefix}next<{types}>(mut state)\n" * int(left)
                tests += f"    {prefix}next_back<{types}>(mut state)\n" * int(right)
                tests += f"""
    let count = 0i64
    let out = {prefix}{method}<{types}, i64>(move state, move 1i64,
        {{ (move acc: i64, move value: std.Result<i32, i32>) -> i64 => {{
            count += 1
            let digit = match value {{ .Ok(n) => n, .Err(n) => n + 10 }}
            acc * 37 + count + digit.to_i64()
        }} }})
    assert count == {calls} && out == {result}
}}
"""
            self.native(root, tests, 24)
