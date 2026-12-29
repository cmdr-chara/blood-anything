"""Differential oracle for zip in generic position.

zip_paths is the generic constructor under test: the receiver is a plain
type parameter and the right side enters through the IntoIterator witness.
Instantiation verification must refuse zip-overriding iterators and the
std cursors that may carry the random-access specialization, while user
iterators compare bitwise against the cargo oracle: poll order is
non-symmetric (left first), unequal lengths consume the left remainder
one past the shorter right, post-None polling stays None, and a panic in
the inner next propagates identically.
"""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = r"""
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

pub struct PanicIt {
    data: Vec<u64>,
    pos: usize,
}
impl PanicIt {
    pub fn new(data: Vec<u64>) -> Self { PanicIt { data, pos: 0 } }
}
impl Iterator for PanicIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos == 2 {
            panic!("third poll");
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

// Non-fused: after one None the iterator resumes yielding. Zip must not
// latch the None - the default next polls the left side again.
pub struct ResumeIt {
    pos: usize,
}
impl ResumeIt {
    pub fn new() -> Self { ResumeIt { pos: 0 } }
}
impl Iterator for ResumeIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        let v = match self.pos {
            0 => Some(10),
            1 => None,
            2 => Some(30),
            _ => None,
        };
        self.pos += 1;
        v
    }
}

pub fn zip_paths<I: Iterator<Item = u64>, J: IntoIterator<Item = u64>>(i: I, j: J) -> std::iter::Zip<I, J::IntoIter> {
    i.zip(j)
}

// One intermediate generic level: instantiation must propagate through it.
pub fn zip_middle<I: Iterator<Item = u64>, J: IntoIterator<Item = u64>>(i: I, j: J) -> std::iter::Zip<I, J::IntoIter> {
    zip_paths(i, j)
}

pub fn drive_order() -> u64 {
    let left = CountIt::new(vec![10, 20]);
    let right = CountIt::new(vec![1, 2, 3, 4, 5]);
    let mut z = zip_paths(left, right);
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if z.next().is_none() { acc += 1_000_000; }
    if z.next().is_none() { acc += 10_000_000; }
    acc
}

pub fn drive_right_short() -> u64 {
    let left = CountIt::new(vec![7, 8, 9, 10]);
    let right = CountIt::new(vec![3]);
    let mut z = zip_paths(left, right);
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if z.next().is_none() { acc += 100_000; }
    acc
}

pub fn drive_two_callers() -> u64 {
    let first = zip_paths(CountIt::new(vec![1]), CountIt::new(vec![5]));
    let second = zip_paths(CountIt::new(vec![2]), CountIt::new(vec![6]));
    let mut total = 0u64;
    let mut f = first;
    let mut s = second;
    if let Some((a, b)) = f.next() { total += a * 10 + b; }
    if let Some((a, b)) = s.next() { total += (a * 10 + b) * 1000; }
    total
}

pub fn drive_resume() -> u64 {
    let left = ResumeIt::new();
    let right = CountIt::new(vec![1, 2, 3, 4, 5]);
    let mut z = zip_paths(left, right);
    let mut acc = 0u64;
    for _ in 0..4 {
        if let Some((a, b)) = z.next() { acc += a * 100 + b; } else { acc += 1_000_000; }
    }
    acc
}

pub fn drive_two_level() -> u64 {
    let left = CountIt::new(vec![4, 5]);
    let right = CountIt::new(vec![6, 7]);
    let mut z = zip_middle(left, right);
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    acc
}


pub fn drive_panic_mid() -> u64 {
    let left = PanicIt::new(vec![1, 2, 3, 4]);
    let right = CountIt::new(vec![9, 9, 9, 9]);
    let mut z = zip_paths(left, right);
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    if let Some((a, b)) = z.next() { acc += a * 100 + b; }
    acc
}



// Overrides zip: any use through the generic constructor must be refused
// at instantiation because the construction state would not match.
pub struct OverrideIt {
    data: Vec<u64>,
    pos: usize,
}
impl OverrideIt {
    pub fn new(data: Vec<u64>) -> Self { OverrideIt { data, pos: 0 } }
}
impl Iterator for OverrideIt {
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
    fn zip<U: IntoIterator>(self, other: U) -> std::iter::Zip<Self, U::IntoIter> {
        std::iter::Zip::new_placeholder_for_override_test_never_called(self, other.into_iter())
    }
}



pub fn drive_override() -> u64 {
    let left = OverrideIt::new(vec![1]);
    let right = CountIt::new(vec![2]);
    let mut z = zip_paths(left, right);
    if let Some((a, b)) = z.next() { a * 10 + b } else { 0 }
}

pub fn drive_override_two_level() -> u64 {
    let left = OverrideIt::new(vec![1]);
    let right = CountIt::new(vec![2]);
    let mut z = zip_middle(left, right);
    if let Some((a, b)) = z.next() { a * 10 + b } else { 0 }
}

pub fn drive_tra() -> u64 {
    let left: Vec<u64> = vec![1, 2];
    let right: Vec<u64> = vec![3, 4];
    let mut z = zip_paths(left.into_iter(), right);
    if let Some((a, b)) = z.next() { a * 10 + b } else { 0 }
}
"""

