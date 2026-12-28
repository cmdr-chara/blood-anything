"""Generic scan bodies with internal pulls: the witness-dispatched next on a
type parameter source, direct generic blood calls, specializations, callers,
non-fused resumption after None and captured state. Oracle rustc-verified."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

LIB = r"""pub fn scan_pull_internal<I: Iterator<Item = u32>>(input: I) -> u32 {
    let machine = input.scan(0u32, |state, x| {
        *state += x;
        Some(*state)
    });
    let mut machine = machine;
    machine.next().unwrap_or(0)
}

pub fn scan_pull_nonfused<I: Iterator<Item = u32>>(input: I) -> u32 {
    let machine = input.scan(0u32, |state, x| {
        if x == 7 {
            return None;
        }
        *state += x;
        Some(*state)
    });
    let mut machine = machine;
    let first = machine.next().unwrap_or(99);
    let second = machine.next().unwrap_or(99);
    let third = machine.next().unwrap_or(99);
    first * 10000 + second * 100 + third
}

pub fn scan_pull_captured<I: Iterator<Item = u32>>(input: I, factor: u32) -> u32 {
    let machine = input.scan(0u32, move |state, x| {
        *state += x * factor;
        Some(*state)
    });
    let mut machine = machine;
    machine.next().unwrap_or(0)
}

pub fn scan_pull_enumerated<I: Iterator<Item = u32>>(input: I) -> u32 {
    let machine = input.enumerate().scan(0u32, |state, (i, x)| {
        *state += x + i as u32;
        Some(*state)
    });
    let mut machine = machine;
    let first = machine.next().unwrap_or(0);
    let second = machine.next().unwrap_or(0);
    first * 1000 + second
}

pub fn scan_pull_enumerated_caller() -> u32 {
    scan_pull_enumerated(vec![5u32, 7, 9].into_iter())
}

pub fn scan_pull_caller() -> u32 {
    scan_pull_internal(vec![5u32, 7, 9].into_iter())
}

pub fn scan_pull_nonfused_caller() -> u32 {
    scan_pull_nonfused(vec![5u32, 7, 9].into_iter())
}

pub fn scan_pull_captured_caller() -> u32 {
    scan_pull_captured(vec![5u32, 7, 9].into_iter(), 3)
}
"""

ORACLE_MAIN = LIB + r"""
fn main() {
    println!("{}", scan_pull_caller());
    println!("{}", scan_pull_nonfused_caller());
    println!("{}", scan_pull_captured_caller());
    println!("{}", scan_pull_enumerated_caller());
}
"""


def oracle():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        (root / "Cargo.toml").write_text(
            '[package]\nname = "spor"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "src" / "main.rs").write_text(ORACLE_MAIN)
        out = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--release", "--quiet"],
            cwd=root, capture_output=True, text=True, timeout=300,
        )
        return [int(line.strip()) for line in out.stdout.strip().splitlines()]


def installed():
    return shutil.which("rustup") and shutil.which("blood")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc nightly")
class ScanGenericPull(unittest.TestCase):
    def test_generic_pulls(self):
        plain, nonfused, captured, enumerated = oracle()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "spprobe"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (root / "src" / "lib.rs").write_text(LIB)
            target = root / "out"
            subprocess.run(
                ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"),
                 "translate", str(root / "Cargo.toml"), str(target), "--rustc"],
                capture_output=True, timeout=300, check=True,
            )
            data = json.loads((target / "translation.json").read_text())
            blocked = {f["rust"]: f["todo"] for f in data["functions"] if f["todo"]}
            for wanted in ["scan_pull_internal", "scan_pull_nonfused", "scan_pull_captured",
                           "scan_pull_caller", "scan_pull_nonfused_caller", "scan_pull_captured_caller",
                           "scan_pull_enumerated", "scan_pull_enumerated_caller"]:
                self.assertNotIn(wanted, blocked, blocked.get(wanted))
            test = target / "sp_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "scan pull internal" { let r: u32 = scan_pull_caller()\n'
                f"    assert r == {plain}u32 }}\n"
                'test "scan pull nonfused" { let r: u32 = scan_pull_nonfused_caller()\n'
                f"    assert r == {nonfused}u32 }}\n"
                'test "scan pull captured" { let r: u32 = scan_pull_captured_caller()\n'
                f"    assert r == {captured}u32 }}\n"
                'test "scan pull generic direct" {\n'
                "    let input: Vec<u32> = [5u32, 7u32, 9u32]\n"
                "    let r: u32 = scan_pull_internal<Vec<u32>>(move input)\n"
                f"    assert r == {plain}u32\n"
                "}\n"
                'test "scan pull nonfused generic direct" {\n'
                "    let input: Vec<u32> = [5u32, 7u32, 9u32]\n"
                "    let r: u32 = scan_pull_nonfused<Vec<u32>>(move input)\n"
                f"    assert r == {nonfused}u32\n"
                "}\n"
                'test "scan pull captured generic direct" {\n'
                "    let input: Vec<u32> = [5u32, 7u32, 9u32]\n"
                "    let r: u32 = scan_pull_captured<Vec<u32>>(move input, 3u32)\n"
                f"    assert r == {captured}u32\n"
                "}\n"
                'test "scan pull enumerated" { let r: u32 = scan_pull_enumerated_caller()\n'
                f"    assert r == {enumerated}u32 }}\n"
                'test "scan pull enumerated generic direct" {\n'
                "    let input: Vec<u32> = [5u32, 7u32, 9u32]\n"
                "    let r: u32 = scan_pull_enumerated<Vec<u32>>(move input)\n"
                f"    assert r == {enumerated}u32\n"
                "}\n"
            )
            out = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "db"),
                 str(test)],
                cwd=target, capture_output=True, text=True, timeout=240,
                env=blood_env(),
            )
            self.assertIn("listed=0 picked=8 executed=8 passed=8 failed=0 skipped=0 refused=0", out.stdout + out.stderr)


if __name__ == "__main__":
    unittest.main()
