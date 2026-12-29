"""Blanket IntoIterator witness rows for override-carrying iterators.

The composite blanket row forwards into_iter to the identity and
into_iter_next to the type's own next: both operation-for-operation
identical to the standard blanket implementation. When the demanded
operations are exactly that pair, overrides of provided methods cannot be
observed through the witness, so the row is exact for every local iterator
type — including types overriding try_fold with panicking or effectful
bodies. The eq machine consumes both cursors strictly through next, so a
type used only in the right position of eq must still receive its row.

Pins:
- a try_fold override that panics on invocation must stay unobserved:
  the eq drive is bitwise with the cargo oracle.
- the relaxation does not open the consumption gate: an eq_by override on
  the left cursor keeps the drive refused, because eq delegates to eq_by.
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

// Overrides try_fold with a body that panics on invocation. The eq engine
// polls next exclusively, so the panic must never fire: any row that made
// the override observable would diverge from the oracle.
pub struct PanicFoldIt {
    data: Vec<u64>,
    pos: usize,
}
impl PanicFoldIt {
    pub fn new(data: Vec<u64>) -> Self { PanicFoldIt { data, pos: 0 } }
}
impl Iterator for PanicFoldIt {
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
        let _ = &mut f;
        let _ = init;
        panic!("try_fold override invoked")
    }
}

// Overrides only eq_by: eq delegates to it, so the drive must stay refused.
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

pub fn equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

// The try_fold-overriding type appears only in the right position of eq:
// the row demand comes from this position alone.
pub fn drive_right_only() -> u64 {
    if equal(CountIt::new(vec![1, 2, 3]), PanicFoldIt::new(vec![1, 2, 3])) { 100 } else { 7 }
}

// Same type on the left: the default eq consumes the left cursor through
// try_for_each, which dispatches to the try_fold override — the panic is
// observable here, so this drive must stay refused.
pub fn drive_left_only() -> u64 {
    if equal(PanicFoldIt::new(vec![4, 5]), CountIt::new(vec![4, 5])) { 100 } else { 8 }
}

// Diverging contents: eq must be false exactly like the oracle.
pub fn drive_divergent() -> u64 {
    if equal(CountIt::new(vec![1, 2]), PanicFoldIt::new(vec![1, 9])) { 100 } else { 9 }
}

// Direct call to the generic body through a middle frame, then a top frame:
// instantiation must survive two levels.
fn middle_layer(a: Vec<u64>, b: Vec<u64>) -> bool {
    equal(CountIt::new(a), PanicFoldIt::new(b))
}
pub fn drive_two_level() -> u64 {
    if middle_layer(vec![7, 8, 9], vec![7, 8, 9]) { 100 } else { 11 }
}

// Negative control: eq_by override on the left cursor is observable because
// eq delegates to it, so this drive must stay refused.
pub fn drive_eqby_left() -> u64 {
    if equal(EqByIt { data: vec![9], pos: 0 }, CountIt::new(vec![9])) { 100 } else { 0 }
}
"""

ORACLE = LIB + r"""
fn main() {
    println!("drive_right_only value {}", drive_right_only());
    println!("drive_divergent value {}", drive_divergent());
    println!("drive_two_level value {}", drive_two_level());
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


class BlanketRowNextOnlyTest(unittest.TestCase):
    def test_right_only_override_row(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-norow-")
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
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] == "value":
                oracle[parts[0]] = int(parts[2])
        # The drives must discriminate: equal is 100, divergent is 9.
        self.assertEqual(oracle.get("drive_right_only"), 100, oracle)
        self.assertEqual(oracle.get("drive_divergent"), 9, oracle)
        self.assertEqual(oracle.get("drive_two_level"), 100, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # The overriding type receives its blanket row now.
        self.assertIn(
            "impl BaTrait_std_iter_IntoIterator<u64, PanicFoldIt> for PanicFoldIt",
            port,
            "blanket row for the override-carrying type missing",
        )
        # Negative pins: overrides observable through the engine keep the
        # drives refused — eq_by on the left because eq delegates to it, and
        # the panicking try_fold on the left because the default engine
        # consumes the left cursor through try_for_each.
        self.assertIn("TODO drive_eqby_left", port, "eq_by override must stay refused")
        self.assertIn("TODO drive_left_only", port, "observable try_fold override must stay refused")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "--db", str(work / "checkdb"), "port.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-400:] + check.stdout[-400:])

        for name, expected in sorted(oracle.items()):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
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
            self.assertEqual(
                counts,
                {"listed": counts.get("listed", 0), "picked": 1, "executed": 1, "passed": 1,
                 "failed": 0, "skipped": 0, "refused": 0},
                f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")


if __name__ == "__main__":
    unittest.main()
