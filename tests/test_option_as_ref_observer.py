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
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))


STANDALONE = r'''
pub fn hint<I: Iterator>(x: &Option<I>) -> (usize, Option<usize>) {
    x.as_ref().map(Iterator::size_hint).unwrap_or((0, Some(0)))
}
'''

NEGATIVE = r'''
pub trait Mutate {
    fn bump(&mut self) -> u64;
}
pub fn mutable_method<T: Mutate>(x: &mut Option<T>) -> Option<u64> {
    x.as_mut().map(Mutate::bump)
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;

struct Inner { next: u64, end: u64 }
impl Iterator for Inner {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.end - self.next) as usize;
        (n, Some(n + 5))
    }
}
impl DoubleEndedIterator for Inner {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}

struct Outer { inner: Inner }
impl IntoIterator for Outer {
    type Item = u64;
    type IntoIter = Inner;
    fn into_iter(self) -> Inner { self.inner }
}

struct OuterResults { remaining: u64 }
impl Iterator for OuterResults {
    type Item = Result<Outer, u64>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            None
        } else {
            self.remaining -= 1;
            Some(Ok(Outer { inner: Inner { next: 0, end: 6 } }))
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.remaining as usize;
        (n, Some(n))
    }
}
impl DoubleEndedIterator for OuterResults {
    fn next_back(&mut self) -> Option<Self::Item> { self.next() }
}

fn main() {
    let mut flat = OuterResults { remaining: 2 }.flatten_ok::<Outer, u64>();
    assert_eq!(flat.next(), Some(Ok(0)));
    assert_eq!(flat.next_back(), Some(Ok(5)));
    println!("exact:{:?}", flat.size_hint());

    let mut flat = OuterResults { remaining: 3 }.flatten_ok::<Outer, u64>();
    assert_eq!(flat.next(), Some(Ok(0)));
    assert_eq!(flat.next_back(), Some(Ok(5)));
    println!("pending:{:?}", flat.size_hint());

    let flat = OuterResults { remaining: 0 }.flatten_ok::<Outer, u64>();
    println!("empty:{:?}", flat.size_hint());
    let flat = OuterResults { remaining: 1 }.flatten_ok::<Outer, u64>();
    println!("outer:{:?}", flat.size_hint());
}
'''

