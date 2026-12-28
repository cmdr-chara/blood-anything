import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


STANDALONE = r"""
pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: DoubleEndedIterator + ExactSizeIterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_back_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter
            .by_ref()
            .rev()
            .find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }

    pub fn rfold_pos<B, G>(self, init: B, mut func: G) -> B
    where
        G: FnMut(B, usize) -> B,
    {
        let mut f = self.f;
        self.iter.rfold(init, |mut acc, (count, val)| {
            if f(val) {
                acc = func(acc, count);
            }
            acc
        })
    }
}

#[derive(Clone, Copy)]
pub struct Wheel { pub index: u64, pub end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            Some(at + 1)
        }
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            self.end -= 1;
            Some(self.end + 1)
        }
    }
}
impl ExactSizeIterator for Wheel {
    fn len(&self) -> usize { (self.end - self.index) as usize }
}

pub fn drive(end: u64) -> u64 {
    let mut p = Pos { iter: Wheel { index: 0, end }.enumerate(), f: |x: u64| x % 2 == 0 };
    let mut s = 0u64;
    for _ in 0..5 {
        match p.next_back_pos() {
            Some(i) => s = s * 100 + i as u64,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive_fold(end: u64) -> u64 {
    let p = Pos { iter: Wheel { index: 0, end }.enumerate(), f: |x: u64| x % 2 == 0 };
    p.rfold_pos(7u64, |acc: u64, count| acc * 100 + count as u64)
}
"""

ORACLE_TAIL = r"""
fn main() {
    for end in [0u64, 1, 6] {
        println!("{end}:{}", drive(end));
    }
    for end in [0u64, 6] {
        println!("fold{end}:{}", drive_fold(end));
    }
}
"""

WITNESS = r"""
impl BaTrait_std_iter_ExactSizeIterator for Wheel {
    fn len(arg0: Self) -> u64 { arg0.end - arg0.index }
}

@derive(Copy)
pub struct Even {}
impl BaFnMutV<u64, bool> for Even {
    fn invoke(mut this: Self, move arg0: u64) -> bool { arg0 % 2u64 == 0u64 }
}
"""

OVERRIDE_BACK = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: DoubleEndedIterator + ExactSizeIterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_back_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter
            .by_ref()
            .rev()
            .find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }
}

#[derive(Clone, Copy)]
pub struct JumpBack(pub u32, pub u32);
impl Iterator for JumpBack {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}
impl DoubleEndedIterator for JumpBack {
    fn next_back(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.1 -= 1; Some(self.1 + 1) }
    }
    fn try_rfold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: Try<Output = B>,
    {
        self.1 -= 2;
        f(init, 1)
    }
}
impl ExactSizeIterator for JumpBack {
    fn len(&self) -> usize { (self.1 - self.0) as usize }
}

pub fn gt2(x: u32) -> bool { x > 2 }

pub fn drive_back<I, F>(iter: I, f: F) -> u64
where
    I: DoubleEndedIterator + ExactSizeIterator,
    F: FnMut(I::Item) -> bool,
{
    let mut p = Pos { iter: iter.enumerate(), f };
    p.next_back_pos().map(|i| i as u64).unwrap_or(99)
}

pub fn jump_back() -> u64 {
    drive_back(JumpBack(0, 4), gt2)
}
"""

OVERRIDE_BACK_ORACLE = r"""
fn main() {
    println!("jump:{}", jump_back());
}
"""


@unittest.skipUnless(installed(), "blood/rustup missing")
class PositionsEnumerateNextBack(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-posback-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)], capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-posback-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "positions_back_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_reverse_oracle_and_generic_direct(self):
        lines = self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines()
        oracle = dict(line.split(":", 1) for line in lines[:3])
        # Absolute enumerate indices in reverse: hits at 5, 3, 1 for end=6,
        # then exhaustion repeats None. The empty and odd-only cases never hit.
        self.assertEqual(oracle, {"0": "9999999999", "1": "9999999999", "6": "503019999"})
        folds = dict(line.split(":", 1) for line in lines[3:])
        self.assertEqual(folds, {"fold0": "7", "fold6": "7050301"})
        out = self.translate(STANDALONE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_back_pos"]["todo"])
        self.assertIsNone(items["Pos::<I, F>::rfold_pos"]["todo"])
        port = (out / "port.blood").read_text()
        self.assertIn("fn len(arg0: Self) -> u64", port)
        self.assertIn("BaTrait_std_iter_DoubleEndedIterator.next_back", port)
        self.compare(
            out,
            WITNESS
            + """
