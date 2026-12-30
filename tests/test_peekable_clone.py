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
CHECKOUT = Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else next(
    (candidate for candidate in [ROOT.parent / "clones" / "itertools", Path("/home/ubuntu/repos/clones/itertools")] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "itertools",
)

STANDALONE = r'''
pub struct Inc(pub u64);
impl Clone for Inc {
    fn clone(&self) -> Self { Inc(self.0 + 1) }
}
pub struct CloneWheel { pub next: u64, pub end: u64, pub clones: u64 }
impl Clone for CloneWheel {
    fn clone(&self) -> Self { CloneWheel { next: self.next, end: self.end, clones: self.clones + 1 } }
}
impl Iterator for CloneWheel {
    type Item = Inc;
    fn next(&mut self) -> Option<Inc> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(Inc(out + self.clones * 10)) }
    }
}
pub fn make<I: Iterator>(it: I) -> std::iter::Peekable<std::iter::Fuse<I>> { it.fuse().peekable() }
pub fn peek_one<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_some() }
pub fn next_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> Option<I::Item> { x.next() }
pub fn clone_direct<I>(x: &std::iter::Peekable<std::iter::Fuse<I>>) -> std::iter::Peekable<std::iter::Fuse<I>>
where I: Clone + Iterator, I::Item: Clone {
    x.clone()
}
pub fn clone_temp<I>(it: I) -> std::iter::Peekable<std::iter::Fuse<I>>
where I: Clone + Iterator, I::Item: Clone {
    it.fuse().peekable().clone()
}
'''

ORACLE_TAIL = r'''
fn main() {
    let mut p = make(CloneWheel { next: 0, end: 2, clones: 0 });
    assert!(peek_one(&mut p));
    let mut q = clone_direct(&p);
    let a = next_direct(&mut q).unwrap().0;
    let b = next_direct(&mut p).unwrap().0;
    let c = next_direct(&mut q).unwrap().0;
    let d = next_direct(&mut p).unwrap().0;
    println!("{a}:{b}:{c}:{d}");
}
'''

STANDALONE_WITNESS = r'''
impl BaTrait_std_iter_Iterator<Inc> for CloneWheel {
    fn all_G(mut arg0: Self, arg1: (move Inc) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn next(mut arg0: Self) -> Option<Inc> { CloneWheel_next(mut arg0) }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;
fn encode(x: Option<(itertools::Position, u64)>) -> u64 {
    match x {
        None => 0,
        Some((p, item)) => (if p.is_first() { 100 } else { 0 }) + (if p.is_last() { 10 } else { 0 }) + item,
    }
}
fn main() {
    let mut w = (0..3).with_position();
    let first = encode(w.next());
    let mut c = w.clone();
    println!("{}:{}:{}:{}:{}:{}", first, encode(w.next()), encode(c.next()), encode(w.next()), encode(c.next()), encode(c.next()));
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

impl BaTrait_std_clone_Clone for Wheel {
    fn clone_op(arg0: Self) -> Self { arg0 }
}

fn encode_wp(x: Option<(Position, u64)>) -> u64 {
    match x {
        .None => 0,
        .Some((p, item)) => {
            let first = if p.is_first { 100u64 } else { 0u64 }
            let last = if p.is_last { 10u64 } else { 0u64 }
            first + last + item
        },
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
class PeekableClone(unittest.TestCase):
    def test_clone_deep_effects_and_temporary_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "peekable_clone.rs"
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
            self.assertEqual(oracle.stdout.strip(), "1:0:11:1")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["clone_direct"]["todo"])
            self.assertIsNotNone(items["clone_temp"]["todo"])

            test = port / "peekable_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
fn next_field(mut x: Ext_std__iter__Peekable<Ext_std__iter__Fuse<CloneWheel>, Inc>) -> u64 {
    match next_direct<Inc, CloneWheel>(mut x) {
        .Some(v) => v.field0,
        .None => 99u64,
    }
}

test "peekable clone deep effects" {
    let p = make<Inc, CloneWheel>(move CloneWheel { next: 0, end: 2, clones: 0 })
    assert peek_one<Inc, CloneWheel>(mut p) == true
    let q = clone_direct<Inc, CloneWheel>(p)
    assert next_field(mut q) == 1
    assert next_field(mut p) == 0
    assert next_field(mut q) == 11
    assert next_field(mut p) == 1
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_with_position_clone_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peekable-clone-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(oracle_run.stdout.strip(), "100:1:1:12:12:0")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<with_position::WithPosition<I> as std::clone::Clone>::clone"]["todo"])

            test = port / "with_position_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
test "with position clone state" {
    let w = with_position<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut w)) == 100
    let c = with_position__WithPosition_I__clone<u64, Wheel>(w)
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut w)) == 1
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut c)) == 1
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut w)) == 12
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut c)) == 12
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut c)) == 0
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
