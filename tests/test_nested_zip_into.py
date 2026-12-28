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
            self.assertIsNotNone(functions["nested_rev"]["todo"])
            self.assertIsNone(functions["widen"]["todo"])
            self.assertIsNone(functions["widen_u32"]["todo"])
            self.assertIsNone(functions["owned_widths"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["widen__u32"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("(baItem4).to_u64()", blood)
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
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
