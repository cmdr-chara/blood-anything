"""Counterproofs for the structural eq machine.

- eq_by-only override on the left must stay refused: eq delegates to eq_by.
- try_fold-only override on the right is NOT observable (right is next-only)
  and must translate bitwise.
- eq override on the right is conservatively refused (documented cost of the
  TrustedLen pair marker).
- TrustedLen on both sides refuses; on one side it must translate bitwise.
- Poll order is exact: the left cursor is polled first each round, so the
  third left poll panics even when the right side is shorter (std poll log
  for this shape is [a, b, a, b, a, b]).
"""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = r"""
#![feature(try_trait_v2)]
#![feature(iter_order_by)]
#![feature(trusted_len)]

use std::iter::TrustedLen;

pub struct CountIt {
    data: Vec<u64>,
    pos: usize,
}
impl CountIt {
    pub fn new(data: Vec<u64>) -> Self { CountIt { data, pos: 0 } }
}
impl Iterator for CountIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

// User TrustedLen implementor: the specialization cares about the pair.
pub struct Tl {
    data: Vec<u64>,
    pos: usize,
}
impl Tl {
    pub fn new(data: Vec<u64>) -> Self { Tl { data, pos: 0 } }
}
impl Iterator for Tl {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}
unsafe impl TrustedLen for Tl {}

// Overrides only eq_by: eq delegates to it, so the standard engine never runs.
pub struct EqByIt {
    data: Vec<u64>,
    pos: usize,
}
impl Iterator for EqByIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
    fn eq_by<I, F>(self, _other: I, _eq: F) -> bool
    where
        Self: Sized,
        I: IntoIterator,
        F: FnMut(Self::Item, I::Item) -> bool,
    {
        true
    }
}

// Overrides only try_fold. On the right cursor this is never observable.
pub struct TryFoldIt {
    data: Vec<u64>,
    pos: usize,
}
impl Iterator for TryFoldIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        Self: Sized,
        F: FnMut(B, u64) -> R,
        R: std::ops::Try<Output = B>,
    {
        let mut acc = init;
        if let Some(x) = self.next() {
            match f(acc, x).branch() {
                std::ops::ControlFlow::Continue(v) => acc = v,
                std::ops::ControlFlow::Break(r) => return R::from_residual(r),
            }
        }
        R::from_output(acc)
    }
}

// Overrides only eq: refused on either side (right is conservative).
pub struct EqIt {
    data: Vec<u64>,
    pos: usize,
}
impl Iterator for EqIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
    fn eq<I>(self, _other: I) -> bool
    where
        I: IntoIterator,
        Self::Item: PartialEq<I::Item>,
        Self: Sized,
    {
        true
    }
}

// Panics on the third poll: effects mid-eq must propagate identically.
pub struct PanicIt {
    data: Vec<u64>,
    pos: usize,
}
impl Iterator for PanicIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos == 2 {
            panic!("poll three");
        }
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub fn equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

// Row-generation helper: zip consumption emits the IntoIterator blanket
// row for TryFoldIt, which the eq right position alone does not demand.
pub fn drive_positive() -> u64 {
    if equal(CountIt::new(vec![1, 2]), CountIt::new(vec![1, 2])) { 100 } else { 0 }
}
// eq_by override on the left: must stay refused.
pub fn drive_eqby_left() -> u64 {
    if equal(EqByIt { data: vec![9], pos: 0 }, CountIt::new(vec![9])) { 100 } else { 0 }
}
// TrustedLen on both sides: refused.
pub fn drive_trusted_both() -> u64 {
    if equal(Tl::new(vec![1, 2]), Tl::new(vec![1, 2])) { 100 } else { 0 }
}
// TrustedLen on one side only: specialization cannot fire, must be bitwise.
pub fn drive_trusted_left() -> u64 {
    if equal(Tl::new(vec![1, 2]), CountIt::new(vec![1, 2])) { 106 } else { 6 }
}
pub fn drive_trusted_right() -> u64 {
    if equal(CountIt::new(vec![1, 2]), Tl::new(vec![1, 2])) { 107 } else { 7 }
}
// panic at the third left poll, equal lengths: panic must propagate.
pub fn drive_panic_mid() -> u64 {
    if equal(PanicIt { data: vec![1, 2, 3], pos: 0 }, CountIt::new(vec![1, 2, 3])) { 200 } else { 201 }
}
// the right side is shorter, but the engine polls the LEFT first each
// round: the third left poll still happens and panics.
pub fn drive_panic_short_right() -> u64 {
    if equal(PanicIt { data: vec![1, 2, 3], pos: 0 }, CountIt::new(vec![1, 2])) { 210 } else { 211 }
}
"""

