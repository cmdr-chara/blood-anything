"""Differential tests for partitioned mutable select_nth_unstable_by windows."""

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
pub fn lowest_keys(weights: &[u32], count: usize) -> Vec<usize> {
    let len = weights.len();
    let mut ids: Vec<usize> = (0..len).collect();
    if count >= len {
        return ids;
    }
    let (lowest, _, _) = ids.select_nth_unstable_by(count, |a, b| {
        weights[*a].cmp(&weights[*b])
    });
    lowest.sort_unstable();
    lowest.to_vec()
}

pub fn select_caller(weights: &[u32]) -> Vec<usize> {
    lowest_keys(weights, 2)
}

pub fn middle_binding_negative(values: &mut [usize], at: usize) {
    let (_, middle, _) = values.select_nth_unstable_by(at, |a, b| a.cmp(b));
    *middle += 1;
}

pub fn computed_owner_negative(values: &mut [usize], at: usize) {
    let (lowest, _, _) = (&mut values[..]).select_nth_unstable_by(at, |a, b| a.cmp(b));
    lowest.sort_unstable();
}

fn compare_ids(a: &usize, b: &usize) -> std::cmp::Ordering {
    a.cmp(b)
}

pub fn opaque_comparator_negative(values: &mut [usize], at: usize) {
    let (_lowest, _, _) = values.select_nth_unstable_by(at, compare_ids);
}

pub fn effectful_capture_negative(values: &mut [usize], at: usize) {
    use std::cell::Cell;
    let hits = Cell::new(0usize);
    let (_lowest, _, _) = values.select_nth_unstable_by(at, |a, b| {
        hits.set(hits.get() + 1);
        a.cmp(b)
    });
}
'''

ORACLE = r'''
fn u32s(values: &[u32]) -> String {
    values.iter().map(|value| format!("{value}u32")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}select nth window\u{22} {{");
    let weights = [50u32, 10, 40, 20, 30];
    println!("    let weights: Vec<u32> = [{}]", u32s(&weights));
    for (case, count) in [0usize, 1, 3, 5, 6].into_iter().enumerate() {
        let actual = lowest_keys(&weights, count);
        println!("    let out{case} = lowest_keys(weights, {count}u64)");
        println!("    assert out{case}.len() == {}u64", actual.len());
        for (index, value) in actual.iter().enumerate() {
            println!("    assert out{case}[{index}] == {value}u64");
        }
    }
    let actual = select_caller(&weights);
    println!("    let callerout = select_caller(weights)");
    println!("    assert callerout.len() == {}u64", actual.len());
    for (index, value) in actual.iter().enumerate() {
        println!("    assert callerout[{index}] == {value}u64");
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "select-nth-window"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class SelectNthWindow(unittest.TestCase):
    def test_select_nth_windows_match_rust(self):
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
            for name in ["lowest_keys", "select_caller"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["middle_binding_negative"]["todo"], "mutable select tuple")
            self.assertEqual(items["computed_owner_negative"]["todo"], "computed mutable select owner")
            self.assertEqual(items["opaque_comparator_negative"]["todo"], "select comparator")
            self.assertEqual(items["effectful_capture_negative"]["todo"], "select comparator")

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "select_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "select_test.blood", "--engine", "native", "--db", root / "native.db"],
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
