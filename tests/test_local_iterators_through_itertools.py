"""Local iterators call the pinned Itertools methods without hand-written witnesses.

One iterator overrides fold: it walks backwards and skips the value 9, so a
next loop in place of that fold gives a different answer.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, TOOLCHAIN

CHECKOUT = os.environ.get("BA_ITERTOOLS_CHECKOUT")
ITERTOOLS = Path(CHECKOUT) if CHECKOUT else None

PROBE = r'''//! probe
use crate::{Either, Itertools};
/// r
pub struct Rev { pub items: Vec<u64>, pub at: usize }
impl Iterator for Rev {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, init: B, mut f: F) -> B {
        let mut acc = init;
        let mut i = self.items.len();
        while i > self.at { i -= 1; if self.items[i] != 9 { acc = f(acc, self.items[i]); } }
        acc
    }
}
/// f
pub struct Fwd { pub items: Vec<u64>, pub at: usize }
impl Iterator for Fwd {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
}
fn generic_count<I: Iterator>(it: I) -> usize { it.count() }
fn generic_last<I: Iterator>(it: I) -> Option<I::Item> { it.last() }
fn generic_nth<I: Iterator>(mut it: I, n: usize) -> (Option<I::Item>, Option<I::Item>) { let a = it.nth(n); (a, it.next()) }
/// d
pub fn rev_max(items: Vec<u64>) -> Option<usize> { Rev { items, at: 0 }.position_max() }
/// d
pub fn rev_min(items: Vec<u64>) -> Option<usize> { Rev { items, at: 0 }.position_min() }
/// d
pub fn rev_max_by(items: Vec<u64>) -> Option<usize> { Rev { items, at: 0 }.position_max_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn rev_min_by(items: Vec<u64>) -> Option<usize> { Rev { items, at: 0 }.position_min_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn rev_count(items: Vec<u64>) -> usize { generic_count(Rev { items, at: 0 }) }
/// d
pub fn rev_last(items: Vec<u64>) -> Option<u64> { generic_last(Rev { items, at: 0 }) }
/// d
pub fn rev_nth(items: Vec<u64>, n: usize) -> (Option<u64>, Option<u64>) { generic_nth(Rev { items, at: 0 }, n) }
/// d
pub fn fwd_max(items: Vec<u64>) -> Option<usize> { Fwd { items, at: 0 }.position_max() }
/// d
pub fn fwd_min(items: Vec<u64>) -> Option<usize> { Fwd { items, at: 0 }.position_min() }
/// d
pub fn fwd_max_by(items: Vec<u64>) -> Option<usize> { Fwd { items, at: 0 }.position_max_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn fwd_min_by(items: Vec<u64>) -> Option<usize> { Fwd { items, at: 0 }.position_min_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn fwd_count(items: Vec<u64>) -> usize { generic_count(Fwd { items, at: 0 }) }
/// d
pub fn fwd_last(items: Vec<u64>) -> Option<u64> { generic_last(Fwd { items, at: 0 }) }
/// d
pub fn fwd_nth(items: Vec<u64>, n: usize) -> (Option<u64>, Option<u64>) { generic_nth(Fwd { items, at: 0 }, n) }
/// d
pub fn rev_min_set(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.min_set() }
/// d
pub fn rev_min_set_by(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.min_set_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn rev_min_set_by_key(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.min_set_by_key(|a| a % 5) }
/// d
pub fn rev_max_set(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.max_set() }
/// d
pub fn rev_max_set_by(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.max_set_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn rev_max_set_by_key(items: Vec<u64>) -> Vec<u64> { Rev { items, at: 0 }.max_set_by_key(|a| a % 5) }
/// d
pub fn rev_partition_map(items: Vec<u64>) -> (Vec<u64>, Vec<u64>) { Rev { items, at: 0 }.partition_map(|a| if a % 2 == 0 { Either::Left(a + 100) } else { Either::Right(a) }) }
/// d
pub fn fwd_min_set(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.min_set() }
/// d
pub fn fwd_min_set_by(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.min_set_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn fwd_min_set_by_key(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.min_set_by_key(|a| a % 5) }
/// d
pub fn fwd_max_set(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.max_set() }
/// d
pub fn fwd_max_set_by(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.max_set_by(|a, b| (a % 5).cmp(&(b % 5))) }
/// d
pub fn fwd_max_set_by_key(items: Vec<u64>) -> Vec<u64> { Fwd { items, at: 0 }.max_set_by_key(|a| a % 5) }
/// d
pub fn fwd_partition_map(items: Vec<u64>) -> (Vec<u64>, Vec<u64>) { Fwd { items, at: 0 }.partition_map(|a| if a % 2 == 0 { Either::Left(a + 100) } else { Either::Right(a) }) }
'''

SEARCH = r'''//! probe
use crate::Itertools;
/// r
pub struct Rev { pub items: Vec<u64>, pub at: usize }
impl Iterator for Rev {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, init: B, mut f: F) -> B {
        let mut acc = init;
        let mut i = self.items.len();
        while i > self.at { i -= 1; let v = self.items[i]; if v != 9 { acc = f(acc, v); } }
        acc
    }
}
/// r
pub struct Fwd { pub items: Vec<u64>, pub at: usize }
impl Iterator for Fwd {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
}
/// r
pub struct OwnAll { pub items: Vec<u64>, pub at: usize }
impl Iterator for OwnAll {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
    fn all<F: FnMut(u64) -> bool>(&mut self, _f: F) -> bool { false }
}
/// r
pub struct OwnEach { pub items: Vec<u64>, pub at: usize }
impl Iterator for OwnEach {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(v) } else { None }
    }
    fn for_each<F: FnMut(u64)>(self, mut f: F) { f(77) }
}
/// c
#[derive(Clone, Copy)]
pub struct Counter { pub at: u64, pub end: u64, pub width: u64 }
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.at < self.end { self.at += 1; Some((self.at - 1) / self.width) } else { None }
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, init: B, mut f: F) -> B { f(init, 500) }
}
fn counter(items: &[u64]) -> Counter {
    Counter { at: 0, end: items.len() as u64, width: if items.len() > 2 { items[0] + 1 } else { 1 } }
}
/// d
pub fn copy_all_equal(items: Vec<u64>) -> bool { counter(&items).all_equal() }
/// d
pub fn copy_all_equal_value(items: Vec<u64>) -> (u64, u64, u64) {
    match counter(&items).all_equal_value() { Ok(v) => (2, v, v), Err(e) => match e.0 { Some([a, b]) => (1, a, b), None => (0, 0, 0) } }
}
/// d
pub fn rev_find_or_last(items: Vec<u64>) -> Option<u64> { Rev { items, at: 0 }.find_or_last(|a| a % 5 == 1) }
/// d
pub fn rev_find_or_first(items: Vec<u64>) -> Option<u64> { Rev { items, at: 0 }.find_or_first(|a| a % 5 == 1) }
/// d
pub fn rev_join(items: Vec<u64>) -> String { Rev { items, at: 0 }.join(", ") }
/// d
pub fn fwd_find_or_last(items: Vec<u64>) -> Option<u64> { Fwd { items, at: 0 }.find_or_last(|a| a % 5 == 1) }
/// d
pub fn fwd_find_or_first(items: Vec<u64>) -> Option<u64> { Fwd { items, at: 0 }.find_or_first(|a| a % 5 == 1) }
/// d
pub fn fwd_join(items: Vec<u64>) -> String { Fwd { items, at: 0 }.join(", ") }
/// d
pub fn all_find_or_last(items: Vec<u64>) -> Option<u64> { OwnAll { items, at: 0 }.find_or_last(|a| a % 5 == 1) }
/// d
pub fn all_find_or_first(items: Vec<u64>) -> Option<u64> { OwnAll { items, at: 0 }.find_or_first(|a| a % 5 == 1) }
/// d
pub fn all_join(items: Vec<u64>) -> String { OwnAll { items, at: 0 }.join(", ") }
/// d
pub fn each_find_or_last(items: Vec<u64>) -> Option<u64> { OwnEach { items, at: 0 }.find_or_last(|a| a % 5 == 1) }
/// d
pub fn each_find_or_first(items: Vec<u64>) -> Option<u64> { OwnEach { items, at: 0 }.find_or_first(|a| a % 5 == 1) }
/// d
pub fn each_join(items: Vec<u64>) -> String { OwnEach { items, at: 0 }.join(", ") }
'''

RESULTS = r'''//! probe
use crate::Itertools;
/// r
pub struct RevRes { pub items: Vec<u64>, pub at: usize }
impl Iterator for RevRes {
    type Item = Result<u64, u64>;
    fn next(&mut self) -> Option<Result<u64, u64>> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(if v % 2 == 0 { Ok(v) } else { Err(v + 100) }) } else { None }
    }
    fn fold<B, F: FnMut(B, Result<u64, u64>) -> B>(self, init: B, mut f: F) -> B {
        let mut acc = init;
        let mut i = self.items.len();
        while i > self.at { i -= 1; let v = self.items[i]; if v != 9 { acc = f(acc, if v % 2 == 0 { Ok(v) } else { Err(v + 100) }); } }
        acc
    }
}
/// r
pub struct FwdRes { pub items: Vec<u64>, pub at: usize }
impl Iterator for FwdRes {
    type Item = Result<u64, u64>;
    fn next(&mut self) -> Option<Result<u64, u64>> {
        if self.at < self.items.len() { let v = self.items[self.at]; self.at += 1; Some(if v % 2 == 0 { Ok(v) } else { Err(v + 100) }) } else { None }
    }
}
/// d
pub fn rev_partition_result(items: Vec<u64>) -> (Vec<u64>, Vec<u64>) { RevRes { items, at: 0 }.partition_result() }
/// d
pub fn fwd_partition_result(items: Vec<u64>) -> (Vec<u64>, Vec<u64>) { FwdRes { items, at: 0 }.partition_result() }
'''

SMALLEST = PROBE[:PROBE.index("fn generic_count")].replace("use crate::{Either, Itertools};", "use crate::Itertools;") + "".join(
    f"/// d\npub fn {kind.lower()}_{name}(items: Vec<u64>, k: usize) -> Vec<u64> "
    f"{{ {kind} {{ items, at: 0 }}.{name}(k, |a, b| (a % 5).cmp(&(b % 5))).collect() }}\n"
    for kind in ("Rev", "Fwd") for name in ("k_smallest_by", "k_largest_by")
) + "".join(
    f"/// d\npub fn {kind.lower()}_{name}(items: Vec<u64>, k: usize) -> Vec<u64> "
    f"{{ {kind} {{ items, at: 0 }}.{name}(k, |a| a % 5).collect() }}\n"
    for kind in ("Rev", "Fwd") for name in ("k_smallest_by_key", "k_largest_by_key")
) + "".join(
    f"/// d\npub fn {kind.lower()}_k_largest(items: Vec<u64>, k: usize) -> Vec<u64> "
    f"{{ {kind} {{ items, at: 0 }}.k_largest(k).collect() }}\n"
    for kind in ("Rev", "Fwd")
)

CASES = [[], [4], [9], [3, 1, 2], [9, 7, 9], [7, 7, 7], [9, 5, 10, 0, 5], [8, 6, 9, 1, 6, 8]]
SCALARS = ["max", "min", "max_by", "min_by", "count", "last"]
LISTS = ["min_set", "min_set_by", "min_set_by_key", "max_set", "max_set_by", "max_set_by_key", "partition_map"]


def installed():
    return ITERTOOLS is not None and ITERTOOLS.exists() and shutil.which("rustup") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned itertools checkout")
class LocalIteratorsThroughItertools(unittest.TestCase):
    def compare(self, probe, functions, minimum=10):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "itertools"
            shutil.copytree(ITERTOOLS, crate, ignore=shutil.ignore_patterns("target", ".git"))
            (crate / "src/local_probe.rs").write_text(probe)
            with (crate / "src/lib.rs").open("a") as library:
                library.write("pub mod local_probe;\n")
            app = root / "oracle"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "oracle"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                '[dependencies]\nitertools = { path = "../itertools" }\n'
            )
            main, checks = [], []
            for case in CASES:
                rust = "vec!" + str(case)
                blood = "[" + ", ".join(map(str, case)) + "]"
                for name, extra, shape in functions:
                    main.append(f'    println!("{{:?}}", {name}({rust}{extra}));')
                    checks.append((f"{name}(move ({blood}: Vec<u64>){extra})", shape))
            (app / "src/main.rs").write_text(
                "use itertools::local_probe::*;\nfn main() {\n" + "\n".join(main) + "\n}\n"
            )
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=app, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr[-3000:])
            answers = oracle.stdout.splitlines()
            self.assertEqual(len(answers), len(checks))
            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, capture_output=True, text=True)
            lines = ["namespace baport", 'test "local iterators 0" {']
            tests = 1
            for index, ((call, name), answer) in enumerate(zip(checks, answers)):
                if index and index % 40 == 0:
                    lines.extend(["}", f'test "local iterators {tests}" {{'])
                    tests += 1
                call = call.replace("move (", "move items").replace(": Vec<u64>)", "")
                start, stop = call.index("["), call.index("]") + 1
                lines.append(f"    let items{index}: Vec<u64> = {call[start:stop]}")
                call = call[:start].replace("items", f"items{index}") + call[stop:]
                expected = answer.replace("Some(", "Option<u64>.Some(").replace("None", "Option<u64>.None").replace("$", "\\u{24}")
                if name:
                    shape = name
                    lines.append(f"    let want{index}: {shape} = {expected}")
                    lines.append(f"    let got{index}: {shape} = {call}")
                    call, expected = f"got{index}", f"want{index}"
                lines.append(f"    assert {call} == {expected}")
            by_name = {}
            for (call, _), answer in zip(checks, answers):
                name, _, extra = call.partition("(")
                by_name.setdefault((name.split("_", 1)[0], name.split("_", 1)[1], extra), answer)
            differs = sum(
                answer != by_name.get(("fwd", name, extra), answer)
                for (kind, name, extra), answer in by_name.items() if kind == "rev"
            )
            self.assertGreaterEqual(differs, minimum)
            lines.append("}")
            (port / "local_iterators_test.blood").write_text("\n".join(lines))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            run = subprocess.run(
                ["blood", "test", "local_iterators_test.blood", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn(f"executed={tests} passed={tests} failed=0 skipped=0 refused=0", output)


    def test_folding_methods_match_rust(self):
        lists = {name: "Vec<u64>" for name in LISTS} | {"partition_map": "(Vec<u64>, Vec<u64>)"}
        functions = []
        for kind in ("rev", "fwd"):
            functions += [(f"{kind}_{name}", "", lists.get(name)) for name in SCALARS + LISTS]
            functions += [(f"{kind}_nth", f", {n}", None) for n in (0, 1, 3)]
        self.compare(PROBE, functions)

    def test_short_circuit_methods_match_rust(self):
        # Methods on &mut Self and searches go through try_fold, which these
        # iterators keep: a custom fold must not be observed.
        functions = []
        for kind in ("rev", "fwd", "all", "each"):
            functions += [(f"{kind}_{name}", "", None) for name in ("find_or_last", "find_or_first", "join")]
        functions += [("copy_all_equal", "", None), ("copy_all_equal_value", "", "(u64, u64, u64)")]
        self.compare(SEARCH, functions, minimum=0)

    def test_partition_result_matches_rust(self):
        functions = [(f"{kind}_partition_result", "", "(Vec<u64>, Vec<u64>)") for kind in ("rev", "fwd")]
        self.compare(RESULTS, functions, minimum=2)

    def test_k_smallest_matches_rust(self):
        # Equal keys keep the order that the heap gives them, so the answers
        # also depend on every single comparison and swap.
        functions = [
            (f"{kind}_{name}", f", {k}", "Vec<u64>")
            for kind in ("rev", "fwd")
            for name in ("k_smallest_by", "k_largest_by", "k_smallest_by_key", "k_largest_by_key", "k_largest")
            for k in (0, 1, 2, 3, 5, 8)
        ]
        self.compare(SMALLEST, functions, minimum=10)


if __name__ == "__main__":
    unittest.main()
