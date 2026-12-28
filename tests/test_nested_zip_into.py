"""Nested positional zip composition and monomorphized primitive Into callbacks."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

APP = r'''
pub fn nested_sum(a: &[u32], b: &[u32], c: &[u32]) -> u32 {
    let mut sum = 0u32;
    for ((x, y), z) in a.iter().zip(b.iter()).zip(c.iter()) {
        sum = sum.wrapping_mul(31).wrapping_add(x + y + z);
    }
    sum
}
pub fn nested_skip(a: &[u32], b: &[u32], c: &[u32]) -> u32 {
    let mut sum = 0u32;
    for ((x, y), z) in a.iter().zip(b.iter()).zip(c.iter()).skip(1) {
        sum = sum.wrapping_mul(31).wrapping_add(x + y + z);
    }
    sum
}
pub fn nested_write(a: &[u32], b: &[u32], out: &mut [u32]) {
    for ((x, y), o) in a.iter().zip(b.iter()).zip(out.iter_mut()) {
        *o = x + y;
    }
}
pub fn nested_write_twice(a: &[u32], b: &[u32], out1: &mut [u32], out2: &mut [u32]) {
    for ((x, y), o) in a.iter().zip(b.iter()).zip(out1.iter_mut()) {
        *o = x + y;
    }
    for ((x, y), o) in b.iter().zip(a.iter()).zip(out2.iter_mut()) {
        *o = x * y;
    }
}
pub fn nested_rev(a: &[u32], b: &[u32], c: &[u32]) -> u32 {
    let mut sum = 0u32;
    for ((x, y), z) in a.iter().zip(b.iter()).zip(c.iter()).rev() {
        sum = sum.wrapping_mul(31).wrapping_add(x + y + z);
    }
    sum
}

pub fn nested_right(a: &[u32], b: &[u32], out: &mut [u32]) {
    for (o, (x, y)) in out.iter_mut().zip(a.iter().zip(b.iter())) {
        *o = x + y;
    }
}

pub fn cloned_zip(a: &[u32], b: &[u32]) -> u32 {
    let mut sum = 0u32;
    for (x, y) in a.iter().cloned().zip(b.iter()) {
        sum = sum.wrapping_add(x.wrapping_add(*y));
    }
    sum
}

pub fn nested_sum_caller_one(a: &[u32], b: &[u32], c: &[u32]) -> u32 {
    nested_sum(a, b, c)
}
pub fn nested_sum_caller_two(a: &[u32], b: &[u32], c: &[u32]) -> u32 {
    nested_sum_caller_one(a, b, c)
}
pub fn zip_left_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a.iter().map(|v| { log.push(*v); *v }).zip(b.iter()) {}
}
pub fn zip_right_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a.iter().zip(b.iter().map(|v| { log.push(*v); *v })) {}
}
pub fn zip_inspect_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a.iter().inspect(|v| log.push(**v)).zip(b.iter()) {}
}
pub fn zip_skip_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a.iter().map(|v| { log.push(*v); *v }).zip(b.iter()).skip(1) {}
}
pub fn zip_bare_right(a: &[u32], b: &[u32]) -> u32 {
    let mut sum = 0u32;
    for (x, y) in a.iter().zip(b) {
        sum += x + y;
    }
    sum
}
pub fn zip_bare_owned(a: &[u32], b: Vec<u32>) -> u32 {
    let mut sum = 0u32;
    for (x, y) in a.iter().zip(b) {
        sum += x + y;
    }
    sum
}
pub fn zip_order(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a
        .iter()
        .map(|v| { log.push(1000 + *v); *v })
        .zip(b.iter())
    {}
}
pub fn zip_order_caller_one(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    zip_order(a, b, log)
}
pub fn zip_order_caller_two(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    zip_order_caller_one(a, b, log)
}
pub fn nested_order(a: &[u32], b: &[u32], c: &[u32], log: &mut Vec<u32>) {
    for ((_x, _y), _z) in a
        .iter()
        .map(|v| { log.push(1000 + *v); *v })
        .zip(b.iter())
        .zip(c.iter())
    {}
}
pub fn zip_order_skip(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a
        .iter()
        .map(|v| { log.push(1000 + *v); *v })
        .zip(b.iter())
        .skip(1)
    {}
}
pub fn zip_lazy_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    let zipped_left = a.iter().map(|v| { log.push(*v); *v });
    for (_x, _y) in zipped_left.zip(b.iter()) {}
}
pub fn zip_lazy_rev_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    let reversed_left = a.iter().rev().map(|v| { log.push(*v); *v });
    for (_x, _y) in reversed_left.zip(b.iter()) {}
}
pub fn zip_rev_log(a: &[u32], b: &[u32], log: &mut Vec<u32>) {
    for (_x, _y) in a.iter().map(|v| { log.push(*v); *v }).zip(b.iter()).rev() {}
}
pub fn zip_left_panic(a: &[u32], b: &[u32]) {
    for (_x, _y) in a.iter().map(|v| if *v == 9 { panic!("extra poll") } else { *v }).zip(b.iter()) {}
}
pub fn zip_left_panic_break(a: &[u32], b: &[u32]) {
    for (_x, _y) in a.iter().map(|v| if *v == 9 { panic!("extra poll") } else { *v }).zip(b.iter()) {
        break;
    }
}
pub fn zip_inspect_panic(a: &[u32], b: &[u32]) {
    for (_x, _y) in a.iter().inspect(|v| if **v == 9 { panic!("extra poll") }).zip(b.iter()) {}
}
pub fn nested_right_vec(a: &[Vec<u8>], b: &[Vec<u8>], out: &mut [usize]) {
    for (o, (x, y)) in out.iter_mut().zip(a.iter().zip(b.iter())) {
        *o = x.len() + y.len();
    }
}

pub fn widen<M: Into<u64> + Copy>(items: &[M]) -> Vec<u64> {
    items.iter().copied().map(Into::into).collect()
}
pub fn widen_u32(items: &[u32]) -> Vec<u64> { widen(items) }
pub fn widen_i8(items: &[i8]) -> Vec<i64> {
    items.iter().copied().map(Into::into).collect()
}
pub fn widen_bool(items: &[bool]) -> Vec<u64> {
    items.iter().copied().map(Into::into).collect()
}
use std::sync::atomic::{AtomicU64, Ordering};
pub static CLONES: AtomicU64 = AtomicU64::new(0);
#[derive(Copy)]
pub struct OddCopy(pub u8);
impl Clone for OddCopy {
    fn clone(&self) -> Self {
        CLONES.fetch_add(1, Ordering::Relaxed);
        OddCopy(self.0 + 100)
    }
}
impl From<OddCopy> for u64 {
    fn from(value: OddCopy) -> u64 { value.0 as u64 }
}
pub fn widen_odd(items: &[OddCopy]) -> Vec<u64> {
    items.iter().copied().map(Into::into).collect()
}
pub fn cloned_odd_zip(a: &[OddCopy], b: &[OddCopy]) -> u64 {
    let mut sum = 0u64;
    for (x, y) in a.iter().cloned().zip(b.iter()) {
        sum = sum.wrapping_add(x.0 as u64).wrapping_add(y.0 as u64);
    }
    sum
}

pub struct Owned(pub Vec<u8>);
impl From<Owned> for u64 {
    fn from(value: Owned) -> u64 { value.0.len() as u64 }
}
pub fn owned_widths(items: Vec<Owned>) -> Vec<u64> {
    items.into_iter().map(Into::into).collect()
}
'''

ORACLE = r'''
fn expect_nested(a: &[u32], b: &[u32], c: &[u32], want: u32, want_skip: u32) {
    assert_eq!(app::nested_sum(a, b, c), want);
    assert_eq!(app::nested_skip(a, b, c), want_skip);
}
fn main() {
    expect_nested(&[1,2,3,4], &[10,20,30], &[100,200], 0u32.wrapping_mul(31).wrapping_add(111).wrapping_mul(31).wrapping_add(222), 222);
    expect_nested(&[], &[10], &[100], 0, 0);
    expect_nested(&[1], &[], &[100], 0, 0);
    assert_eq!(app::widen_u32(&[1, u32::MAX]), vec![1u64, u32::MAX as u64]);
    assert_eq!(app::widen::<u32>(&[3]), vec![3u64]);
    assert_eq!(app::widen_i8(&[-2, 0, 127]), vec![-2i64, 0, 127]);
    assert_eq!(app::widen_bool(&[true, false]), vec![1u64, 0]);
    let mut out = [0u32, 0, 0];
    app::nested_write(&[1, 2], &[10, 20, 30], &mut out);
    assert_eq!(out, [11, 22, 0]);
    let mut first = [0u32, 0];
    let mut second = [0u32, 0];
    app::nested_write_twice(&[2, 3], &[4, 5], &mut first, &mut second);
    assert_eq!(first, [6, 8]);
    assert_eq!(second, [8, 15]);
    assert_eq!(app::widen_odd(&[app::OddCopy(3), app::OddCopy(255)]), vec![3u64, 255u64]);
    assert_eq!(app::CLONES.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(app::owned_widths(vec![app::Owned(vec![1, 2]), app::Owned(vec![])]), vec![2u64, 0]);
    let mut right_out = [0u32, 0, 0];
    app::nested_right(&[1, 2], &[10, 20, 30], &mut right_out);
    assert_eq!(right_out, [11, 22, 0]);
    assert_eq!(app::nested_sum_caller_two(&[1], &[2], &[3]), 6);
    assert_eq!(app::cloned_zip(&[1, 2], &[10, 20]), 33);
    assert_eq!(app::zip_bare_right(&[1, 2, 3], &[10, 20]), 33);
    assert_eq!(app::zip_bare_owned(&[1, 2, 3], vec![10, 20]), 33);
    let mut log = Vec::new();
    app::zip_left_log(&[1, 9], &[10], &mut log);
    assert_eq!(log, [1]);
    let mut log = Vec::new();
    app::zip_left_log(&[7], &[], &mut log);
    assert_eq!(log, []);
    let mut log = Vec::new();
    app::zip_right_log(&[1, 9], &[10], &mut log);
    assert_eq!(log, [10]);
    let mut log = Vec::new();
    app::zip_lazy_rev_log(&[1, 9], &[10], &mut log);
    assert_eq!(log, [9, 1]);
    let mut log = Vec::new();
    app::zip_inspect_log(&[1, 9], &[10], &mut log);
    assert_eq!(log, [1, 9]);
    let mut log = Vec::new();
    app::zip_skip_log(&[1, 2, 9], &[10, 11], &mut log);
    assert_eq!(log, [1, 2]);
    let mut log = Vec::new();
    app::zip_order_caller_two(&[1, 2, 9], &[10, 11], &mut log);
    assert_eq!(log, [1001, 1002]);
    let mut log = Vec::new();
    app::nested_order(&[1, 2], &[10, 11], &[20], &mut log);
    assert_eq!(log, [1001]);
    let mut log = Vec::new();
    app::zip_order_skip(&[1, 2, 9], &[10, 11], &mut log);
    assert_eq!(log, [1001, 1002]);
    let mut log = Vec::new();
    app::zip_rev_log(&[1, 9, 7], &[10, 11], &mut log);
    assert_eq!(log, [7, 9, 1]);
    assert!(std::panic::catch_unwind(|| app::zip_left_panic(&[1, 9], &[10])).is_ok());
    assert!(std::panic::catch_unwind(|| app::zip_left_panic(&[1, 9], &[10, 11])).is_err());
    assert!(std::panic::catch_unwind(|| app::zip_left_panic_break(&[1, 9], &[10, 11])).is_ok());
    assert!(std::panic::catch_unwind(|| app::zip_inspect_panic(&[1, 9], &[10])).is_err());
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class NestedZipInto(unittest.TestCase):
    def test_nested_zip_and_primitive_into(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(APP)
            (package / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["nested_sum"]["todo"])
            self.assertIsNone(functions["nested_skip"]["todo"])
            self.assertIsNone(functions["nested_write"]["todo"])
            self.assertIsNone(functions["nested_write_twice"]["todo"])
            self.assertIsNone(functions["nested_right"]["todo"])
            self.assertIsNone(functions["nested_sum_caller_one"]["todo"])
            self.assertIsNone(functions["nested_sum_caller_two"]["todo"])
            self.assertIsNone(functions["cloned_zip"]["todo"])
            self.assertIsNone(functions["zip_bare_right"]["todo"])
            self.assertIsNone(functions["zip_bare_owned"]["todo"])
            self.assertIsNotNone(functions["cloned_odd_zip"]["todo"])
            self.assertIsNotNone(functions["nested_rev"]["todo"])
            for positive in [
                "zip_left_log",
                "zip_right_log",
                "zip_skip_log",
                "zip_order",
                "zip_order_caller_one",
                "zip_order_caller_two",
                "nested_order",
                "zip_order_skip",
                "zip_left_panic",
                "zip_left_panic_break",
            ]:
                self.assertIsNone(functions[positive]["todo"], positive)
            for blocked in [
                "zip_inspect_log",
                "zip_inspect_panic",
                "zip_rev_log",
                "zip_lazy_log",
                "zip_lazy_rev_log",
                "nested_right_vec",
            ]:
                self.assertIsNotNone(functions[blocked]["todo"], blocked)
            self.assertIsNone(functions["widen"]["todo"])
            self.assertIsNone(functions["widen_u32"]["todo"])
            self.assertIsNone(functions["owned_widths"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["widen__u32"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("(baItem4).to_u64()", blood)
            left_body = blood.split("pub fn zip_left_log", 1)[1].split("\npub fn", 1)[0]
            right_body = blood.split("pub fn zip_right_log", 1)[1].split("\npub fn", 1)[0]
            nested_body = blood.split("pub fn nested_order", 1)[1].split("\npub fn", 1)[0]
            self.assertLess(left_body.index("log.push"), left_body.index("= b["))
            self.assertLess(right_body.index("= a["), right_body.index("log.push"))
            self.assertLess(nested_body.index("log.push"), nested_body.index("= b["))
            self.assertLess(nested_body.index("= b["), nested_body.index("= c["))
            blood += r'''
impl BaTrait_std_convert_Into<u64> for u32 {
    fn into_T(move arg0: Self) -> u64 { arg0.to_u64() }
}
'''
            (port / "port.blood").write_text(blood)
            (port / "nested_zip_test.blood").write_text(r'''namespace baport
fn nested_oracle(a: [u32], b: [u32], c: [u32]) -> u32 {
    let out: u32 = 0u32
    let n: u64 = if a.len() < b.len() { a.len() } else { b.len() }
    let count: u64 = if n < c.len() { n } else { c.len() }
    for i in 0..count {
        out = ((out * 31u32) + ((a[i] + b[i]) + c[i]))
    }
    out
}
test "nested zip and primitive into" {
    let a: [u32] = [1u32, 2u32, 3u32, 4u32]
    let b: [u32] = [10u32, 20u32, 30u32]
    let c: [u32] = [100u32, 200u32]
    assert nested_sum(a, b, c) == nested_oracle(a, b, c)
    assert nested_sum(a, b, c) == (((0u32 * 31u32) + 111u32) * 31u32) + 222u32
    assert nested_skip(a, b, c) == 222u32
    assert nested_sum([], [10u32], [100u32]) == 0u32
    assert nested_sum([1u32], [], [100u32]) == 0u32

    let write_out: Vec<u32> = [0u32, 0u32, 0u32]
    nested_write([1u32, 2u32], [10u32, 20u32, 30u32], mut write_out)
    assert write_out[0] == 11u32
    assert write_out[1] == 22u32
    assert write_out[2] == 0u32
    let first: Vec<u32> = [0u32, 0u32]
    let second: Vec<u32> = [0u32, 0u32]
    nested_write_twice([2u32, 3u32], [4u32, 5u32], mut first, mut second)
    assert first[0] == 6u32
    assert first[1] == 8u32
    assert second[0] == 8u32
    assert second[1] == 15u32
    let right_out: Vec<u32> = [0u32, 0u32, 0u32]
    nested_right([1u32, 2u32], [10u32, 20u32, 30u32], mut right_out)
    assert right_out[0] == 11u32
    assert right_out[1] == 22u32
    assert right_out[2] == 0u32
    assert nested_sum_caller_one([1u32], [2u32], [3u32]) == 6u32
    assert nested_sum_caller_two([1u32], [2u32], [3u32]) == 6u32
    assert cloned_zip([1u32, 2u32], [10u32, 20u32]) == 33u32
    assert zip_bare_right([1u32, 2u32, 3u32], [10u32, 20u32]) == 33u32
    assert zip_bare_owned([1u32, 2u32, 3u32], [10u32, 20u32]) == 33u32
    let left_effects: Vec<u32> = []
    zip_left_log([1u32, 9u32], [10u32], mut left_effects)
    assert left_effects.len() == 1u64
    assert left_effects[0] == 1u32
    let empty_effects: Vec<u32> = []
    zip_left_log([7u32], [], mut empty_effects)
    assert empty_effects.len() == 0u64
    let right_effects: Vec<u32> = []
    zip_right_log([1u32, 9u32], [10u32], mut right_effects)
    assert right_effects.len() == 1u64
    assert right_effects[0] == 10u32
    let skip_effects: Vec<u32> = []
    zip_skip_log([1u32, 2u32, 9u32], [10u32, 11u32], mut skip_effects)
    assert skip_effects.len() == 2u64
    assert skip_effects[0] == 1u32
    assert skip_effects[1] == 2u32
    let ordered_effects: Vec<u32> = []
    zip_order_caller_two([1u32, 2u32, 9u32], [10u32, 11u32], mut ordered_effects)
    assert ordered_effects.len() == 2u64
    assert ordered_effects[0] == 1001u32
    assert ordered_effects[1] == 1002u32
    let nested_effects: Vec<u32> = []
    nested_order([1u32, 2u32], [10u32, 11u32], [20u32], mut nested_effects)
    assert nested_effects.len() == 1u64
    assert nested_effects[0] == 1001u32
    zip_left_panic([1u32, 9u32], [10u32])
    zip_left_panic_break([1u32, 9u32], [10u32, 11u32])
    let widened = widen_u32([1u32, 4294967295u32])
    assert widened.len() == 2u64
    assert widened[0] == 1u64
    assert widened[1] == 4294967295u64
    let direct = widen<u32>([3u32])
    assert direct.len() == 1u64
    assert direct[0] == 3u64
    let signed = widen_i8([0i8 - 2i8, 0i8, 127i8])
    assert signed[0] == (0i64 - 2i64)
    assert signed[1] == 0i64
    assert signed[2] == 127i64
    let booleans = widen_bool([true, false])
    assert booleans[0] == 1u64
    assert booleans[1] == 0u64
    let odd = widen_odd([OddCopy { field0: 3u8 }, OddCopy { field0: 255u8 }])
    assert odd[0] == 3u64
    assert odd[1] == 255u64
    let owned = owned_widths([Owned { field0: [1u8, 2u8] }, Owned { field0: [] }])
    assert owned[0] == 2u64
    assert owned[1] == 0u64
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "nested_zip_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)
            (port / "nested_zip_panic_test.blood").write_text(r'''namespace baport
test "map panic happens on a produced pair" {
    zip_left_panic([1u32, 9u32], [10u32, 11u32])
}
''')
            panics = subprocess.run(["blood", "test", "nested_zip_panic_test.blood", "--engine", "native", "--db", root / "panic.db"], cwd=port, env=env, capture_output=True, text=True)
            panic_output = panics.stdout + panics.stderr
            self.assertNotEqual(panics.returncode, 0, panic_output)
            self.assertIn("blood trap: assertion_failed in baport:baport.zip_left_panic", panic_output)
            self.assertIn("failed=1", panic_output)

if __name__ == "__main__":
    unittest.main()