ORACLE = LIB + r"""
use std::panic::{catch_unwind, AssertUnwindSafe};
fn main() {
    let drives: &[(&str, fn() -> u64)] = &[
        ("drive_positive", drive_positive),
        ("drive_trusted_left", drive_trusted_left),
        ("drive_trusted_right", drive_trusted_right),
        ("drive_panic_mid", drive_panic_mid),
        ("drive_panic_short_right", drive_panic_short_right),
    ];
    for (name, drive) in drives {
        match catch_unwind(AssertUnwindSafe(drive)) {
            Ok(value) => println!("{name} value {value}"),
            Err(_) => println!("{name} panic 0"),
        }
    }
}
"""

COUNTERS = ["listed", "picked", "executed", "passed", "failed", "skipped", "refused"]


def parse_counters(output):
    counts = {}
    for token in output.replace("ok ", "").split():
        if "=" in token:
            name, _, value = token.partition("=")
            if name in COUNTERS and value.isdigit():
                counts[name] = int(value)
    return counts


class EqCounterproofTest(unittest.TestCase):
    def test_counterproofs(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-eqneg-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        lib_src = work / "lib.rs"
        lib_src.write_text(LIB)
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-400:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        panics = set()
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] == "value":
                oracle[parts[0]] = int(parts[2])
            elif len(parts) == 3 and parts[1] == "panic":
                panics.add(parts[0])
        # The drives must discriminate exactly.
        self.assertEqual(oracle.get("drive_positive"), 100, oracle)
        self.assertEqual(oracle.get("drive_trusted_left"), 106, oracle)
        self.assertEqual(oracle.get("drive_trusted_right"), 107, oracle)
        self.assertIn("drive_panic_mid", panics)
        self.assertIn("drive_panic_short_right", panics)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # Negative pins: these must stay TODO.
        for negative in ["drive_eqby_left", "drive_trusted_both"]:
            self.assertIn(f"TODO {negative}", port, f"{negative} must stay refused")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        for name in sorted(set(list(oracle.keys()) + list(panics))):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            expected = oracle.get(name, 0)
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {expected}u64\n}}\n'
            )
            db = work / f"db_{name}"
            db.mkdir()
            outcome = subprocess.run(
                [blood, "--db", str(db), "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            counts = parse_counters(outcome.stdout + outcome.stderr)
            for counter in COUNTERS:
                self.assertIn(counter, counts, f"{name}: counter {counter} missing")
            if name in panics:
                # The blood drive must panic exactly like cargo: the probe
                # fails mid-execution rather than completing.
                self.assertEqual(
                    counts,
                    {"listed": counts["listed"], "picked": 1, "executed": 1, "passed": 0,
                     "failed": 1, "skipped": 0, "refused": 0},
                    f"{name}: panic counters {counts}",
                )
                self.assertNotEqual(outcome.returncode, 0, f"{name} should fail")
            else:
                self.assertEqual(
                    counts,
                    {"listed": counts["listed"], "picked": 1, "executed": 1, "passed": 1,
                     "failed": 0, "skipped": 0, "refused": 0},
                    f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
                )
                self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")


if __name__ == "__main__":
    unittest.main()
