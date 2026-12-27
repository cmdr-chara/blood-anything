"""Differential tests for write-through iteration over checked partial slices."""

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
#[derive(Clone, Copy)]
pub struct Pair(pub u32, pub u32);

pub fn fill_copy<T: Copy>(data: &mut [T], end: usize, value: T) {
    for x in &mut data[..end] {
        *x = value;
    }
}

pub fn fill_parts(data: &mut [u32], cut: usize, first: u32, last: u32) {
    for x in &mut data[..cut] { *x = first; }
    for x in &mut data[cut..] { *x = last; }
}

pub fn zip_parts(data: &mut [u32], rhs: &[u32], cut: usize) {
    for (x, y) in data[..cut].iter_mut().zip(&rhs[1..]) {
        *x += *y;
    }
}

pub fn zip_right_parts(data: &mut [u32], rhs: &[u32], cut: usize) {
    for (y, x) in rhs[..cut].iter().zip(data[1..].iter_mut()) {
        *x += *y;
    }
}

fn mark(log: &mut [u32], at: usize, value: u32) -> usize {
    log[at] = value;
    at
}

pub fn zip_right_order(data: &mut [u32], rhs: &[u32], log: &mut [u32]) {
    for (y, x) in rhs[..mark(log, 0, 1)].iter().zip(data[mark(log, 1, 2)..].iter_mut()) {
        *x += *y;
    }
}

pub fn inclusive_negative(data: &mut [u32]) {
    for x in &mut data[..=2] {
        *x = 1;
    }
}
'''

ORACLE = r'''
fn u32s(values: &[u32]) -> String {
    values.iter().map(|value| format!("{value}u32")).collect::<Vec<_>>().join(", ")
}
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u64s(values: &[u64]) -> String {
    values.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}partial mutable iteration\u{22} {{");

    let input8 = [1u8, 2, 3, 4];
    let mut generic8 = input8;
    fill_copy(&mut generic8, 3, 9u8);
    println!("    let generic8: Vec<u8> = [{}]", u8s(&input8));
    println!("    fill_copy<u8>(mut generic8[..], 3u64, 9u8)");
    for (index, value) in generic8.iter().enumerate() {
        println!("    assert generic8[{index}] == {value}u8");
    }

    let input_pair = [Pair(1, 2), Pair(3, 4)];
    let mut generic_pair = input_pair;
    fill_copy(&mut generic_pair, 2, Pair(7, 8));
    println!("    let genericpair: Vec<Pair> = [Pair {{ field0: 1u32, field1: 2u32 }}, Pair {{ field0: 3u32, field1: 4u32 }}]");
    println!("    fill_copy<Pair>(mut genericpair[..], 2u64, Pair {{ field0: 7u32, field1: 8u32 }})");
    for (index, value) in generic_pair.iter().enumerate() {
        println!("    assert genericpair[{index}].field0 == {}u32", value.0);
        println!("    assert genericpair[{index}].field1 == {}u32", value.1);
    }

    let input64 = [5u64, 6, 7];
    let mut generic64 = input64;
    fill_copy(&mut generic64, 2, 11u64);
    println!("    let generic64: Vec<u64> = [{}]", u64s(&input64));
    println!("    fill_copy<u64>(mut generic64[..], 2u64, 11u64)");
    for (index, value) in generic64.iter().enumerate() {
        println!("    assert generic64[{index}] == {value}u64");
    }

    for (case, input, cut, first, last) in [
        (0usize, vec![1u32, 2, 3, 4, 5], 2usize, 7u32, 13u32),
        (1, vec![1u32, 2, 3], 0, 7, 13),
        (2, vec![1u32, 2, 3], 3, 7, 13),
    ] {
        let mut actual = input.clone();
        fill_parts(&mut actual, cut, first, last);
        println!("    let parts{case}: Vec<u32> = [{}]", u32s(&input));
        println!("    fill_parts(mut parts{case}[..], {cut}u64, {first}u32, {last}u32)");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert parts{case}[{index}] == {value}u32");
        }
    }

    let zip_input = vec![10u32, 20, 30, 40];
    let zip_rhs = vec![0u32, 1, 2, 3, 4];
    let mut zipped = zip_input.clone();
    zip_parts(&mut zipped, &zip_rhs, 3);
    println!("    let zipped: Vec<u32> = [{}]", u32s(&zip_input));
    println!("    zip_parts(mut zipped[..], [{}], 3u64)", u32s(&zip_rhs));
    for (index, value) in zipped.iter().enumerate() {
        println!("    assert zipped[{index}] == {value}u32");
    }

    let right_input = vec![10u32, 20, 30, 40];
    let right_rhs = vec![1u32, 2, 3];
    let mut right = right_input.clone();
    zip_right_parts(&mut right, &right_rhs, 2);
    println!("    let right: Vec<u32> = [{}]", u32s(&right_input));
    println!("    zip_right_parts(mut right[..], [{}], 2u64)", u32s(&right_rhs));
    for (index, value) in right.iter().enumerate() {
        println!("    assert right[{index}] == {value}u32");
    }
    let order_input = vec![10u32, 20, 30, 40];
    let order_rhs = vec![1u32, 2, 3];
    let mut ordered = order_input.clone();
    let mut log = [0u32, 0];
    zip_right_order(&mut ordered, &order_rhs, &mut log);
    println!("    let ordered: Vec<u32> = [{}]", u32s(&order_input));
    println!("    let orderlog: Vec<u32> = [0u32, 0u32]");
    println!("    zip_right_order(mut ordered[..], [{}], mut orderlog[..])", u32s(&order_rhs));
    for (index, value) in ordered.iter().enumerate() {
        println!("    assert ordered[{index}] == {value}u32");
    }
    for (index, value) in log.iter().enumerate() {
        println!("    assert orderlog[{index}] == {value}u32");
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "partial-mutable-iteration"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class PartialMutableIteration(unittest.TestCase):
    def test_partial_mutable_iteration_matches_rust(self):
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
            for name in ["fill_copy", "fill_parts", "zip_parts", "zip_right_parts", "zip_right_order"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["inclusive_negative"]["todo"], "mutable iteration over partial slice")

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "partial_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "partial_test.blood", "--engine", "native", "--db", root / "native.db"],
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
