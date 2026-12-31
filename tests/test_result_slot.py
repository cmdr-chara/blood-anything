"""Exclusive Result writeback survives successive front and back reads."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_cursor_loan import ITERTOOLS
from test_structural_clone import check_and_native
from test_typed import CLI, TOOLCHAIN, installed


FIXTURE = """
#[derive(Debug)]
pub struct Stream<'a, E, I> { pub remaining: I, pub slot: &'a mut Result<(), E> }
pub fn display(s: &Stream<'_,u8,u32>, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    std::fmt::Debug::fmt(s, f)
}
pub fn inspect(s: &Stream<'_,u8,u32>) -> Option<u8> { s.slot.err() }
impl<'a,E,I> Stream<'a,E,I> {
    pub fn apply<T>(&mut self, value: Result<T,E>) -> Option<T> {
        match value {
            Err(err) => { *self.slot = Err(err); None }
            Ok(item) => Some(item),
        }
    }
    pub fn read(&mut self) -> Option<E> where E: Copy { self.slot.err() }
    pub fn replace(&mut self, new: &'a mut Result<(), E>) { self.slot = new; }
    pub fn expose(&mut self) -> &mut Result<(), E> { self.slot }
}
pub fn typed(s:&mut Stream<'_,u8,u32>, v:Result<u8,u8>) -> Option<u8> { s.apply(v) }
pub fn drops(s:&mut Stream<'_,Vec<u8>,u32>, v:Result<u8,Vec<u8>>) -> Option<u8> { s.apply(v) }
pub fn capture(s: &mut Stream<'_,u8,u32>, e: u8) {
    let mut set = || *s.slot = Err(e);
    set()
}
pub fn swap<'a>(a:&mut Stream<'a,u8,u32>, b:&mut Stream<'a,u8,u32>) {
    std::mem::swap(&mut a.slot, &mut b.slot)
}
"""

PROCESSOR = """
pub struct Window<'a,E,I> { pub items: I, pub result: &'a mut Result<(),E> }

pub fn use_once<I,F,E,R>(items: I, f: F) -> Result<R,E>
where F: FnOnce(Window<'_,E,I>) -> R {
    let mut result = Ok(());
    let value = f(Window { items, result: &mut result });
    result.map(|_| value)
}

pub fn forward<I,F,E,R>(items: I, f: F) -> Result<R,E>
where F: FnOnce(Window<'_,E,I>) -> R {
    use_once(items, f)
}

pub fn rebound<I,F,E,R>(items: I, f: F) -> Result<R,E>
where F: FnOnce(Window<'_,E,I>) -> R {
    let mut status = Ok(());
    let p = Window { result: &mut status, items };
    let value = f(p);
    status.map(|_| value)
}

pub fn projected<I,F,E,R>(items: I, f: F) -> Result<R,E>
where F: FnOnce(Window<'_,E,I>) -> R {
    let mut status = (Ok(()), false);
    let value = f(Window { result: &mut status.0, items });
    status.0.map(|_| value)
}

pub struct Dropping<'a,E,I> { pub items: I, pub result: &'a mut Result<(),E> }
impl<E,I> Drop for Dropping<'_,E,I> {
    fn drop(&mut self) { *self.result = Ok(()); }
}

pub fn drops<I,F,E,R>(items: I, f: F) -> Result<R,E>
where F: FnOnce(Dropping<'_,E,I>) -> R {
    let mut status = Ok(());
    let value = f(Dropping { result: &mut status, items });
    status.map(|_| value)
}

pub fn nested<I,E>(items: I) -> Result<i32,E> {
    use_once(items, |_| 42)
}
"""

ORACLE = """
use itertools::{Itertools, process_results};

#[derive(Clone, Copy)]
struct Batch<'a>(&'a [Result<i32,i32>]);
impl std::fmt::Debug for Batch<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0.len(), f)
    }
}
impl Iterator for Batch<'_> {
    type Item = Result<i32,i32>;
    fn next(&mut self) -> Option<Self::Item> {
        let (item, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*item)
    }
}
impl DoubleEndedIterator for Batch<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let (item, rest) = self.0.split_last()?;
        self.0 = rest;
        Some(*item)
    }
}

struct Input<'a>(&'a [Result<i32,i32>]);
impl<'a> IntoIterator for Input<'a> {
    type Item = Result<i32,i32>;
    type IntoIter = Batch<'a>;
    fn into_iter(self) -> Self::IntoIter { Batch(&self.0[1..]) }
}

