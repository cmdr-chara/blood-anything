"""Mutable zips through proven whole-Vec Deref/DerefMut implementations."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
use std::ops::{Deref, DerefMut};

pub struct Buf<T> {
    pub data: Vec<T>,
}

impl<T> Deref for Buf<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data }
}

impl<T> DerefMut for Buf<T> {
    fn deref_mut(&mut self) -> &mut [T] { &mut self.data }
}

pub fn zip_copy<T: Copy>(input: &[T], output: &mut Buf<T>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = *x);
}

pub fn zip_rebound<'a>(mut input: &'a [u8], other: &'a [u8], output: &mut Buf<u8>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| {
        input = other;
        *o = *x;
    });
}

pub fn zip_copy_buf<T: Copy>(input: &Buf<T>, output: &mut Buf<T>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = *x);
}

pub fn zip_float(input: &Buf<f64>, output: &mut Buf<f64>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, v)| {
        *o = v.sqrt().clamp(0.0, 255.0).ceil();
    });
}

pub fn zip_count(input: &Buf<u8>, output: &mut Buf<u8>, count: &mut u8) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| {
        *count += 1;
        *o = *x + *count;
    });
}

pub fn zip_overflow(input: &Buf<u8>, output: &mut Buf<u8>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = *x + 100);
}

pub fn caller_u8(input: &[u8], output: &mut Buf<u8>) {
    zip_copy(input, output);
}

pub fn caller_u16(input: &Buf<u16>, output: &mut Buf<u16>) {
    zip_copy_buf(input, output);
}

pub struct Offset {
    pub data: Vec<u8>,
}
impl Deref for Offset {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.data[1..] }
}
impl DerefMut for Offset {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.data[1..] }
}
pub fn offset_zip(input: &[u8], output: &mut Offset) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = *x);
}

pub struct Selected {
    pub left: Vec<u8>,
    pub right: Vec<u8>,
    pub use_left: bool,
}
impl Deref for Selected {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        if self.use_left { &self.left } else { &self.right }
    }
}
impl DerefMut for Selected {
    fn deref_mut(&mut self) -> &mut [u8] {
        if self.use_left { &mut self.left } else { &mut self.right }
    }
}
pub fn selected_zip(input: &[u8], output: &mut Selected) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = *x);
}

pub trait PureInc {
    fn inc(&self) -> u8;
}
impl PureInc for u8 {
    fn inc(&self) -> u8 { self + 1 }
}
pub fn trait_method_zip(input: &[u8], output: &mut Buf<u8>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| *o = x.inc());
}

pub fn escaped_zip<'a>(input: &'a [u8], output: &mut Buf<u8>, store: &mut Vec<&'a u8>) {
    output.iter_mut().zip(input.iter()).for_each(|(o, x)| {
        *o = *x;
        store.push(x);
    });
}

pub fn temporary_zip(output: &mut Buf<u8>) {
    output.iter_mut().zip(vec![1u8, 2].iter()).for_each(|(o, x)| *o = *x);
}
"""

