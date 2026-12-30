"""Differential tests for stored inclusive ranges in strings."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

LIB = r'''
pub fn valid_view(text: &str, start: usize, end: usize) -> bool {
    let bounds = start..=end;
    text.get(bounds).is_some()
}

pub fn valid_bytes(bytes: &[u8], start: usize, end: usize) -> bool {
    let bounds = start..=end;
    bytes.get(bounds).is_some()
}

pub fn stored(text: &mut String, a: usize, b: usize) -> String {
    let range = a..=b;
    let slice = text[range.clone()].to_string();
    text.replace_range(range, "");
    slice
}

pub fn stored_insert(text: &mut String, a: usize, b: usize) -> String {
    let range = a..=b;
    let slice = text[range.clone()].to_string();
    text.replace_range(range, "XY");
    slice
}

pub fn exhausted_next(text: &mut String) -> String {
    let mut range = 1usize..=2;
    while range.next().is_some() {}
    let slice = text[range.clone()].to_string();
    text.replace_range(range, "x");
    slice
}
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}inclusive string ranges\u{22} {{");
    let text = "aéz";
    println!("    let data: Vec<u8> = [97u8, 195u8, 169u8, 122u8]");
    for a in 0..=5 {
        for b in [0, 1, 2, 3, 4, usize::MAX] {
            println!("    assert valid_view({text:?}, {a}u64, {b}u64) == {}", valid_view(text, a, b));
            println!("    assert valid_bytes(data[..], {a}u64, {b}u64) == {}", valid_bytes(text.as_bytes(), a, b));
        }
    }
    for (case, input, a, b) in [
        (0usize, String::from("abcdef"), 1usize, 3usize),
        (1, String::from("abcdef"), 2, 1),
        (2, String::from("abcdef"), 0, 5),
        (3, String::from("aé😀z"), 1, 2),
    ] {
        let mut actual = input.clone();
        let result = stored(&mut actual, a, b);
        println!("    let stored{case}: str = {input:?}");
        println!("    assert stored(mut stored{case}, {a}u64, {b}u64) == {result:?}");
        println!("    assert stored{case} == {actual:?}");
    }
    for (case, input, a, b) in [
        (0usize, String::from("abcdef"), 1usize, 3usize),
        (1, String::from("aé😀z"), 1, 2),
    ] {
        let mut actual = input.clone();
        let result = stored_insert(&mut actual, a, b);
        println!("    let insert{case}: str = {input:?}");
        println!("    assert stored_insert(mut insert{case}, {a}u64, {b}u64) == {result:?}");
        println!("    assert insert{case} == {actual:?}");
    }
    let mut exhausted = String::from("abcdef");
    let result = exhausted_next(&mut exhausted);
    println!("    let exhausted: str = {:?}", "abcdef");
    println!("    assert exhausted_next(mut exhausted) == {result:?}");
    println!("    assert exhausted == {exhausted:?}");
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "inclusive-range-slices"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class InclusiveRangeSlices(unittest.TestCase):
    def test_stored_inclusive_ranges_match_rust(self):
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
            for name in ["stored", "stored_insert", "exhausted_next", "valid_view", "valid_bytes"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "range_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "range_test.blood", "--engine", "native", "--db", root / "native.db"],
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