fn main() {
    let rows = [Ok(1), Err(7), Err(8), Ok(2), Err(9), Ok(3)];
    for n in 1..=rows.len() {
        for stop in [0, 1, 2, 5] {
            for direct in [true, false] {
                let mut calls = 0;
                let mut trace = 0;
                let consume = |mut it: itertools::structs::ProcessResults<'_,Batch<'_>,i32>| {
                    calls += 1;
                    for _ in 0..stop {
                        trace = 10 * trace + it.next().unwrap_or(0);
                    }
                    42 + trace
                };
                let result = if direct {
                    process_results(Input(&rows[..n]), consume)
                } else {
                    Batch(&rows[..n]).process_results(consume)
                };
                let kind = if direct { "direct" } else { "method" };
                println!("once {kind} {n} {stop} {calls} {trace} {}", result.unwrap_or_else(|e| -e));
            }
        }
    }
    for n in 0..=rows.len() {
        for pattern in ["ffffffff", "bbbbbbbb", "fbbffbbf", "bfbfbfbf"] {
            for stop in 1..=pattern.len() {
                let mut last = None;
                let mut description = String::new();
                let result = process_results(Batch(&rows[..n]), |mut it| {
                    for op in pattern.chars().take(stop) {
                        last = if op == 'f' { it.next() } else { it.next_back() };
                    }
                    description = format!("{it:?}");
                });
                println!("{n} {pattern} {stop} {} {} {description}",
                    last.unwrap_or(0), result.err().unwrap_or(0));
            }
        }
    }
    let values = [Ok(1), Ok(2), Err(7), Ok(3), Ok(4), Err(9), Ok(5)];
    for n in [0, 1, 2, 3, 5, 7] {
        for (front, back) in [(0,0), (1,0), (0,2), (3,1)] {
            for reverse in [false, true] {
                let mut out = 0;
                let mut trace = 0;
                let result = process_results(Batch(&values[..n]), |mut it| {
                    for _ in 0..front { it.next(); }
                    for _ in 0..back { it.next_back(); }
                    let step = |a, x| {
                        trace = trace * 10 + x;
                        a * 11 + trace
                    };
                    out = if reverse { it.rfold(2, step) } else { it.fold(2, step) };
                });
                let method = if reverse { "rfold" } else { "fold" };
                println!("{method} {n} {front} {back} {out} {trace} {}", result.err().unwrap_or(0));
            }
        }
    }
}
"""

WITNESS = """
@derive(Copy)
pub struct Batch { lo: u64, hi: u64, folding: bool }
impl BaTrait_std_fmt_Debug for Batch {
    fn debug_text(it: Self) -> str { BaTrait_std_fmt_Debug.debug_text(it.hi - it.lo) }
}

fn at(i: u64, folding: bool) -> std.Result<i32, i32> {
    if folding {
        return match i {
            0 => .Ok(1), 1 => .Ok(2), 2 => .Err(7),
            3 => .Ok(3), 4 => .Ok(4), 5 => .Err(9), _ => .Ok(5)
        }
    }
    match i {
        0 => .Ok(1), 1 => .Err(7), 2 => .Err(8),
        3 => .Ok(2), 4 => .Err(9), _ => .Ok(3)
    }
}