ORACLE = r"""
fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ")
}
fn blood_u16s(values: &[u16]) -> String {
    values.iter().map(|v| format!("{v}u16")).collect::<Vec<_>>().join(", ")
}
fn blood_f64s(values: &[f64]) -> String {
    values.iter().map(|v| format!("{v:?}f64")).collect::<Vec<_>>().join(", ")
}
fn blood_buf_u8(values: &[u8]) -> String {
    format!("Buf {{ data: {{ let v: Vec<u8> = [{}]; v }} }}", blood_u8s(values))
}
fn blood_buf_u16(values: &[u16]) -> String {
    format!("Buf {{ data: {{ let v: Vec<u16> = [{}]; v }} }}", blood_u16s(values))
}
fn blood_buf_f64(values: &[f64]) -> String {
    format!("Buf {{ data: {{ let v: Vec<f64> = [{}]; v }} }}", blood_f64s(values))
}
fn assert_buf_u8(out: &derefzip::Buf<u8>, prefix: &str) {
    println!("    assert {prefix}.data.len() == {}u64", out.data.len());
    for (i, value) in out.data.iter().enumerate() {
        println!("    assert {prefix}.data[{i}] == {value}u8");
    }
}
fn assert_buf_u16(out: &derefzip::Buf<u16>, prefix: &str) {
    println!("    assert {prefix}.data.len() == {}u64", out.data.len());
    for (i, value) in out.data.iter().enumerate() {
        println!("    assert {prefix}.data[{i}] == {value}u16");
    }
}
fn assert_buf_f64(out: &derefzip::Buf<f64>, prefix: &str) {
    println!("    assert {prefix}.data.len() == {}u64", out.data.len());
    for (i, value) in out.data.iter().enumerate() {
        println!("    assert {prefix}.data[{i}] == {value:?}f64");
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}overloaded deref mutable zip\u{22} {{");
    for (input, initial) in [
        (vec![3u8, 4, 5], vec![0u8, 0, 0]),
        (vec![7u8, 8], vec![1u8, 2, 3, 4]),
        (vec![9u8, 10, 11, 12], vec![5u8, 6]),
    ] {
        let mut rust = derefzip::Buf { data: initial.clone() };
        derefzip::zip_copy(&input, &mut rust);
        let input_b = blood_u8s(&input);
        let init_b = blood_buf_u8(&initial);
        println!("    let input: [u8] = [{input_b}]");
        println!("    let direct_out = {init_b}");
        println!("    zip_copy<u8>(input, mut direct_out)");
        assert_buf_u8(&rust, "direct_out");
        println!("    let instanced_out = {init_b}");
        println!("    zip_copy__u8(input, mut instanced_out)");
        assert_buf_u8(&rust, "instanced_out");
        let mut called = derefzip::Buf { data: initial.clone() };
        derefzip::caller_u8(&input, &mut called);
        assert_eq!(called.data, rust.data);
        println!("    let caller_out = {init_b}");
        println!("    caller_u8(input, mut caller_out)");
        assert_buf_u8(&called, "caller_out");
    }

    let input16 = vec![300u16, 400, 65535];
    let initial16 = vec![1u16, 2, 3, 4];
    let mut rust16 = derefzip::Buf { data: initial16.clone() };
    derefzip::zip_copy_buf(&derefzip::Buf { data: input16.clone() }, &mut rust16);
    println!("    let input16 = {}", blood_buf_u16(&input16));
    println!("    let direct16 = {}", blood_buf_u16(&initial16));
    println!("    zip_copy_buf<u16>(input16, mut direct16)");
    assert_buf_u16(&rust16, "direct16");
    println!("    let instanced16 = {}", blood_buf_u16(&initial16));
    println!("    zip_copy_buf__u16(input16, mut instanced16)");
    assert_buf_u16(&rust16, "instanced16");
    let mut caller16 = derefzip::Buf { data: initial16.clone() };
    derefzip::caller_u16(&derefzip::Buf { data: input16.clone() }, &mut caller16);
    println!("    let caller16 = {}", blood_buf_u16(&initial16));
    println!("    caller_u16(input16, mut caller16)");
    assert_buf_u16(&caller16, "caller16");

    let inputf = vec![0.0f64, 1.0, 4.0, 260.0, 2.25];
    let initialf = vec![9.0f64, 9.0, 9.0, 9.0, 9.0];
    let mut rustf = derefzip::Buf { data: initialf.clone() };
    derefzip::zip_float(&derefzip::Buf { data: inputf.clone() }, &mut rustf);
    println!("    let inputf = {}", blood_buf_f64(&inputf));
    println!("    let outf = {}", blood_buf_f64(&initialf));
    println!("    zip_float(inputf, mut outf)");
    assert_buf_f64(&rustf, "outf");
    let count_input = vec![10u8, 20, 30];
    let count_initial = vec![0u8, 0];
    let mut count_out = derefzip::Buf { data: count_initial.clone() };
    let mut count = 0u8;
    derefzip::zip_count(&derefzip::Buf { data: count_input.clone() }, &mut count_out, &mut count);
    println!("    let count_input = {}", blood_buf_u8(&count_input));
    println!("    let count_out = {}", blood_buf_u8(&count_initial));
    println!("    let count_value: u8 = 0u8");
    println!("    zip_count(count_input, mut count_out, mut count_value)");
    assert_buf_u8(&count_out, "count_out");
    println!("    assert count_value == {count}u8");
    let mut rebound = derefzip::Buf { data: count_initial.clone() };
    derefzip::zip_rebound(&count_input, &[42], &mut rebound);
    println!("    let rebound = {}", blood_buf_u8(&count_initial));
    println!("    zip_rebound(count_input.data[..], [42u8], mut rebound)");
    assert_buf_u8(&rebound, "rebound");
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OverloadedDerefZip(unittest.TestCase):
    def test_zip_write_through_and_conservative_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "derefzip"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "zip_copy",
                "zip_copy_buf",
                "zip_float",
                "zip_count",
                "zip_rebound",
                "zip_overflow",
                "caller_u8",
                "caller_u16",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in [
                "offset_zip",
                "selected_zip",
                "trait_method_zip",
                "escaped_zip",
                "temporary_zip",
            ]:
                self.assertIsNotNone(items[name]["todo"], (name, items[name]["todo"]))
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIn("zip_copy__u8", instances)
            self.assertIsNone(instances["zip_copy__u8"]["todo"])
            self.assertIn("zip_copy_buf__u16", instances)
            self.assertIsNone(instances["zip_copy_buf__u16"]["todo"])

            (port / "deref_zip_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "deref_zip_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "deref_zip_trap_test.blood").write_text("""namespace baport
test "zip arithmetic overflow traps" {
    let input = Buf { data: { let v: Vec<u8> = [100u8, 200u8]; v } }
    let output = Buf { data: { let v: Vec<u8> = [0u8, 0u8]; v } }
    zip_overflow(input, mut output)
}
""")
            trapped = subprocess.run(
                ["blood", "test", "deref_zip_trap_test.blood", "--engine", "native", "--db", root / "trap.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            trap_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, trap_output)
            self.assertIn("blood trap: integer_overflow in baport:baport.zip_overflow", trap_output)


if __name__ == "__main__":
    unittest.main()
