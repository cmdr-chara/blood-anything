"""Differential oracle for the free zip shape `i.into_iter().zip(j)`.

This is the exact itertools free-function form: both sides enter through
the IntoIterator witness, the receiver of zip is the conversion itself.
Instantiation with user iterators compares bitwise against cargo for
equal and unequal lengths; mismatched zip_eq pairs panic identically.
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

// The exact itertools free zip shape: receiver is the conversion itself.
pub fn zip_free<I: IntoIterator<Item = u64>, J: IntoIterator<Item = u64>>(i: I, j: J) -> std::iter::Zip<I::IntoIter, J::IntoIter> {
    i.into_iter().zip(j)
}

pub fn drive_free_equal() -> u64 {
    let mut z = zip_free(CountIt::new(vec![3, 4]), CountIt::new(vec![30, 40]));
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 1000 + b; }
    if let Some((a, b)) = z.next() { acc += a * 1000 + b; }
    if z.next().is_none() { acc += 100_000; }
    acc
}

pub fn drive_free_unequal() -> u64 {
    let mut z = zip_free(CountIt::new(vec![1]), CountIt::new(vec![10, 20, 30]));
    let mut acc = 0u64;
    if let Some((a, b)) = z.next() { acc += a * 1000 + b; }
    // left exhausted on the second poll; zip must report None.
    if z.next().is_none() { acc += 10_000; }
    acc
}
"""

ORACLE = r"""
include!("lib.rs");
fn main() {
    println!("drive_free_equal {}", drive_free_equal());
    println!("drive_free_unequal {}", drive_free_unequal());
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


class ZipFreeOracleTest(unittest.TestCase):
    def test_free_zip_bitwise(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-zipfree-")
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
        self.assertEqual(len(oracle), 2, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

        self.assertNotIn("TODO zip_free", port)
        self.assertIn("pub fn zip_free<I_IntoIter:", port)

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