impl BaTrait_std_iter_Iterator<std.Result<i32, i32>> for Batch {
    fn all_G(mut arg0: Self, arg1: (move std.Result<i32, i32>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn next(mut it: Self) -> Option<std.Result<i32, i32>> {
        if it.lo == it.hi { .None } else {
            let i = it.lo
            it.lo += 1
            .Some(at(i, it.folding))
        }
    }
    fn size_hint(it: Self) -> (u64, Option<u64>) { (it.hi - it.lo, Option<u64>.Some(it.hi - it.lo)) }
    fn count(move it: Self) -> u64 { it.hi - it.lo }
    fn item_clone(a: std.Result<i32, i32>) -> std.Result<i32, i32> { a }
    fn item_cmp(a: std.Result<i32, i32>, b: std.Result<i32, i32>) -> Ext_std__cmp__Ordering { assert false }
    fn item_eq(a: std.Result<i32, i32>, b: std.Result<i32, i32>) -> bool { assert false }
    fn item_ne(a: std.Result<i32, i32>, b: std.Result<i32, i32>) -> bool { assert false }
    fn item_lt(a: std.Result<i32, i32>, b: std.Result<i32, i32>) -> bool { assert false }
    fn item_collect_Vec_Self_Item_(move it: Self) -> Vec<std.Result<i32, i32>> { assert false }
    fn last(move it: Self) -> Option<std.Result<i32, i32>> { assert false }
    fn nth(mut it: Self, move n: u64) -> Option<std.Result<i32, i32>> { assert false }
}
impl BaTrait_std_iter_DoubleEndedIterator<std.Result<i32, i32>> for Batch {
    fn next_back(mut it: Self) -> Option<std.Result<i32, i32>> {
        if it.lo == it.hi { .None } else {
            it.hi -= 1
            .Some(at(it.hi, it.folding))
        }
    }
    fn nth_back(mut it: Self, move n: u64) -> Option<std.Result<i32, i32>> { assert false }
}
pub struct Input { n: u64 }
impl BaTrait_Itertools<std.Result<i32, i32>> for Batch {}
fn error_code(status: std.Result<(), i32>) -> i32 {
    match status { .Ok(_) => 0, .Err(e) => e }
}
"""

def into_iter_witness(source, conversion):
    return """
impl BaTrait_std_iter_IntoIterator<std.Result<i32, i32>, Batch> for SOURCE {
    fn into_iter(move source: Self) -> Batch { CONVERT }
    fn into_iter_intersperse(move arg0: Batch, move arg1: std.Result<i32, i32>) -> IntersperseWith<Batch, IntersperseElementSimple<std.Result<i32, i32>>, std.Result<i32, i32>> { assert false }
    fn into_iter_join(mut arg0: Batch, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: Batch) -> Option<std.Result<i32, i32>> { assert false }
    fn into_iter_min(move arg0: Batch) -> Option<std.Result<i32, i32>> { assert false }
    fn into_iter_next(mut arg0: Batch) -> Option<std.Result<i32, i32>> { assert false }
    fn into_iter_rev(move arg0: Batch) -> Ext_std__iter__Rev<Batch> { assert false }
    fn into_iter_sorted(move arg0: Batch) -> Vec<std.Result<i32, i32>> { assert false }
    fn into_iter_sorted_unstable(move arg0: Batch) -> Vec<std.Result<i32, i32>> { assert false }
}
""".replace("SOURCE", source).replace("CONVERT", conversion)


REDUCTIONS = """
#![feature(try_trait_v2)]
pub struct Rows<'a,I,E> { pub data: I, pub out: &'a mut Result<(),E> }
#[derive(Clone, Copy)]
pub struct Plain { pub item: Option<Result<u8,u8>> }
impl Iterator for Plain {
    type Item = Result<u8,u8>;
    fn next(&mut self) -> Option<Self::Item> { self.item.take() }
}
impl DoubleEndedIterator for Plain {
    fn next_back(&mut self) -> Option<Self::Item> { self.item.take() }
}
#[derive(Clone, Copy)]
pub struct Override;
impl Iterator for Override {
    type Item = Result<u8,u8>;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn try_fold<B,F,R>(&mut self, _:B, _:F) -> R
    where F: FnMut(B,Self::Item) -> R, R: std::ops::Try<Output=B> { panic!() }
}
impl DoubleEndedIterator for Override {
    fn next_back(&mut self) -> Option<Self::Item> { None }
    fn try_rfold<B,F,R>(&mut self, _:B, _:F) -> R
    where F: FnMut(B,Self::Item) -> R, R: std::ops::Try<Output=B> { panic!() }
}
"""


def reduction_fixture():
    source = REDUCTIONS
    for method, bound in (("try_fold", "Iterator"), ("try_rfold", "DoubleEndedIterator")):
        for name, params, state in (
            ("generic", f"<I: {bound}<Item=Result<u8,E>>, E>", "I,E"),
            ("concrete", "", "Plain,u8"),
            ("custom", "", "Override,u8"),
            ("drops", f"<I: {bound}<Item=Result<u8,Vec<u8>>>>", "I,Vec<u8>"),
            ("reads", f"<I: {bound}<Item=Result<u8,u8>>>", "I,u8"),
        ):
            extra = "let _ = status.is_err();" if name == "reads" else ""
            source += f"""
pub fn {name}_{method}{params}(mut rows: Rows<'_,{state}>, seed: u32) -> u32 {{
    let status = rows.out;
    rows.data.{method}(seed, |acc, v| match v {{
        Ok(x) => Ok(acc * 10 + x as u32),
        Err(e) => {{ {extra} *status = Err(e); Err(acc) }}
    }}).unwrap_or_else(|a| a)
}}
"""
    return source


@unittest.skipUnless(installed(), "requires Blood and rustc")
class ResultSlotTest(unittest.TestCase):
    def translate(self, root, source):
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
        report = json.loads((port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def native(self, root, text, count):
        port = root / "port"
        with (port / "port.blood").open("a") as output:
            output.write("\n" + text)
        native, check = check_and_native(port, root, "port.blood")
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", native.stdout)

    def test_once_writeback(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(PROCESSOR)
            main = root / "main.rs"
            main.write_text(PROCESSOR + """
