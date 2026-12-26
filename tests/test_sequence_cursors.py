import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SequenceCursors(unittest.TestCase):
    def test_vec_and_slice_cursors_move_remaining_sequence(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sequences.rs"
            source.write_text(r"""
use std::slice;

pub struct OwnedSeq<T> { iter: std::vec::IntoIter<T> }
impl<T> OwnedSeq<T> {
    fn new(values: Vec<T>) -> Self { OwnedSeq { iter: values.into_iter() } }
    fn next_value(&mut self) -> Option<T> { self.iter.next() }
    fn hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub struct RefSeq<'a> { iter: slice::Iter<'a, u32> }
impl<'a> RefSeq<'a> {
    fn new(values: &'a [u32]) -> Self { RefSeq { iter: values.iter() } }
    fn next_value(&mut self) -> Option<&'a u32> { self.iter.next() }
    fn hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub fn owned(n: u32) -> u32 {
    let mut seq = OwnedSeq::new(vec![n + 1, n + 3, n + 5]);
    let first = seq.next_value().unwrap();
    let hint = seq.hint();
    first + seq.next_value().unwrap() + hint.0 as u32 + hint.1.unwrap() as u32
}

pub fn owned_back(n: u32) -> u32 {
    let mut it = vec![n + 1, n + 2, n + 4].into_iter();
    let first = it.next().unwrap();
    let last = it.next_back().unwrap();
    first + last + it.len() as u32
}

pub fn shared(n: u32) -> u32 {
    let values = vec![n + 2, n + 4, n + 8];
    let mut seq = RefSeq::new(&values);
    let first = *seq.next_value().unwrap();
    let hint = seq.hint();
    first + *seq.next_value().unwrap() + hint.0 as u32 + hint.1.unwrap() as u32 + values.len() as u32
}

pub fn shared_slice_into_iter(n: u32) -> u32 {
    let values = vec![n + 1, n + 7, n + 11];
    let mut it = (&values[..]).into_iter();
    let first = *it.next().unwrap();
    let last = *it.next_back().unwrap();
    first + last + it.len() as u32
}

pub fn generic_owned<T>(values: Vec<T>, marker: u32) -> u32 {
    let mut effects = 0u32;
    let mut it = {
        effects += 1;
        values
    }.into_iter();
    let present = {
        effects += 2;
        it.next().is_some()
    };
    effects + if present { 10 } else { 0 } + it.len() as u32 + marker % 3
}

pub struct ManualClone(pub u32);
impl Clone for ManualClone {
    fn clone(&self) -> Self { ManualClone(self.0) }
}
pub fn manual_clone_slice(values: &[ManualClone]) -> u32 {
    let mut it = values.iter();
    it.next().unwrap().0
}

pub fn cell_slice(n: u32) -> u32 {
    let values = vec![std::cell::Cell::new(n)];
    let mut it = values.iter();
    it.next().unwrap().get()
}

pub struct Dropper(pub u32);
impl Drop for Dropper {
    fn drop(&mut self) {}
}
pub fn drop_slice(values: &[Dropper]) -> u32 {
    let mut it = values.iter();
    it.next().unwrap().0
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 128)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "OwnedSeq_T__new", "OwnedSeq_T__next_value", "OwnedSeq_T__hint",
                "RefSeq__a__new", "RefSeq__a__next_value", "RefSeq__a__hint",
                "owned", "owned_back", "shared", "shared_slice_into_iter", "generic_owned",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["manual_clone_slice", "cell_slice", "drop_slice"]:
                self.assertTrue(items[name]["todo"], name)

            (port / "generic_test.blood").write_text("""namespace baport
test "direct generic sequence cursor" {
    assert generic_owned<Vec<u32>>([[1u32], [2u32, 3u32]], 0) == 14
    assert generic_owned<u32>([4u32, 5u32], 1) == 15
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