ORACLE_HEADER = r"""
use std::panic::{catch_unwind, AssertUnwindSafe};
include!("lib.rs");
fn main() {
    let drives: Vec<(&str, fn() -> u64)> = vec![
        ("drive_order", drive_order),
        ("drive_right_short", drive_right_short),
        ("drive_two_callers", drive_two_callers),
        ("drive_panic_mid", drive_panic_mid),
        ("drive_resume", drive_resume),
        ("drive_two_level", drive_two_level),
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


def blood_binary():
    return shutil.which("blood")


def toolchain():
    return os.environ.get("BA_RUST_TOOLCHAIN", "nightly-2026-10-01")


def parse_counters(output):
    counts = {}
    for token in output.replace("ok ", "").split():
        if "=" in token:
            name, _, value = token.partition("=")
            if name in COUNTERS and value.isdigit():
                counts[name] = int(value)
    return counts


class ZipGenericOracleTest(unittest.TestCase):
    def test_zip_bitwise_and_negatives(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-zipgn-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        lib_src = work / "lib.rs"
        # The placeholder never exists in std; the override body is never
        # called, so any compilable body proves the point. Use std zip.
        lib_source = LIB.replace(
            "        std::iter::Zip::new_placeholder_for_override_test_never_called(self, other.into_iter())",
            "        std::iter::zip(self, other)",
        )
        lib_src.write_text(lib_source)
        # The oracle compiles only the positive part: every negative item
        # lives in the tail of the fixture after the override marker.
        positive = lib_source[:lib_source.find("// Overrides zip:")]
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE_HEADER.replace('include!("lib.rs");', 'include!("positive.rs");'))
        (work / "positive.rs").write_text(positive)
        build = subprocess.run(
            ["rustup", "run", toolchain(), "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-400:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) < 3 or not parts[0].startswith("drive_"):
                continue
            oracle[parts[0]] = (parts[1], int(parts[2]))
        self.assertEqual(len(oracle), 6, oracle)
        kinds = {k: v[0] for k, v in oracle.items()}
        self.assertIn("panic", kinds.values())
        self.assertIn("value", kinds.values())

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

        # Negative pins: the zip-overriding iterator and the std cursors
        # carrying the random-access specialization must stay refused.
        self.assertIn("TODO drive_override", port)
        self.assertIn("TODO drive_tra", port)
        self.assertIn("TODO drive_override_two_level", port)

        # End-to-end bitwise against the cargo oracle: the generic zip
        # construction, instantiation witness rows and consumption must
        # reproduce poll order, unequal lengths and panics exactly.
        self.assertNotIn("TODO zip_paths", port)
        self.assertIn("pub fn zip_paths<I:", port)
        self.assertIn("into_iter<J>(move j)", port)
        for name, (kind, expected) in sorted(oracle.items()):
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
            for counter in COUNTERS:
                self.assertIn(counter, counts, f"{name}: counter {counter} missing")
            if kind == "value":
                self.assertEqual(
                    counts,
                    {"listed": counts["listed"], "picked": 1, "executed": 1, "passed": 1,
                     "failed": 0, "skipped": 0, "refused": 0},
                    f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
                )
                self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")
            else:
                self.assertEqual(counts.get("executed"), 1, f"{name}: {counts}")
                self.assertEqual(counts.get("passed"), 0, f"{name}: {counts}")
                self.assertNotEqual(outcome.returncode, 0, f"{name}: expected panic, run succeeded")


if __name__ == "__main__":
    unittest.main()