test "generic direct reverse hits then exhaust" {
    let p = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 6 }, count: 0 },
        f: Even {}
    }
    let s: u64 = 0
    let r1 = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    s = match r1 { .Some(v) => s * 100 + v, .None => s * 100 + 99 }
    let r2 = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    s = match r2 { .Some(v) => s * 100 + v, .None => s * 100 + 99 }
    let r3 = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    s = match r3 { .Some(v) => s * 100 + v, .None => s * 100 + 99 }
    let r4 = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    s = match r4 { .Some(v) => s * 100 + v, .None => s * 100 + 99 }
    let r5 = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    s = match r5 { .Some(v) => s * 100 + v, .None => s * 100 + 99 }
    assert s == 503019999u64
}

test "rfold generic direct reverse order" {
    let p = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 6 }, count: 0 },
        f: Even {}
    }
    let r = Pos_I__F__rfold_pos<u64, Wheel, Even, u64>(move p, 7u64, { (move acc: u64, count: u64) -> u64 => acc * 100u64 + count })
    assert r == 7050301u64
}

test "rfold empty unchanged" {
    let p = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 0 }, count: 0 },
        f: Even {}
    }
    let r = Pos_I__F__rfold_pos<u64, Wheel, Even, u64>(move p, 7u64, { (move acc: u64, count: u64) -> u64 => acc * 100u64 + count })
    assert r == 7u64
}
""",
            3,
        )

    def test_len_timing_panics_if_read_after_poll(self):
        out = self.translate(STANDALONE)
        # The exact-size witness panics unless the length is read while the
        # iterator is still untouched: any implementation reading it after
        # the first poll would see a smaller remainder and panic. Correct
        # reduction semantics read it exactly once up front, before the
        # first next_back, so both the hit-at-once and the miss-then-hit
        # single-call scenarios complete without panicking.
        panicking = WITNESS.replace(
            "fn len(arg0: Self) -> u64 { arg0.end - arg0.index }",
            "fn len(arg0: Self) -> u64 { assert arg0.end - arg0.index == 6u64\n        arg0.end - arg0.index }",
        )
        self.compare(
            out,
            panicking
            + """
test "len read before polls hit at once" {
    let p = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 6 }, count: 0 },
        f: Even {}
    }
    let r = Pos_I__F__next_back_pos<u64, Wheel, Even>(mut p)
    assert match r { .Some(v) => v, .None => 99u64 } == 5u64
}

test "len read before polls miss then hit" {
    let p = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 6 }, count: 0 },
        f: Even {}
    }
    let q = Pos<Wheel, Even> {
        iter: Ext_std__iter__Enumerate<Wheel> { iter: Wheel { index: 0, end: 6 }, count: 0 },
        f: Even {}
    }
    let r = Pos_I__F__rfold_pos<u64, Wheel, Even, u64>(move q, 7u64, { (move acc: u64, count: u64) -> u64 => acc * 100u64 + count })
    assert r == 7050301u64
}
""",
            2,
        )

    def test_override_try_rfold_not_emulated(self):
        # The rustc oracle proves the override is observable: the custom
        # try_rfold jumps the back cursor by 42, so the reverse reduction
        # sees a completely different item sequence than a plain next_back
        # loop. Concrete callers stay rejected by the orthogonal callback
        # witness limitation before the obligation is even reached, and the
        # generic body keeps its exact witness signature: the overriding
        # reduction is never silently emulated.
        oracle = self.rust_oracle(OVERRIDE_BACK, OVERRIDE_BACK_ORACLE)
        self.assertIn("jump:99", oracle)
        out = self.translate(OVERRIDE_BACK)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_back_pos"]["todo"])
        self.assertIsNotNone(items["jump_back"]["todo"])
        port = (out / "port.blood").read_text()
        signature = next(
            line for line in port.splitlines() if "fn Pos_I__F__next_back_pos" in line
        )
        self.assertIn("BaTrait_std_iter_DoubleEndedIterator<I_Item>", signature)
        self.assertIn("BaTrait_std_iter_ExactSizeIterator", signature)


if __name__ == "__main__":
    unittest.main()
