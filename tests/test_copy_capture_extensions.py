"""Copy-capture sort comparators and parametric Copy slice cursors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, installed

PROBE = r"""
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Pair<T> { pub x: T, pub y: T }

pub fn sort_copy_capture<T: Copy + Ord>(mut input: Vec<Pair<T>>, pivot: Pair<T>) -> Vec<Pair<T>> {
    input.sort_by(move |a, b| (a.x < pivot.x).cmp(&(b.x < pivot.x)));
    input
}

pub fn count_slice_copy<T: Copy + Ord>(input: &[Pair<T>], low: T) -> usize {
    let mut total = 0;
    for item in input { if item.x >= low { total += 1; } }
    total
}

pub fn manual_slice_copy<T: Copy + Ord>(input: &[Pair<T>], low: T) -> usize {
    let mut iter = input.iter();
    let mut total = 0;
    while let Some(item) = iter.next() {
        if item.x >= low { total += 1; }
    }
    total
}

pub fn manual_slice_noncopy(input: &[String]) -> usize {
    let mut iter = input.iter();
    let mut total = 0;
    while let Some(item) = iter.next() { total += item.len(); }
    total
}

pub fn sort_noncopy_capture(input: &mut Vec<u32>, keys: Vec<u32>) {
    input.sort_by(move |a,b| keys[*a as usize].cmp(&keys[*b as usize]));
}

pub fn sort_cell_capture(input: &mut Vec<u32>, key: Cell<u32>) {
    input.sort_by(move |a,b| (a ^ key.get()).cmp(&(b ^ key.get())));
}
"""

ORACLE_MAIN = r'''
use copyprobe::{Pair, count_slice_copy, manual_slice_copy, sort_copy_capture};

fn pairs(values: &[(u32, u32)]) -> Vec<Pair<u32>> {
    values.iter().map(|&(x, y)| Pair { x, y }).collect()
}
fn show(name: &str, values: Vec<Pair<u32>>) {
    print!("{name}");
    for p in values { print!(" {}:{}", p.x, p.y); }
    println!();
}
fn main() {
    println!("namespace baport");
    println!("test \"copy capture extensions\" {{");
    // Sorted output must match Rust exactly, including ordering of equals.
    let data = [(3u32, 0u32), (1, 1), (2, 2), (1, 3), (4, 4), (2, 0), (0, 5)];
    for (case, pivot_x) in [(0usize, 0u32), (1, 2), (2, 9)] {
        let input = pairs(&data);
        let out = sort_copy_capture(input.clone(), Pair { x: pivot_x, y: 0 });
        let flat_in = input.iter().map(|p| format!("Pair<u32> {{ x: {}u32, y: {}u32 }}", p.x, p.y)).collect::<Vec<_>>().join(", ");
        println!("    let input{case}: Vec<Pair<u32>> = [{flat_in}]");
        println!("    let out{case} = sort_copy_capture<u32>(move input{case}, Pair<u32> {{ x: {pivot_x}u32, y: 0u32 }})");
        println!("    assert out{case}.len() == {}u64", out.len());
        for (i, p) in out.iter().enumerate() {
            println!("    assert out{case}[{i}].x == {}u32", p.x);
            println!("    assert out{case}[{i}].y == {}u32", p.y);
        }
        let _ = show;
        let _ = &out;
    }
    for (case, low) in [(0usize, 0u32), (1, 2), (2, 5)] {
        let input = pairs(&data);
        let c1 = count_slice_copy(&input, low);
        let c2 = manual_slice_copy(&input, low);
        let flat_in = input.iter().map(|p| format!("Pair<u32> {{ x: {}u32, y: {}u32 }}", p.x, p.y)).collect::<Vec<_>>().join(", ");
        println!("    let slicein{case}: Vec<Pair<u32>> = [{flat_in}]");
        println!("    assert count_slice_copy<u32>(slicein{case}[0..], {low}u32) == {c1}u64");
        println!("    assert manual_slice_copy<u32>(slicein{case}[0..], {low}u32) == {c2}u64");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and cargo")
class CopyCaptureExtensions(unittest.TestCase):
    def test_copy_captures_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "copyprobe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname = "copyprobe"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (probe / "src/lib.rs").write_text(PROBE)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, probe / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for positive in ["sort_copy_capture", "count_slice_copy", "manual_slice_copy"]:
                self.assertIsNone(items[positive]["todo"], items[positive]["todo"])
            negatives = {
                "sort_noncopy_capture": "sort comparator captures",
                "manual_slice_noncopy": "method core::slice",
                "sort_cell_capture": "sort comparator captures",
            }
            for name, cause in negatives.items():
                self.assertIsNotNone(items[name]["todo"], name)
                self.assertIn(cause, items[name]["todo"], name)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "copy-capture-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
copyprobe = {{ path = {json.dumps(str(probe))} }}
''')
            (root / "src/main.rs").write_text(ORACLE_MAIN)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("assert ", oracle.stdout)

            (port / "copy_capture_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", "copy_capture_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