fn main() {
    for n in [0i32, 1, 7] {
        let mut calls = 0;
        let result = forward(n, |v| {
            calls += 1;
            if v.items != 0 { *v.result = Err(v.items + 1); }
            v.items + 5
        });
        println!("{n} {calls} {}", result.unwrap_or_else(|e| -e));
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(root, source)
            for name in ("use_once", "forward"):
                self.assertIsNone(todo[name], name)
            for name in ("rebound", "projected", "drops", "nested"):
                self.assertTrue(todo[name], name)
            tests = ""
            for row in rows:
                n, calls, expected = row.split()
                tests += f"""
test "once {n}" {{
    let calls = 0i32
    let out = forward<i32, i32, i32>(move {n}i32,
        {{ (mut v: BaWindowViewMut<i32, i32>) -> i32 => {{
            calls += 1
            if v.items != 0 {{ v.result = .Err(v.items + 1) }}
            v.items + 5
        }} }})
    assert calls == {calls}
    let code = match out {{ .Ok(x) => x, .Err(x) => -x }}
    assert code == {expected}
}}
"""
            self.native(root, tests, len(rows))

    def test_exclusive_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(FIXTURE)
            main = root / "main.rs"
            main.write_text(FIXTURE + """
fn main() {
    for input in [Ok(4), Err(2), Err(9), Ok(8)] {
        let mut slot = Err(6);
        let mut s = Stream { slot: &mut slot, remaining: 5 };
        let value = typed(&mut s, input);
        let description = format!("{s:?}");
        println!("{} {} {} {} {description}", if input.is_ok() {"Ok"} else {"Err"},
            input.unwrap_or_else(|e| e), value.unwrap_or(0), slot.unwrap_err());
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(root, source)
            prefix = "Stream__a__E__I__"
            self.assertIsNone(todo[prefix + "apply"])
            self.assertIsNone(todo["typed"])
            self.assertIsNone(todo["display"])
            self.assertTrue(todo["inspect"])
            for name in ("read", "replace", "expose"):
                self.assertTrue(todo[prefix + name])
            for name in ("capture", "swap", "drops"):
                self.assertTrue(todo[name])
            self.assertIn(prefix + "apply__u8_u32_u8", (root / "port/port.blood").read_text())
            tests = ""
            for row in rows:
                tag, number, value, error, description = row.split(maxsplit=4)
                tests += f"""
test "specialized {tag} {number}" {{
    let state = BaStreamViewMut<u32, u8> {{ remaining: 5, slot: .Err(6) }}
    assert typed(mut state, .{tag}({number})).unwrap_or(0u8) == {value}u8
    assert state.slot is .Err(n) && n == {error}u8
    assert state.remaining == 5u32
    assert display(state) == {json.dumps(description)}
    assert {prefix}fmt_debug<u8, u32>(state) == {json.dumps(description)}
    assert {prefix}fmt_debug__u8_u32(state) == {json.dumps(description)}
}}
"""
            self.native(root, tests, 4)

    def test_reduction_witness(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(reduction_fixture())
            main = root / "main.rs"
            main.write_text(source.read_text() + """
fn main() {
    for item in [Ok(4), Err(8)] {
        let mut out = Err(6);
        let rows = Rows { data: Plain { item: Some(item) }, out: &mut out };
        let value = concrete_try_fold(rows, 5);
        println!("{item:?} {value} {}", out.unwrap_err());
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(root, source)
            tests = ""
            for method in ("try_fold", "try_rfold"):
                for name in ("custom", "reads", "drops"):
                    self.assertTrue(todo[f"{name}_{method}"])
                for name, suffix in (("generic", "<Plain, u8>"), ("concrete", "")):
                    self.assertIsNone(todo[f"{name}_{method}"])
                    for row in rows:
                        item, value, status = row.split()
                        tests += f"""
test "{name} {method} {item}" {{
    let item: std.Result<u8, u8> = .{item}
    let rows = BaRowsViewMut<Plain, u8> {{ data: Plain {{ item: .Some(item) }}, out: .Err(6) }}
    assert {name}_{method}{suffix}(mut rows, 5) == {value}
    assert rows.out is .Err(n) && n == {status}u8
    assert rows.data.item is .None
}}
"""
            self.native(root, tests, 8)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_process_results(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="process_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            todo = self.translate(root, ITERTOOLS / "Cargo.toml")
            prefix = "process_results_impl__ProcessResults_____I__E__"
            for method in ("next", "next_back", "next_body", "fold", "rfold"):
                self.assertIsNone(todo[prefix + method])
            for name in ("process_results", "process_results_2"):
                self.assertIsNone(todo[name], name)
            tests = WITNESS
            tests += into_iter_witness("Input", "Batch { lo: 1, hi: source.n, folding: false }")
            tests += into_iter_witness("Batch", "source")
            for row in rows:
                if row.startswith("once "):
                    _, kind, n, stop, calls, trace, expected = row.split()
                    if kind == "direct":
                        call = "process_results<Batch, Input, i32, i32, i32>"
                        source = f"Input {{ n: {n} }}"
                    else:
                        call = "process_results_2<std.Result<i32, i32>, Batch, i32, i32, i32>"
                        source = f"Batch {{ lo: 0, hi: {n}, folding: false }}"
                    tests += f"""
test "once {kind} {n} {stop}" {{
    let calls = 0i32
    let trace = 0i32
    let out = {call}(move {source},
        {{ (mut s: BaProcessResultsViewMut<Batch, i32>) -> i32 => {{
            calls += 1
            for i in 0u64..{stop}u64 {{
                trace = 10 * trace + {prefix}next<Batch, i32, i32>(mut s).unwrap_or(0)
            }}
            42 + trace
        }} }})
    let code = match out {{ .Ok(x) => x, .Err(x) => -x }}
    assert calls == {calls} && trace == {trace} && code == {expected}
}}
"""
                    continue
                if row.startswith(("fold ", "rfold ")):
                    method, n, front, back, result, trace, error = row.split()
                    tests += f"""
test "process {method} {n} {front} {back}" {{
    let s = BaProcessResultsViewMut<Batch, i32> {{
        iter: Batch {{ lo: 0, hi: {n}, folding: true }}, error: .Ok(())
    }}
"""
                    tests += f"    {prefix}next<Batch, i32, i32>(mut s)\n" * int(front)
                    tests += f"    {prefix}next_back<Batch, i32, i32>(mut s)\n" * int(back)
                    tests += f"""
    let trace = 0i32
    let out = {prefix}{method}<Batch, i32, i32, i32>(mut s, move 2i32,
        {{ (acc: i32, x: i32) -> i32 => {{
            trace = trace * 10 + x
            acc * 11 + trace
        }} }})
    assert out == {result} && trace == {trace}
    assert error_code(s.error) == {error}
}}
"""
                    continue
                n, pattern, stop, expected, error, description = row.split(maxsplit=5)
                if stop == "1":
                    tests += f"""
test "process results {n} {pattern}" {{
    let s = BaProcessResultsViewMut<Batch, i32> {{
        iter: Batch {{ lo: 0, hi: {n}, folding: false }}, error: .Ok(())
    }}
"""
                method = "next" if pattern[int(stop) - 1] == "f" else "next_back"
                tests += f"""    assert {prefix}{method}<Batch, i32, i32>(mut s).unwrap_or(0) == {expected}
    assert error_code(s.error) == {error}
    assert s.iter.hi - s.iter.lo == {max(0, int(n) - int(stop))}u64
    assert process_results_impl__ProcessResults__a__I__E__fmt_debug<Batch, i32>(s) == {json.dumps(description)}
"""
                if int(stop) == len(pattern):
                    tests += "}\n"
            self.native(root, tests, 124)
