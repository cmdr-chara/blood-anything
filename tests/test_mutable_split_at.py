"""Differential tests for symbolic mutable split_at_mut windows."""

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

pub fn split_fill_copy<T: Copy>(data: &mut [T], at: usize, left: T, right: T) {
    let (head, tail) = data.split_at_mut(at);
    for x in head { *x = left; }
    for x in tail { *x = right; }
}

pub fn fill_u8_caller(data: &mut [u8]) {
    split_fill_copy(data, 1, 3u8, 4u8);
}

pub fn nested_zip(data: &mut [u32], cut: usize, height: u32) {
    let (head, rest) = data.split_at_mut(cut);
    let (middle, tail) = rest.split_at_mut(height as usize);
    for (y, b) in (0..height).zip(middle) {
        *b += y;
    }
    if head.len() > 0 { head[0] = 100; }
    if tail.len() > 0 { tail[0] = 200; }
}

fn mark(log: &mut [u32], at: usize, value: u32) -> usize {
    log[at] = value;
    at
}

pub fn split_order(data: &mut [u32], log: &mut [u32]) {
    let (left, right) = data.split_at_mut(mark(log, 0, 2));
    if left.len() > 0 { left[0] = 7; }
    if right.len() > 0 { right[0] = 9; }
}

pub fn both_split_zip(data: &mut [u32], at: usize) {
    let (left, right) = data.split_at_mut(at);
    for (x, y) in left.iter_mut().zip(right.iter_mut()) {
        *x += *y;
    }
}

pub fn reverse_fill_copy<T: Copy>(data: &mut [T], at: usize, left: T, right: T) {
    let (head, tail) = data.split_at_mut(at);
    head.iter_mut().rev().for_each(|x| *x = left);
    tail.iter_mut().rev().for_each(|x| *x = right);
}

pub fn forward_fill_copy<T: Copy>(data: &mut [T], at: usize, left: T, right: T) {
    let (head, tail) = data.split_at_mut(at);
    head.iter_mut().for_each(|x| *x = left);
    tail.iter_mut().for_each(|x| *x = right);
}

pub fn reverse_fill_u8_caller(data: &mut [u8]) {
    reverse_fill_copy(data, 1, 3u8, 4u8);
}

pub fn reverse_weight(data: &mut [u32], at: usize) -> u32 {
    let (head, _) = data.split_at_mut(at);
    let mut out = 0u32;
    head.iter_mut().rev().for_each(|x| {
        out = out * 10 + *x;
    });
    out
}

