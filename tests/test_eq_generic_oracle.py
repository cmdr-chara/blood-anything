"""Differential oracle for Iterator::eq on opaque IntoIterator inputs.

The structural machine polls the left cursor first each round and the right
one inside; when the left exhausts cleanly a single extra right poll decides.
Both item types must normalize to the same concrete primitive so blood
primitive equality is exact. Cross-witness or user-typed items stay TODO.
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

// The exact itertools free equal shape.
pub fn equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

// Two-level instantiation: the middle generic must forward the witnesses.
pub fn equal_middle<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = u64>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    equal(a, b)
}

// The real itertools shape: items fully parametric, cross witness generic.
pub fn equal_generic<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator,
    J: IntoIterator,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

pub fn drive_gen_same() -> u64 {
    if equal_generic(CountIt::new(vec![4, 5]), CountIt::new(vec![4, 5])) { 110 } else { 10 }
}
pub fn drive_gen_diff() -> u64 {
    if equal_generic(CountIt::new(vec![4, 5]), CountIt::new(vec![4, 6])) { 110 } else { 11 }
}

pub fn drive_same() -> u64 {
    if equal(CountIt::new(vec![1, 2, 3]), CountIt::new(vec![1, 2, 3])) { 100 } else { 1 }
}
pub fn drive_diff() -> u64 {
    if equal(CountIt::new(vec![1, 2, 3]), CountIt::new(vec![1, 9, 3])) { 100 } else { 2 }
}
pub fn drive_left_longer() -> u64 {
    if equal(CountIt::new(vec![1, 2, 3]), CountIt::new(vec![1, 2])) { 100 } else { 3 }
}
pub fn drive_right_longer() -> u64 {
    if equal(CountIt::new(vec![1]), CountIt::new(vec![1, 2])) { 100 } else { 4 }
}
pub fn drive_empty_both() -> u64 {
    if equal(CountIt::new(vec![]), CountIt::new(vec![])) { 105 } else { 5 }
}
pub fn drive_two_level() -> u64 {
    if equal_middle(CountIt::new(vec![7, 8]), CountIt::new(vec![7, 8])) { 106 } else { 6 }
}
"""

ORACLE = r"""
include!("lib.rs");
fn main() {
    println!("drive_same {}", drive_same());
    println!("drive_diff {}", drive_diff());
    println!("drive_left_longer {}", drive_left_longer());
    println!("drive_right_longer {}", drive_right_longer());
    println!("drive_empty_both {}", drive_empty_both());
    println!("drive_two_level {}", drive_two_level());
    println!("drive_gen_same {}", drive_gen_same());
    println!("drive_gen_diff {}", drive_gen_diff());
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


class EqGenericOracleTest(unittest.TestCase):
    def test_eq_bitwise(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-eq-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        lib_src = work / "lib.rs"
        lib_src.write_text(LIB)
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", toolchain(), "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-300:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) == 2 and parts[0].startswith("drive_"):
                oracle[parts[0]] = int(parts[1])
        self.assertEqual(len(oracle), 8, oracle)
        # The drives must discriminate: same/empty/two-level true, others false.
        self.assertEqual(oracle["drive_same"], 100)
        self.assertEqual(oracle["drive_diff"], 2)
        self.assertEqual(oracle["drive_left_longer"], 3)
        self.assertEqual(oracle["drive_right_longer"], 4)
        self.assertEqual(oracle["drive_empty_both"], 105)
        self.assertEqual(oracle["drive_two_level"], 106)
        self.assertEqual(oracle["drive_gen_same"], 110)
        self.assertEqual(oracle["drive_gen_diff"], 11)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

        self.assertNotIn("TODO equal", port)
        self.assertIn("BaCrossPartialEq", port)
        self.assertIn("pub fn equal<I_IntoIter:", port)
        self.assertIn("J_IntoIter:", port)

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
            for counter in COUNTERS:
                self.assertIn(counter, counts, f"{name}: counter {counter} missing")
            self.assertEqual(
                counts,
                {"listed": counts["listed"], "picked": 1, "executed": 1, "passed": 1,
                 "failed": 0, "skipped": 0, "refused": 0},
                f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")


if __name__ == "__main__":
    unittest.main()
