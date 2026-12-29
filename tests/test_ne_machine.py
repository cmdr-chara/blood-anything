"""Iterator::ne structural machine.

std implements ne as the negation of eq, and eq delegates to eq_by: the
machine is the eq machine with the result negated and one more link in
the observable override chain. Overrides of ne, eq, eq_by, try_for_each
and try_fold on the left cursor are all observable and keep the drive
refused; the right cursor is polled through next alone.

Pins:
- inverted results are bitwise with the cargo oracle on equal, divergent
  and length-mismatched inputs.
- a ne override on the left cursor is observable and stays refused.
- an eq override on the left cursor is observable through the delegation
  chain and stays refused, while the same type on the right is fine.
- a panicking try_fold override on the right cursor is never invoked.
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

// Overrides ne itself: observable on the left, so drives using it there
// must stay refused.
pub struct NeIt {
    data: Vec<u64>,
    pos: usize,
}
impl NeIt {
    pub fn new(data: Vec<u64>) -> Self { NeIt { data, pos: 0 } }
}
impl Iterator for NeIt {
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
    fn ne<I>(self, _other: I) -> bool
    where
        Self: Sized,
        I: IntoIterator,
        Self::Item: PartialEq<I::Item>,
    {
        true
    }
}

// Overrides eq: ne delegates to eq, so the override is observable through
// the chain on the left but never on the right.
pub struct EqIt {
    data: Vec<u64>,
    pos: usize,
}
impl EqIt {
    pub fn new(data: Vec<u64>) -> Self { EqIt { data, pos: 0 } }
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
        Self: Sized,
        I: IntoIterator,
        Self::Item: PartialEq<I::Item>,
    {
        true
    }
}

// Panicking try_fold override: the ne engine polls next exclusively.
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

pub fn key_ne<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().ne(b)
}

pub fn drive_ne_equal() -> u64 {
    if key_ne(CountIt::new(vec![1, 2, 3]), CountIt::new(vec![1, 2, 3])) { 7 } else { 100 }
}

pub fn drive_ne_divergent() -> u64 {
    if key_ne(CountIt::new(vec![1, 2]), CountIt::new(vec![1, 9])) { 100 } else { 9 }
}

pub fn drive_ne_longer_right() -> u64 {
    if key_ne(CountIt::new(vec![1]), CountIt::new(vec![1, 2])) { 100 } else { 11 }
}

pub fn drive_ne_longer_left() -> u64 {
    if key_ne(CountIt::new(vec![1, 2]), CountIt::new(vec![1])) { 100 } else { 13 }
}

// The panicking-try_fold type appears only on the right: unobservable.
pub fn drive_ne_right_override() -> u64 {
    if key_ne(CountIt::new(vec![1, 2, 3]), PanicFoldIt::new(vec![1, 9, 3])) { 100 } else { 15 }
}

// The eq-overriding type on the right: eq overrides are unobservable there.
pub fn drive_ne_eqright() -> u64 {
    if key_ne(CountIt::new(vec![5]), EqIt::new(vec![6])) { 100 } else { 17 }
}

fn middle_layer(a: Vec<u64>, b: Vec<u64>) -> bool {
    key_ne(CountIt::new(a), CountIt::new(b))
}
pub fn drive_ne_two_level() -> u64 {
    if middle_layer(vec![7, 8], vec![7, 8]) { 19 } else { 100 }
}

// Negative pins: observable overrides on the left keep the drives refused.
pub fn drive_ne_left_override() -> u64 {
    if key_ne(NeIt::new(vec![1]), CountIt::new(vec![1])) { 100 } else { 21 }
}

pub fn drive_ne_eqleft() -> u64 {
    if key_ne(EqIt::new(vec![1]), CountIt::new(vec![1])) { 100 } else { 23 }
}

pub fn drive_ne_left_panicfold() -> u64 {
    if key_ne(PanicFoldIt::new(vec![1]), CountIt::new(vec![1])) { 100 } else { 25 }
}
"""

ORACLE = LIB + r"""
fn main() {
    println!("drive_ne_equal value {}", drive_ne_equal());
    println!("drive_ne_divergent value {}", drive_ne_divergent());
    println!("drive_ne_longer_right value {}", drive_ne_longer_right());
    println!("drive_ne_longer_left value {}", drive_ne_longer_left());
    println!("drive_ne_right_override value {}", drive_ne_right_override());
    println!("drive_ne_eqright value {}", drive_ne_eqright());
    println!("drive_ne_two_level value {}", drive_ne_two_level());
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


class NeMachineTest(unittest.TestCase):
    def test_ne_machine(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-ne-")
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
        # Discrimination: equal inputs give ne false, everything else true.
        self.assertEqual(oracle.get("drive_ne_equal"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_divergent"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_longer_right"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_longer_left"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_right_override"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_eqright"), 100, oracle)
        self.assertEqual(oracle.get("drive_ne_two_level"), 100, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # Negative pins: observable overrides on the left stay refused.
        self.assertIn("TODO drive_ne_left_override", port, "ne override on the left must stay refused")
        self.assertIn("TODO drive_ne_eqleft", port, "eq override on the left must stay refused")
        self.assertIn("TODO drive_ne_left_panicfold", port, "try_fold override on the left must stay refused")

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