pub fn computed_negative(data: &mut [u32], at: usize) {
    let (left, _right) = (&mut data[..]).split_at_mut(at);
    left[0] = 1;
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
    println!("test \u{22}mutable split at\u{22} {{");

    let input8 = [1u8, 2, 3, 4];
    let mut actual8 = input8;
    split_fill_copy(&mut actual8, 2, 7u8, 9u8);
    println!("    let generic8: Vec<u8> = [{}]", u8s(&input8));
    println!("    split_fill_copy<u8>(mut generic8[..], 2u64, 7u8, 9u8)");
    for (index, value) in actual8.iter().enumerate() {
        println!("    assert generic8[{index}] == {value}u8");
    }

    let input64 = [5u64, 6, 7];
    let mut actual64 = input64;
    split_fill_copy(&mut actual64, 1, 11u64, 13u64);
    println!("    let generic64: Vec<u64> = [{}]", u64s(&input64));
    println!("    split_fill_copy<u64>(mut generic64[..], 1u64, 11u64, 13u64)");
    for (index, value) in actual64.iter().enumerate() {
        println!("    assert generic64[{index}] == {value}u64");
    }

    let input_pair = [Pair(1, 2), Pair(3, 4)];
    let mut actual_pair = input_pair;
    split_fill_copy(&mut actual_pair, 1, Pair(7, 8), Pair(9, 10));
    println!("    let genericpair: Vec<Pair> = [Pair {{ field0: 1u32, field1: 2u32 }}, Pair {{ field0: 3u32, field1: 4u32 }}]");
    println!("    split_fill_copy<Pair>(mut genericpair[..], 1u64, Pair {{ field0: 7u32, field1: 8u32 }}, Pair {{ field0: 9u32, field1: 10u32 }})");
    for (index, value) in actual_pair.iter().enumerate() {
        println!("    assert genericpair[{index}].field0 == {}u32", value.0);
        println!("    assert genericpair[{index}].field1 == {}u32", value.1);
    }

    let caller_input = [1u8, 2, 3];
    let mut caller = caller_input;
    fill_u8_caller(&mut caller);
    println!("    let caller: Vec<u8> = [{}]", u8s(&caller_input));
    println!("    fill_u8_caller(mut caller[..])");
    for (index, value) in caller.iter().enumerate() {
        println!("    assert caller[{index}] == {value}u8");
    }

    for (case, input, cut, height) in [
        (0usize, vec![1u32, 2, 3, 4, 5, 6], 2usize, 3u32),
        (1, vec![1u32, 2, 3], 0, 2),
        (2, vec![1u32, 2], 2, 0),
    ] {
        let mut actual = input.clone();
        nested_zip(&mut actual, cut, height);
        println!("    let nested{case}: Vec<u32> = [{}]", u32s(&input));
        println!("    nested_zip(mut nested{case}[..], {cut}u64, {height}u32)");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert nested{case}[{index}] == {value}u32");
        }
    }

    let order_input = vec![1u32, 2, 3, 4];
    let mut ordered = order_input.clone();
    let mut log = [0u32, 0];
    split_order(&mut ordered, &mut log);
    println!("    let ordered: Vec<u32> = [{}]", u32s(&order_input));
    println!("    let orderlog: Vec<u32> = [0u32, 0u32]");
    println!("    split_order(mut ordered[..], mut orderlog[..])");
    for (index, value) in ordered.iter().enumerate() {
        println!("    assert ordered[{index}] == {value}u32");
    }
    for (index, value) in log.iter().enumerate() {
        println!("    assert orderlog[{index}] == {value}u32");
    }

    for (case, input, at) in [
        (0usize, vec![1u32, 2, 3, 4], 2usize),
        (1, vec![1u32, 2, 3], 1),
    ] {
        let mut actual = input.clone();
        both_split_zip(&mut actual, at);
        println!("    let both{case}: Vec<u32> = [{}]", u32s(&input));
        println!("    both_split_zip(mut both{case}[..], {at}u64)");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert both{case}[{index}] == {value}u32");
        }
    }

    let reverse_input8 = [1u8, 2, 3, 4];
    let mut reverse_actual8 = reverse_input8;
    reverse_fill_copy(&mut reverse_actual8, 2, 7u8, 9u8);
    println!("    let reverse8: Vec<u8> = [{}]", u8s(&reverse_input8));
    println!("    reverse_fill_copy<u8>(mut reverse8[..], 2u64, 7u8, 9u8)");
    for (index, value) in reverse_actual8.iter().enumerate() {
        println!("    assert reverse8[{index}] == {value}u8");
    }
    let reverse_spec_input = [2u8, 4, 6];
    let mut reverse_spec_actual = reverse_spec_input;
    reverse_fill_copy(&mut reverse_spec_actual, 1, 8u8, 10u8);
    println!("    let reversespec: Vec<u8> = [{}]", u8s(&reverse_spec_input));
    println!("    reverse_fill_copy__u8(mut reversespec[..], 1u64, 8u8, 10u8)");
    for (index, value) in reverse_spec_actual.iter().enumerate() {
        println!("    assert reversespec[{index}] == {value}u8");
    }

    let reverse_input64 = [5u64, 6, 7];
    let mut reverse_actual64 = reverse_input64;
    reverse_fill_copy(&mut reverse_actual64, 1, 11u64, 13u64);
    println!("    let reverse64: Vec<u64> = [{}]", u64s(&reverse_input64));
    println!("    reverse_fill_copy<u64>(mut reverse64[..], 1u64, 11u64, 13u64)");
    for (index, value) in reverse_actual64.iter().enumerate() {
        println!("    assert reverse64[{index}] == {value}u64");
    }

    let forward_input = [1u8, 2, 3];
    let mut forward_actual = forward_input;
    forward_fill_copy(&mut forward_actual, 1, 5u8, 6u8);
    println!("    let forwardfill: Vec<u8> = [{}]", u8s(&forward_input));
    println!("    forward_fill_copy<u8>(mut forwardfill[..], 1u64, 5u8, 6u8)");
    for (index, value) in forward_actual.iter().enumerate() {
        println!("    assert forwardfill[{index}] == {value}u8");
    }

    let reverse_caller_input = [1u8, 2, 3];
    let mut reverse_caller_actual = reverse_caller_input;
    reverse_fill_u8_caller(&mut reverse_caller_actual);
    println!("    let reversecaller: Vec<u8> = [{}]", u8s(&reverse_caller_input));
    println!("    reverse_fill_u8_caller(mut reversecaller[..])");
    for (index, value) in reverse_caller_actual.iter().enumerate() {
        println!("    assert reversecaller[{index}] == {value}u8");
    }

    for (case, input, at) in [
        (0usize, vec![1u32, 2, 3, 4], 3usize),
        (1, vec![1u32, 2, 3, 4], 0),
        (2, vec![1u32, 2, 3, 4], 4),
    ] {
        let mut actual = input.clone();
        let value = reverse_weight(&mut actual, at);
        println!("    let weight{case}: Vec<u32> = [{}]", u32s(&input));
        println!("    assert reverse_weight(mut weight{case}[..], {at}u64) == {value}u32");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert weight{case}[{index}] == {value}u32");
        }
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "mutable-split-at"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class MutableSplitAt(unittest.TestCase):
    def test_split_at_mut_windows_match_rust(self):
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
            for name in [
                "split_fill_copy",
                "fill_u8_caller",
                "nested_zip",
                "split_order",
                "both_split_zip",
                "reverse_fill_copy",
                "forward_fill_copy",
                "reverse_fill_u8_caller",
                "reverse_weight",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["computed_negative"]["todo"], "computed mutable split owner")

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "split_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "split_test.blood", "--engine", "native", "--db", root / "native.db"],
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
