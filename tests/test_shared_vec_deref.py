"""Differential test for MIR-proven Deref implementations over a whole Vec field."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

LIB = r'''
use std::ops::Deref;

pub struct Holder<T> {
    pub data: Vec<T>,
}
impl<T> Deref for Holder<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data }
}

pub fn read_double<T: Copy>(holder: &Holder<T>, index: usize) -> T {
    (**holder)[index]
}

pub struct OffsetHolder<T> {
    pub data: Vec<T>,
}
impl<T> Deref for OffsetHolder<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data[1..] }
}

pub fn read_offset<T: Copy>(holder: &OffsetHolder<T>, index: usize) -> T {
    (**holder)[index]
}
'''

ORACLE = r'''
fn u8s(items: &[u8]) -> String {
    items.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u64s(items: &[u64]) -> String {
    items.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}shared vec deref\u{22} {{");
    let h8 = Holder { data: vec![5u8, 7, 11] };
    for index in [0usize, 2] {
        let actual = read_double(&h8, index);
        println!(
            "    assert read_double<u8>(Holder<u8> {{ data: [{}] }}, {index}u64) == {actual}u8",
            u8s(&h8.data)
        );
    }
    let h64 = Holder { data: vec![13u64, 17, 19] };
    for index in [1usize, 2] {
        let actual = read_double(&h64, index);
        println!(
            "    assert read_double<u64>(Holder<u64> {{ data: [{}] }}, {index}u64) == {actual}u64",
            u64s(&h64.data)
        );
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "shared-vec-deref"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class SharedVecDeref(unittest.TestCase):
    def test_whole_vec_deref_matches_rust_and_offset_stays_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["read_double"]["todo"])
            self.assertEqual(items["read_offset"]["todo"], "overloaded dereference")

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "deref_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "deref_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
