import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
import re
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else next(
    (candidate for candidate in [ROOT.parent / "clones" / "itertools", Path("/home/ubuntu/repos/clones/itertools")] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "itertools",
)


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


STANDALONE = r"""
pub fn find_pos<I, P>(this: &mut I, mut pred: P) -> Option<(usize, I::Item)>
where
    I: Iterator,
    P: FnMut(&I::Item) -> bool,
{
    this.enumerate().find(|(_, elt)| pred(elt))
}

pub fn find_second_pair<I, P>(this: &mut I, mut pred: P) -> Option<(usize, I::Item)>
where
    I: Iterator,
    P: FnMut(&I::Item) -> bool,
{
    this.enumerate().find(|(index, elt)| *index == 2 && pred(elt))
}

pub struct NumStream { pub index: u64, pub end: u64 }
impl Iterator for NumStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let n = self.index;
            self.index += 1;
            Some(n)
        }
    }
    fn enumerate(self) -> std::iter::Enumerate<Self> where Self: Sized {
        panic!("enumerate override")
    }
}
pub fn nums() -> Option<(usize, u64)> {
    let mut stream = NumStream { index: 0, end: 5 };
    find_pos(&mut stream, |x| *x == 3)
}
pub fn second() -> u64 {
    let mut stream = NumStream { index: 0, end: 5 };
    match find_second_pair(&mut stream, |x| *x == 2) {
        Some((index, value)) => index as u64 * 10 + value + stream.next().unwrap_or(0),
        None => 99,
    }
}

pub struct VecStream { pub index: u64 }
impl Iterator for VecStream {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.index >= 3 { None } else {
            self.index += 1;
            Some(vec![self.index as u8; self.index as usize])
        }
    }
}
pub fn vecs() -> u64 {
    let mut stream = VecStream { index: 0 };
    match find_pos(&mut stream, |x| x.len() == 2 && !x.is_empty()) {
        Some((index, value)) => index as u64 * 10 + value[0] as u64,
        None => 99,
    }
}
pub fn partial() -> u64 {
    let mut stream = NumStream { index: 0, end: 5 };
    let hit = match find_pos(&mut stream, |x| *x == 1) {
        Some((index, value)) => index as u64 * 10 + value,
        None => 90,
    };
    hit * 10 + stream.next().unwrap_or(77)
}
pub fn missing() -> bool {
    let mut stream = NumStream { index: 0, end: 2 };
    find_pos(&mut stream, |x| *x == 9).is_none() && stream.next() == None
}
pub fn owned_pos<I: Iterator>(mut this: I) -> Option<(usize, I::Item)> {
    this.enumerate().find(|(_, _)| true)
}
"""

ORACLE_TAIL = r"""
fn main() {
    let mut direct = NumStream { index: 0, end: 5 };
    let direct_hit = find_pos(&mut direct, |x| *x == 3).map(|(i, x)| (i as u64, x));
    let direct_next = direct.next().unwrap_or(99);
    let mut empty = NumStream { index: 0, end: 0 };
    let empty_hit = find_pos(&mut empty, |x| *x == 0).is_none();
    let mut vecdirect = VecStream { index: 0 };
    let vec_hit = find_pos(&mut vecdirect, |x| x.len() == 2).map(|(i, x)| (i as u64, x[0] as u64));
    println!("{:?}:{}:{}:{:?}:{:?}:{}:{}:{}:{}", direct_hit, direct_next, empty_hit, vec_hit, nums().map(|(i,x)|(i as u64,x)), vecs(), partial(), missing(), second());
}
"""


TRYFOLD_OVERRIDE = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct Jump(pub u32);
impl Iterator for Jump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.0 += 1;
        Some(self.0)
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: Try<Output = B>,
    {
        self.0 += 42;
        f(init, self.0)
    }
}

pub struct Step(pub u32, pub u32);
impl Iterator for Step {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}

pub fn find<I: Iterator<Item = u32>>(it: &mut I) -> Option<(usize, u32)> {
    it.enumerate().find(|(_, x)| *x > 0)
}
pub fn forward<I: Iterator<Item = u32>>(it: &mut I) -> Option<(usize, u32)> {
    find(it)
}
pub fn use_step() -> Option<(usize, u32)> {
    let mut it = Step(0, 3);
    find(&mut it)
}
pub fn through_step() -> Option<(usize, u32)> {
    let mut it = Step(0, 3);
    forward(&mut it)
}
pub fn jump_state() -> (Option<(usize, u32)>, u32) {
    let mut it = Jump(0);
    (find(&mut it), it.0)
}
pub fn through_jump() -> (Option<(usize, u32)>, u32) {
    let mut it = Jump(0);
    (forward(&mut it), it.0)
}
"""

TRYFOLD_ORACLE_TAIL = r"""
fn main() {
    println!("{:?}:{:?}:{:?}:{:?}", use_step(), through_step(), jump_state(), through_jump());
}
"""

REAL_ORACLE = r"""
use itertools::Itertools;

struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else {
            let out = self.next;
            self.next += 1;
            Some(out)
        }
    }
    fn enumerate(self) -> std::iter::Enumerate<Self> where Self: Sized {
        panic!("enumerate override")
    }
}
fn encode(hit: Option<(usize, u64)>) -> u64 {
    match hit {
        Some((index, value)) => index as u64 * 10 + value,
        None => 99,
    }
}
fn main() {
    let mut direct = Wheel { next: 0, end: 5 };
    let hit = encode(direct.find_position(|x| *x == 3));
    let after = direct.next().unwrap_or(77);
    let mut empty = Wheel { next: 0, end: 0 };
    let empty_hit = encode(empty.find_position(|_| true));
    let mut miss = Wheel { next: 0, end: 2 };
    let missing = miss.find_position(|x| *x == 9).is_none() && miss.next().is_none();
    println!("{}:{}:{}:{}", hit, after, empty_hit, missing as u64);
}
"""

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

impl BaTrait_Itertools<u64> for Wheel {
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumerateFindReborrow(unittest.TestCase):
    def translate(self, root, text):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_direct_generic_affine_override_and_owned_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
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
                oracle.stdout.strip(),
                "Some((3, 3)):4:true:Some((1, 2)):Some((3, 3)):12:112:true:25",
            )

            port, report = self.translate(root, STANDALONE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("find_pos", "find_second_pair", "nums", "vecs", "partial", "missing", "second"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["owned_pos"]["todo"], "iterator source I")
            generated = (port / "port.blood").read_text()
            self.assertRegex(
                generated,
                r"pub fn NumStream_enumerate\([^\n]*\{\s*(?:\{\s*)?assert false\s*\}",
            )

            test = port / "findpos_test.blood"
            test.write_text(r'''namespace baport

test "mutable reborrow enumerate find" {
    assert match find_pos<u64, NumStream>(mut NumStream { index: 0u64, end: 5u64 }, { (x: u64) -> bool => (x == 3u64) }) { .Some((index, value)) => ((index * 10u64) + value), .None => 99u64 } == 33u64
    assert match find_pos<u64, NumStream>(mut NumStream { index: 0u64, end: 0u64 }, { (x: u64) -> bool => (x == 0u64) }) { .Some((index, value)) => ((index * 10u64) + value), .None => 77u64 } == 77u64
    assert match find_pos<Vec<u8>, VecStream>(mut VecStream { index: 0u64 }, { (x: Vec<u8>) -> bool => (x.len() == 2u64) && !x.is_empty() }) { .Some((index, value)) => ((index * 10u64) + value[0].to_u64()), .None => 99u64 } == 12u64
    assert nums() == Option<(u64, u64)>.Some((3u64, 3u64))
    assert vecs() == 12u64
    assert partial() == 112u64
    assert missing() == true
    assert second() == 25u64
}
''')
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_try_fold_override_rejects_concrete_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(TRYFOLD_OVERRIDE + TRYFOLD_ORACLE_TAIL)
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
                oracle.stdout.strip(),
                "Some((0, 1)):Some((0, 1)):(Some((0, 42)), 42):(Some((0, 42)), 42)",
            )

            port, report = self.translate(root, TRYFOLD_OVERRIDE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("find", "forward", "use_step", "through_step"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["jump_state"]["todo"], "concrete trait witness")
            self.assertIn(
                items["through_jump"]["todo"],
                {"iterator try_fold witness", "concrete trait witness"},
            )

            test = port / "tryfold_test.blood"
            test.write_text(r"""namespace baport

test "enumerate find keeps default try_fold witnesses" {
    assert use_step() == Option<(u64, u32)>.Some((0u64, 1u32))
    assert through_step() == Option<(u64, u32)>.Some((0u64, 1u32))
    assert match find<Step>(mut Step { field0: 0u32, field1: 3u32 }) { .Some((index, value)) => ((index * 10u64) + value.to_u64()), .None => 99u64 } == 1u64
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_find_position_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="find-position-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(oracle_run.stdout.strip(), "33:4:99:1")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["Itertools::find_position"]["todo"])

            test = port / "find_position_real_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
test "real itertools find_position" {
    assert match find_position<u64, Wheel>(mut Wheel { next: 0u64, end: 5u64 }, { (x: u64) -> bool => (x == 3u64) }) { .Some((index, value)) => ((index * 10u64) + value), .None => 99u64 } == 33u64
    assert match find_position<u64, Wheel>(mut Wheel { next: 0u64, end: 0u64 }, { (x: u64) -> bool => true }) { .Some((index, value)) => ((index * 10u64) + value), .None => 77u64 } == 77u64
    let wheel = Wheel { next: 0u64, end: 5u64 }
    assert match find_position<u64, Wheel>(mut wheel, { (x: u64) -> bool => (x == 1u64) }) { .Some((index, value)) => ((index * 10u64) + value), .None => 99u64 } == 11u64
    assert match wheel_step(mut wheel) { .Some(value) => value, .None => 99u64 } == 2u64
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
