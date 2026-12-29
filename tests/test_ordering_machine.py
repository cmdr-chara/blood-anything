"""Structural lexicographic machine for Iterator::lt/le/gt/ge.

std implements each terminal as partial_cmp compared against an outcome,
partial_cmp delegates to partial_cmp_by, and the iter_compare engine
consumes the left cursor through try_for_each (rerouting to try_fold)
while the right cursor is polled through next alone. Integer scalar items
are totally ordered, so the blood primitive comparisons decide every pair
and no incomparable outcome exists.

Pins:
- lexicographic results are bitwise with the cargo oracle across all four
  terminals: prefix-left, prefix-right, divergent, equal and empty cases.
- overrides of the delegation chain on the left cursor stay refused
  (partial_cmp is observable). Right-side types overriding the marked
  method are conservatively refused by the instantiation-dedup marker,
  the same tradeoff the eq machine documents for right-side ne overrides;
  other right-side overrides stay unobservable because the right cursor
  is polled through next alone.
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

// Overrides partial_cmp: observable through the delegation chain on the
// left, never on the right.
pub struct PcmpIt {
    data: Vec<u64>,
    pos: usize,
}
impl PcmpIt {
    pub fn new(data: Vec<u64>) -> Self { PcmpIt { data, pos: 0 } }
}
impl Iterator for PcmpIt {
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
    fn partial_cmp<I>(self, _other: I) -> Option<std::cmp::Ordering>
    where
        Self: Sized,
        I: IntoIterator,
        Self::Item: PartialOrd<I::Item>,
    {
        Some(std::cmp::Ordering::Less)
    }
}

// Panicking try_fold override: the lexicographic engine polls next only
// for the right cursor.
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

pub fn key_lt<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialOrd<J::Item>,
{
    a.into_iter().lt(b)
}

pub fn key_le<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialOrd<J::Item>,
{
    a.into_iter().le(b)
}

pub fn key_gt<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialOrd<J::Item>,
{
    a.into_iter().gt(b)
}

pub fn key_ge<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialOrd<J::Item>,
{
    a.into_iter().ge(b)
}

// First differing element decides.
pub fn drive_lt_divergent() -> u64 {
    if key_lt(CountIt::new(vec![1, 9]), CountIt::new(vec![2, 0])) { 100 } else { 7 }
}

// Prefix relations: shorter is less regardless of the remaining elements.
pub fn drive_lt_prefix() -> u64 {
    if key_lt(CountIt::new(vec![1, 2]), CountIt::new(vec![1, 2, 3])) { 100 } else { 9 }
}

pub fn drive_gt_prefix() -> u64 {
    if key_gt(CountIt::new(vec![1, 2, 3]), CountIt::new(vec![1, 2])) { 100 } else { 11 }
}

// Equal inputs: lt/gt false, le/ge true. Encode all four outcomes.
pub fn drive_equal_mask() -> u64 {
    let mut mask = 0u64;
    if key_lt(CountIt::new(vec![5]), CountIt::new(vec![5])) { mask += 1 }
    if key_le(CountIt::new(vec![5]), CountIt::new(vec![5])) { mask += 2 }
    if key_gt(CountIt::new(vec![5]), CountIt::new(vec![5])) { mask += 4 }
    if key_ge(CountIt::new(vec![5]), CountIt::new(vec![5])) { mask += 8 }
    mask
}

pub fn drive_empty_mask() -> u64 {
    let mut mask = 0u64;
    if key_lt(CountIt::new(vec![]), CountIt::new(vec![1])) { mask += 1 }
    if key_le(CountIt::new(vec![]), CountIt::new(vec![])) { mask += 2 }
    if key_gt(CountIt::new(vec![]), CountIt::new(vec![])) { mask += 4 }
    if key_ge(CountIt::new(vec![1]), CountIt::new(vec![])) { mask += 8 }
    mask
}

// The panicking-try_fold type on the right: unobservable.
pub fn drive_ge_right_override() -> u64 {
    if key_ge(CountIt::new(vec![3, 3]), PanicFoldIt::new(vec![3, 2])) { 100 } else { 13 }
}

// The partial_cmp-overriding type on the right: the marker machinery
// deduplicates instantiation entries per concrete type, so a right-side
// type overriding the marked method is conservatively refused even though
// the override would never be observed — the same tradeoff the eq machine
// accepts for right-side ne overrides.
pub fn drive_lt_pcmp_right() -> u64 {
    if key_lt(CountIt::new(vec![1]), PcmpIt::new(vec![2])) { 100 } else { 15 }
}

fn middle_layer(a: Vec<u64>, b: Vec<u64>) -> bool {
    key_le(CountIt::new(a), CountIt::new(b))
}
pub fn drive_two_level() -> u64 {
    if middle_layer(vec![4, 5], vec![4, 6]) { 100 } else { 17 }
}

// Negative pins: observable overrides on the left stay refused.
pub fn drive_lt_pcmp_left() -> u64 {
    if key_lt(PcmpIt::new(vec![1]), CountIt::new(vec![2])) { 100 } else { 19 }
}

pub fn drive_ge_panicfold_left() -> u64 {
    if key_ge(PanicFoldIt::new(vec![1]), CountIt::new(vec![1])) { 100 } else { 21 }
}
"""

ORACLE = LIB + r"""
fn main() {
    println!("drive_lt_divergent value {}", drive_lt_divergent());
    println!("drive_lt_prefix value {}", drive_lt_prefix());
    println!("drive_gt_prefix value {}", drive_gt_prefix());
    println!("drive_equal_mask value {}", drive_equal_mask());
    println!("drive_empty_mask value {}", drive_empty_mask());
    println!("drive_ge_right_override value {}", drive_ge_right_override());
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


class OrderingMachineTest(unittest.TestCase):
    def test_ordering_machine(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-ord-")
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
        # Discrimination: equal mask is le+ge (2+8=10), empty mask is
        # lt-empty + le-empty + ge-longer (1+2+8=11).
        self.assertEqual(oracle.get("drive_lt_divergent"), 100, oracle)
        self.assertEqual(oracle.get("drive_lt_prefix"), 100, oracle)
        self.assertEqual(oracle.get("drive_gt_prefix"), 100, oracle)
        self.assertEqual(oracle.get("drive_equal_mask"), 10, oracle)
        self.assertEqual(oracle.get("drive_empty_mask"), 11, oracle)
        self.assertEqual(oracle.get("drive_ge_right_override"), 100, oracle)
        self.assertEqual(oracle.get("drive_two_level"), 100, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # Negative pins: observable overrides on the left stay refused, and
        # the right-side marker conservatively refuses right-side types
        # overriding the marked method (the eq machine accepts the same
        # tradeoff for right-side ne overrides).
        self.assertIn("TODO drive_lt_pcmp_left", port, "partial_cmp override on the left must stay refused")
        self.assertIn("TODO drive_ge_panicfold_left", port, "try_fold override on the left must stay refused")
        self.assertIn("TODO drive_lt_pcmp_right", port, "right-side marked-method override is conservatively refused")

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