REAL_WITNESS = r'''

pub struct HintInner { next: u64, end: u64 }
pub struct HintOuter { inner: HintInner }
pub struct HintOuterResults { remaining: u64 }

impl BaTrait_std_iter_Iterator<u64> for HintInner {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let state = arg0
        let out: Vec<u64> = []
        while state.next < state.end {
            out.push(state.next)
            state.next += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1) }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n + 5))
    }
}

impl BaTrait_std_iter_IntoIterator<u64, HintInner> for HintOuter {
    fn into_iter(move arg0: Self) -> HintInner { arg0.inner }
    fn into_iter_intersperse(move arg0: HintInner, move arg1: u64) -> IntersperseWith<HintInner, IntersperseElementSimple<u64>, u64> { assert false }
    fn into_iter_join(mut arg0: HintInner, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: HintInner) -> Option<u64> { assert false }
    fn into_iter_min(move arg0: HintInner) -> Option<u64> { assert false }
    fn into_iter_next(mut arg0: HintInner) -> Option<u64> { BaTrait_std_iter_Iterator.next(mut arg0) }
    fn into_iter_rev(move arg0: HintInner) -> Ext_std__iter__Rev<HintInner> { assert false }
    fn into_iter_sorted(move arg0: HintInner) -> Vec<u64> { assert false }
    fn into_iter_sorted_unstable(move arg0: HintInner) -> Vec<u64> { assert false }
}

impl BaTrait_std_iter_Iterator<std.Result<HintOuter, u64>> for HintOuterResults {
    fn all_G(mut arg0: Self, arg1: (move std.Result<HintOuter, u64>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.remaining }
    fn item_clone(arg0: std.Result<HintOuter, u64>) -> std.Result<HintOuter, u64> { assert false }
    fn item_cmp(arg0: std.Result<HintOuter, u64>, arg1: std.Result<HintOuter, u64>) -> Ext_std__cmp__Ordering { assert false }
    fn item_eq(arg0: std.Result<HintOuter, u64>, arg1: std.Result<HintOuter, u64>) -> bool { assert false }
    fn item_ne(arg0: std.Result<HintOuter, u64>, arg1: std.Result<HintOuter, u64>) -> bool { assert false }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<std.Result<HintOuter, u64>> { assert false }
    fn item_lt(arg0: std.Result<HintOuter, u64>, arg1: std.Result<HintOuter, u64>) -> bool { assert false }
    fn last(move arg0: Self) -> Option<std.Result<HintOuter, u64>> { assert false }
    fn next(mut arg0: Self) -> Option<std.Result<HintOuter, u64>> {
        if arg0.remaining == 0 {
            Option<std.Result<HintOuter, u64>>.None
        } else {
            arg0.remaining -= 1
            Option<std.Result<HintOuter, u64>>.Some(std.Result<HintOuter, u64>.Ok(HintOuter { inner: HintInner { next: 0, end: 6 } }))
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<std.Result<HintOuter, u64>> { assert false }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        (arg0.remaining, Option<u64>.Some(arg0.remaining))
    }
}

fn direct_state(remaining: u64) -> (u64, Option<u64>) {
    let state = FlattenOk<HintOuterResults, HintOuter, u64, HintInner> {
        iter: Ext_std__iter__Fuse<HintOuterResults> { iter: Option<HintOuterResults>.Some(HintOuterResults { remaining: remaining }) },
        inner_front: Option<HintInner>.Some(HintInner { next: 1, end: 6 }),
        inner_back: Option<HintInner>.Some(HintInner { next: 1, end: 6 }),
    }
    flatten_ok__FlattenOk_I__T__E__size_hint<HintOuterResults, u64, HintInner, HintOuter, u64>(state)
}

fn constructed_state(remaining: u64) -> (u64, Option<u64>) {
    let state = flatten_ok<HintOuterResults, u64, HintInner, HintOuter, u64>(move HintOuterResults { remaining: remaining })
    flatten_ok__FlattenOk_I__T__E__size_hint<HintOuterResults, u64, HintInner, HintOuter, u64>(state)
}

fn assert_hint(hint: (u64, Option<u64>), low: u64, high: u64) -> () {
    assert hint.0 == low
    match hint.1 {
        .Some(value) => assert value == high,
        .None => assert false,
    }
}

fn assert_unbounded(hint: (u64, Option<u64>), low: u64) -> () {
    assert hint.0 == low
    match hint.1 {
        .Some(_) => assert false,
        .None => (),
    }
}

test "flatten ok size hint observes borrowed inner iterators" {
    assert_hint(direct_state(0), 10, 20)
    assert_unbounded(direct_state(1), 10)
    assert_hint(constructed_state(0), 0, 0)
    assert_unbounded(constructed_state(1), 0)
}

'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def native_and_check(port):
    env = blood_env()
    for db in [port / "native-db", port / "check-db"]:
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and rustup")
class OptionAsRefObserver(unittest.TestCase):
    def test_shared_method_reference_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "hint.rs"
            source.write_text(STANDALONE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["hint"]["todo"])
            (port / "hint_test.blood").write_text(r'''namespace baport

pub struct Steps { remaining: u64 }

impl BaTrait_std_iter_Iterator<u64> for Steps {

    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        (arg0.remaining, Option<u64>.Some(arg0.remaining + 2))
    }
}

fn direct_some() -> (u64, Option<u64>) {
    let input: Option<Steps> = Option<Steps>.Some(Steps { remaining: 3 })
    hint<u64, Steps>(input)
}

fn direct_none() -> (u64, Option<u64>) {
    let input: Option<Steps> = Option<Steps>.None
    hint<u64, Steps>(input)
}

test "shared receiver method reference observes option payload" {
    let some = direct_some()
    assert some.0 == 3
    match some.1 {
        .Some(high) => assert high == 5,
        .None => assert false,
    }
    let none = direct_none()
    assert none.0 == 0
    match none.1 {
        .Some(high) => assert high == 0,
        .None => assert false,
    }
}
''')
            native, check = native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_mutable_method_callback_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["mutable_method"]["todo"], "borrowed Option callback")

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_flatten_ok_size_hint_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="flatten-hint-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            rows = dict(line.split(":", 1) for line in oracle_run.stdout.splitlines())
            self.assertEqual(rows, {
                "exact": "(10, Some(20))",
                "pending": "(10, None)",
                "empty": "(0, Some(0))",
                "outer": "(0, None)",
            })

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<flatten_ok::FlattenOk<I, T, E> as std::iter::Iterator>::size_hint"]["todo"])

            test = port / "flatten_hint_test.blood"
            test.write_text("namespace baport\n" + REAL_WITNESS)
            native, check = native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
