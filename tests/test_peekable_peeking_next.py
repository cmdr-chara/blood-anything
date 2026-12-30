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
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STANDALONE = r'''
pub struct Wheel { pub next: u64, pub end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
pub struct VecWheel { pub next: u64, pub end: u64 }
impl Iterator for VecWheel {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(vec![out as u8]) }
    }
}
pub trait PeekingNext: Iterator {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where Self: Sized, F: FnOnce(&Self::Item) -> bool;
}
impl<I: Iterator> PeekingNext for std::iter::Peekable<I> {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where F: FnOnce(&Self::Item) -> bool {
        if let Some(r) = self.peek() {
            if !accept(r) { return None }
        }
        self.next()
    }
}
pub fn make<I: Iterator>(it: I) -> std::iter::Peekable<I> { it.peekable() }
pub fn next_direct<I: Iterator>(x: &mut std::iter::Peekable<I>) -> Option<I::Item> { x.next() }
pub fn accept_first<I: Iterator>(x: &mut std::iter::Peekable<I>) -> Option<I::Item> {
    x.peeking_next(|_| true)
}
pub fn unrelated_reference_pattern<I: Iterator>(x: &mut std::iter::Peekable<I>, extra: Option<&I::Item>) -> bool {
    if let Some(r) = x.peek() {
        let _observed = r;
    }
    if let Some(z) = extra {
        let _kept = z;
        true
    } else {
        false
    }
}
'''

ORACLE_TAIL = r'''
fn enc(x: Option<u64>) -> u64 { x.unwrap_or(90) }
fn main() {
    let mut hit = make(Wheel { next: 1, end: 4 });
    let mut hit_calls = 0u64;
    let hit_out = hit.peeking_next(|x| { hit_calls += 1; *x == 1 });
    let hit_next = next_direct(&mut hit);
    println!("hit:{}:{}:{}", hit_calls, enc(hit_out), enc(hit_next));

    let mut reject = make(Wheel { next: 1, end: 4 });
    let mut reject_calls = 0u64;
    let reject_out = reject.peeking_next(|_| { reject_calls += 1; false });
    let reject_next = next_direct(&mut reject);
    println!("reject:{}:{}:{}", reject_calls, enc(reject_out), enc(reject_next));

    let mut empty = make(Wheel { next: 1, end: 1 });
    let mut empty_calls = 0u64;
    let empty_out = empty.peeking_next(|x| { empty_calls += 1; *x == 1 });
    println!("empty:{}:{}", empty_calls, enc(empty_out));

    let mut repeat = make(Wheel { next: 1, end: 3 });
    let first = repeat.peeking_next(|_| false);
    let second = repeat.peeking_next(|x| *x == 1);
    let after = next_direct(&mut repeat);
    println!("repeat:{}:{}:{}", enc(first), enc(second), enc(after));
    println!("caller:{}:{}", enc(accept_first(&mut hit)), enc(accept_first(&mut hit)));
}
'''

REAL_ORACLE = r'''
use itertools::PeekingNext;
fn enc(x: Option<u64>) -> u64 { x.unwrap_or(90) }
fn main() {
    let mut hit = (1..4).peekable();
    let mut hit_calls = 0u64;
    let hit_out = hit.peeking_next(|x| { hit_calls += 1; *x == 1 });
    let hit_next = hit.next();
    println!("hit:{}:{}:{}", hit_calls, enc(hit_out), enc(hit_next));

    let mut reject = (1..4).peekable();
    let reject_out = reject.peeking_next(|_| false);
    let reject_next = reject.next();
    println!("reject:{}:{}", enc(reject_out), enc(reject_next));

    let mut empty = (1..1).peekable();
    let mut empty_calls = 0u64;
    let empty_out = empty.peeking_next(|x| { empty_calls += 1; *x == 1 });
    println!("empty:{}:{}", empty_calls, enc(empty_out));

    let mut repeat = (1..3).peekable();
    let first = repeat.peeking_next(|_| false);
    let second = repeat.peeking_next(|x| *x == 1);
    let after = repeat.next();
    println!("repeat:{}:{}:{}", enc(first), enc(second), enc(after));
}
'''

