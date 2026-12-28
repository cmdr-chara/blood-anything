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
pub struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.end - self.next) as usize;
        (n, Some(n))
    }
}
pub struct VecWheel { next: u64, end: u64 }
impl Iterator for VecWheel {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(vec![out as u8, (out + 10) as u8]) }
    }
}
pub fn make<I: Iterator>(it: I) -> std::iter::Peekable<std::iter::Fuse<I>> { it.fuse().peekable() }
pub fn make_bare<I: Iterator>(it: I) -> std::iter::Peekable<I> { it.peekable() }
pub fn next_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> Option<I::Item> { x.next() }
pub fn hint_direct<I: Iterator>(x: &std::iter::Peekable<std::iter::Fuse<I>>) -> (usize, Option<usize>) { x.size_hint() }
pub fn none_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_none() }
pub fn some_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_some() }
pub fn next_bare<I: Iterator>(x: &mut std::iter::Peekable<I>) -> Option<I::Item> { x.next() }
pub fn some_bare<I: Iterator>(x: &mut std::iter::Peekable<I>) -> bool { x.peek().is_some() }
pub fn concrete_inner(x: &mut std::iter::Peekable<std::iter::Fuse<Wheel>>) -> Option<u64> { x.next() }
pub fn marked_next<I: std::iter::FusedIterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> Option<I::Item> { x.next() }
pub fn marked_peek<I: std::iter::FusedIterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_some() }
pub struct Marked(pub bool);
impl Iterator for Marked {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        assert!(!self.0);
        self.0 = true;
        None
    }
}
impl std::iter::FusedIterator for Marked {}
pub fn poll_twice<I: Iterator>(mut it: std::iter::Peekable<std::iter::Fuse<I>>) -> bool {
    next_direct(&mut it).is_some() || some_direct(&mut it)
}
pub fn marked_caller() -> bool { poll_twice(make(Marked(false))) }
'''

ORACLE_TAIL = r'''
fn main() {
    assert!(std::panic::catch_unwind(marked_caller).is_err());
    let mut p = make(Wheel { next: 0, end: 3 });
    let h0 = p.size_hint().0;
    let s0 = p.peek().is_some() as u64;
    let h1 = p.size_hint().0;
    let a = next_direct(&mut p).unwrap_or(90);
    let h2 = hint_direct(&p).0;
    let b = next_direct(&mut p).unwrap_or(91);
    let s1 = some_direct(&mut p) as u64;
    let c = next_direct(&mut p).unwrap_or(92);
    let n0 = none_direct(&mut p) as u64;
    let h3 = hint_direct(&p);
    let d = next_direct(&mut p).unwrap_or(93);
    println!("{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}", h0, s0, h1, a, h2, b, s1, c, n0, h3.0, h3.1.unwrap_or(99), d);

    let mut v = make_bare(VecWheel { next: 0, end: 2 });
    let vs = some_bare(&mut v);
    let v0 = next_bare(&mut v).unwrap_or_default();
    let v1 = next_bare(&mut v).unwrap_or_default();
    println!("vec:{}:{}:{}:{}:{}", vs as u64, v0[0], v0[1], v1[0], v1[1]);
}
'''

STANDALONE_WITNESS = r'''
impl BaTrait_std_iter_Iterator<Vec<u8>> for VecWheel {
    fn next(mut arg0: Self) -> Option<Vec<u8>> { VecWheel_next(mut arg0) }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;
#[derive(Debug)]
struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next == self.end { return None; }
        self.next += 1;
        Some(self.next - 1)
    }
}
fn encode(x: Option<(itertools::Position, u64)>) -> u64 {
    match x {
        None => 0,
        Some((p, item)) => (if p.is_first() { 100 } else { 0 }) + (if p.is_last() { 10 } else { 0 }) + item,
    }
}
fn main() {
    let mut empty = (0..0).with_position();
    println!("empty:{}:{},", empty.size_hint().0, encode(empty.next()));
    let mut one = (0..1).with_position();
    println!("one:{}:{}", encode(one.next()), encode(one.next()));
    let mut three = (0..3).with_position();
    println!("three:{}:{}:{}:{}:{}:{}", three.size_hint().0, encode(three.next()), three.size_hint().0, encode(three.next()), encode(three.next()), encode(three.next()));
    let mut cursor = Wheel { next: 0, end: 2 }.with_position();
    for i in 0..5 {
        println!("debug{i}:{cursor:?}");
        println!("item{i}:{}", encode(cursor.next()));
    }
}
'''

REAL_WITNESS = r'''
pub struct Wheel { next: u64, end: u64 }
impl BaTrait_Itertools<u64> for Wheel { }
impl BaTrait_std_fmt_Debug for Wheel {
    fn debug_text(value: Self) -> str {
        let buf = "Wheel { next: ".clone()
        std.text.push_u64(mut buf, value.next)
        buf.push(", end: ")
        std.text.push_u64(mut buf, value.end)
        buf.push(" }")
        buf
    }
}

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
class Peekable(unittest.TestCase):
    def test_direct_generic_bare_fused_affine_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "peekable.rs"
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
            rows = oracle.stdout.strip().splitlines()
            self.assertEqual(rows[0], "3:1:3:0:2:1:1:2:1:0:0:93")
            self.assertEqual(rows[1], "vec:1:0:10:1:11")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "make", "make_bare", "next_direct", "hint_direct",
                "none_direct", "some_direct", "next_bare", "some_bare",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["concrete_inner"]["todo"])
            self.assertIsNone(items["poll_twice"]["todo"])
            for name in ["marked_next", "marked_peek", "marked_caller"]:
                self.assertIsNotNone(items[name]["todo"], name)

            test = port / "peekable_test.blood"
            test.write_text(
                "namespace baport\n"
                + STANDALONE_WITNESS
                + r'''
test "peekable direct generic fused" {
    let p = make<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert hint_direct<u64, Wheel>(p) == (3u64, Option<u64>.Some(3u64))
    assert some_direct<u64, Wheel>(mut p) == true
    assert hint_direct<u64, Wheel>(p) == (3u64, Option<u64>.Some(3u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(0)
    assert hint_direct<u64, Wheel>(p) == (2u64, Option<u64>.Some(2u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(1)
    assert some_direct<u64, Wheel>(mut p) == true
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(2)
    assert none_direct<u64, Wheel>(mut p) == true
    assert hint_direct<u64, Wheel>(p) == (0u64, Option<u64>.Some(0u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.None
}

test "peekable bare affine item" {
    let p = make_bare<Vec<u8>, VecWheel>(move VecWheel { next: 0, end: 2 })
    assert some_bare<Vec<u8>, VecWheel>(mut p) == true
    assert next_bare<Vec<u8>, VecWheel>(mut p) == Option<Vec<u8>>.Some([0, 10])
    assert some_bare<Vec<u8>, VecWheel>(mut p) == true
    assert next_bare<Vec<u8>, VecWheel>(mut p) == Option<Vec<u8>>.Some([1, 11])
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_with_position_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peekable-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(rows["empty"], "0:0,")
            self.assertEqual(rows["one"], "110:0")
            self.assertEqual(rows["three"], "3:100:2:1:12:0")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["with_position::with_position"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::iter::Iterator>::next"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::iter::Iterator>::size_hint"]["todo"])
            self.assertIsNone(items["Itertools::with_position"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::fmt::Debug>::fmt"]["todo"])

            test = port / "with_position_test.blood"
            observations = []
            for i in range(5):
                expected = json.dumps(rows[f"debug{i}"])
                observations.append(f"""
    assert with_position__WithPosition_I__fmt_debug<u64, Wheel>(cursor) == {expected}
    assert with_position__WithPosition_I__fmt_debug<u64, Wheel>(cursor) == {expected}
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut cursor)) == {rows[f'item{i}']}u64
""")
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
test "with position direct generic" {
    let empty = with_position<u64, Wheel>(move Wheel { next: 0, end: 0 })
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(empty) == (0u64, Option<u64>.Some(0u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut empty)) == 0

    let one = with_position<u64, Wheel>(move Wheel { next: 0, end: 1 })
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut one)) == 110
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut one)) == 0

    let three = with_position_2<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(three) == (3u64, Option<u64>.Some(3u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 100
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(three) == (2u64, Option<u64>.Some(2u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 1
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 12
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 0
    let cursor = with_position<u64, Wheel>(move Wheel { next: 0, end: 2 })
'''
                + "".join(observations) + "}\n"
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