REAL_WITNESS = r'''
pub struct Wheel { next: u64, end: u64 }

fn wheel_step(mut arg0: Wheel) -> Option<u64> {
    if arg0.next >= arg0.end {
        Option<u64>.None
    } else {
        let out = arg0.next
        arg0.next += 1u64
        Option<u64>.Some(out)
    }
}

impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.next < arg0.end {
            out.push(arg0.next)
            arg0.next += 1u64
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1u64) }
    }
    fn next(mut arg0: Self) -> Option<u64> { wheel_step(mut arg0) }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        wheel_step(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and rustup")
class PeekablePeekingNext(unittest.TestCase):
    def test_direct_generic_states_and_affine_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "peekable_peeking.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(
                oracle.stdout.strip().splitlines(),
                ["hit:1:1:2", "reject:1:90:1", "empty:0:90", "repeat:90:1:2", "caller:3:90"],
            )

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::iter::Peekable<I> as PeekingNext>::peeking_next"]["todo"])
            self.assertIsNone(items["make"]["todo"])
            self.assertIsNone(items["next_direct"]["todo"])
            self.assertIsNone(items["accept_first"]["todo"])
            self.assertEqual(items["unrelated_reference_pattern"]["todo"], "mutable pattern alias")

            test = port / "peekable_peeking_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "peekable peeking next states" {
    let hit = make<u64, Wheel>(move Wheel { next: 1, end: 4 })
    let hit_calls: u64 = 0
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut hit, { (x: u64) -> bool => { hit_calls += 1; x == 1 } }) == Option<u64>.Some(1)
    assert hit_calls == 1
    assert next_direct<u64, Wheel>(mut hit) == Option<u64>.Some(2)
    assert accept_first<u64, Wheel>(mut hit) == Option<u64>.Some(3)
    assert accept_first<u64, Wheel>(mut hit) == Option<u64>.None

    let reject = make<u64, Wheel>(move Wheel { next: 1, end: 4 })
    let reject_calls: u64 = 0
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut reject, { (x: u64) -> bool => { reject_calls += 1; false } }) == Option<u64>.None
    assert reject_calls == 1
    assert next_direct<u64, Wheel>(mut reject) == Option<u64>.Some(1)

    let empty = make<u64, Wheel>(move Wheel { next: 1, end: 1 })
    let empty_calls: u64 = 0
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut empty, { (x: u64) -> bool => { empty_calls += 1; x == 1 } }) == Option<u64>.None
    assert empty_calls == 0

    let repeat = make<u64, Wheel>(move Wheel { next: 1, end: 3 })
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => false }) == Option<u64>.None
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => x == 1 }) == Option<u64>.Some(1)
    assert next_direct<u64, Wheel>(mut repeat) == Option<u64>.Some(2)
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative = port / "affine_negative.blood"
            negative.write_text(
                "namespace baport\n"
                + r'''
test "affine vec items stay conservative" {
    let it = make<Vec<u8>, VecWheel>(move VecWheel { next: 1, end: 2 })
    assert std__iter__Peekable_I__peeking_next<Vec<u8>, VecWheel>(mut it, { (x: Vec<u8>) -> bool => true }) == Option<Vec<u8>>.None
}
'''
            )
            refused = subprocess.run(
                ["blood", "test", negative.name, "--engine", "native", "--db", port / "negative-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("no impl of `baport.BaTrait_std_marker_Copy`", refused.stdout + refused.stderr)
            self.assertIn("executed=0 passed=0 failed=0 skipped=0 refused=1", refused.stdout + refused.stderr)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_peekable_peeking_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peeking-next-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(
                oracle_run.stdout.strip().splitlines(),
                ["hit:1:1:2", "reject:90:1", "empty:0:90", "repeat:90:1:2"],
            )

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::iter::Peekable<I> as peeking_take_while::PeekingNext>::peeking_next"]["todo"])
            self.assertIsNone(items["<multipeek_impl::MultiPeek<I> as peeking_take_while::PeekingNext>::peeking_next"]["todo"])

            test = port / "itertools_peeking_next_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
fn peeked_value(x: Ext_std__iter__Peekable<Wheel, u64>) -> u64 {
    match x.peeked {
        .Some(.Some(v)) => v,
        .Some(.None) => 90,
        .None => 99,
    }
}

test "itertools peekable peeking next state" {
    let hit = Ext_std__iter__Peekable<Wheel, u64> { iter: Wheel { next: 1, end: 4 }, peeked: Option<Option<u64>>.None }
    let calls: u64 = 0
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut hit, { (x: u64) -> bool => { calls += 1; x == 1 } }) == Option<u64>.Some(1)
    assert calls == 1
    assert peeked_value(hit) == 99
    assert hit.iter.next == 2

    let reject = Ext_std__iter__Peekable<Wheel, u64> { iter: Wheel { next: 1, end: 4 }, peeked: Option<Option<u64>>.None }
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut reject, { (x: u64) -> bool => false }) == Option<u64>.None
    assert peeked_value(reject) == 1
    assert reject.iter.next == 2
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut reject, { (x: u64) -> bool => x == 1 }) == Option<u64>.Some(1)
    assert peeked_value(reject) == 99
    assert reject.iter.next == 2

    let empty = Ext_std__iter__Peekable<Wheel, u64> { iter: Wheel { next: 1, end: 1 }, peeked: Option<Option<u64>>.None }
    let empty_calls: u64 = 0
    assert std__iter__Peekable_I__peeking_next<u64, Wheel>(mut empty, { (x: u64) -> bool => { empty_calls += 1; true } }) == Option<u64>.None
    assert empty_calls == 0
    assert peeked_value(empty) == 99
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
