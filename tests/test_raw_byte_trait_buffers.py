import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

MANIFEST = '''[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[workspace]
'''

LIB = r'''
use std::mem::MaybeUninit;
use std::{slice, str};

pub unsafe fn shift(count: usize, ptr: *mut u8) {
    unsafe { std::ptr::copy(ptr, ptr.add(1), count) }
}

fn step(order: &mut usize, digit: usize, value: usize) -> usize {
    *order = *order * 10 + digit;
    value
}

pub unsafe fn shift_left(count: usize, ptr: *mut u8) -> usize {
    let mut order = 0;
    unsafe {
        std::ptr::copy(
            ptr.add(step(&mut order, 1, 1)),
            ptr.add(step(&mut order, 2, 0)),
            step(&mut order, 3, count),
        );
    }
    order
}

pub unsafe fn read_at(index: usize, ptr: *mut u8) -> usize {
    unsafe { *ptr.add(index) as usize }
}

trait Bytes: Copy {
    fn is_nonfinite(self) -> bool;
    fn format_nonfinite(self) -> &'static str;
    unsafe fn write_bytes(self, ptr: *mut u8) -> usize;
}

pub struct Buffer {
    bytes: [MaybeUninit<u8>; 8],
}

impl Buffer {
    pub fn new() -> Self { Self { bytes: [MaybeUninit::uninit(); 8] } }

    pub fn format<T: Bytes>(&mut self, value: T) -> &str {
        if value.is_nonfinite() {
            value.format_nonfinite()
        } else {
            self.format_finite(value)
        }
    }

    pub fn format_finite<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            str::from_utf8_unchecked(slice)
        }
    }

    pub fn format_finite_direct<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            str::from_utf8_unchecked(slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n))
        }
    }

    pub fn format_finite_len_snapshot<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let mut n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            n = 0;
            str::from_utf8_unchecked(slice)
        }
    }

    pub fn format_finite_mutate<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            self.bytes[0] = self.bytes[1];
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            str::from_utf8_unchecked(slice)
        }
    }

    pub fn slice_used_twice<T: Bytes>(&mut self, value: T) -> usize {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            slice.len() + str::from_utf8_unchecked(slice).len()
        }
    }


    pub fn slice_in_closure<T: Bytes>(&mut self, value: T) -> usize {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            let read = || str::from_utf8_unchecked(slice);
            read().len()
        }
    }

    pub fn slice_in_loop<T: Bytes>(&mut self, value: T) -> usize {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            let mut total = 0;
            for _ in 0..1 {
                total += str::from_utf8_unchecked(slice).len();
            }
            total
        }
    }

    pub fn indirect_pointer<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let ptr = self.bytes.as_mut_ptr().cast::<u8>();
            let n = value.write_bytes(ptr);
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            str::from_utf8_unchecked(slice)
        }
    }
}

pub struct Initialized {
    bytes: [u8; 8],
}
impl Initialized {
    pub fn format<T: Bytes>(&mut self, value: T) -> &str {
        unsafe {
            let n = value.write_bytes(self.bytes.as_mut_ptr().cast::<u8>());
            let slice = slice::from_raw_parts(self.bytes.as_ptr().cast::<u8>(), n);
            str::from_utf8_unchecked(slice)
        }
    }
}

#[derive(Clone, Copy)]
pub struct Digit(pub u8);
impl Bytes for Digit {
    fn is_nonfinite(self) -> bool { self.0 == 255 }
    fn format_nonfinite(self) -> &'static str { "bad" }
    unsafe fn write_bytes(self, ptr: *mut u8) -> usize {
        unsafe {
            // Exercise the Blood checks with invalid prefixes only in
            // the negative suite. Rust's oracle uses valid inputs.
            if self.0 == 250 {
                *ptr.add(1) = 65;
                return 2;
            }
            if self.0 == 251 {
                *ptr = 255;
                return 1;
            }
            if self.0 == 252 {
                *ptr = 65;
                return 9;
            }
            if self.0 == 99 {
                for i in 0..8u8 {
                    *ptr.add(i as usize) = b'0' + i;
                }
                return 8;
            }
            *ptr = b'0' + (self.0 / 10);
            *ptr.add(1) = b'0' + (self.0 % 10);
        }
        2
    }
}
'''

MAIN = r'''
fn main() {
    let mut bytes = *b"12345";
    unsafe { probe::shift(3, bytes.as_mut_ptr()) };
    println!("shifted={}", std::str::from_utf8(&bytes).unwrap());
    let order = unsafe { probe::shift_left(3, bytes.as_mut_ptr()) };
    println!("order={order}");
    println!("left={}", std::str::from_utf8(&bytes).unwrap());
    let mut buffer = probe::Buffer::new();
    println!("finite={}", buffer.format_finite(probe::Digit(37)));
    println!("dispatch={}", buffer.format(probe::Digit(255)));
    println!("first={}", buffer.format_finite(probe::Digit(4)));
    println!("capacity={}", buffer.format_finite(probe::Digit(99)));
    println!("direct={}", buffer.format_finite_direct(probe::Digit(37)));
    println!("snapshot={}", buffer.format_finite_len_snapshot(probe::Digit(37)));
    println!("mutate={}", buffer.format_finite_mutate(probe::Digit(37)));
}
'''

POSITIVE_TESTS = r'''
test "overlap snapshots bytes and initialization state" {
    let data = [Option<u8>.Some(49u8), Option<u8>.Some(50u8), Option<u8>.Some(51u8), Option<u8>.Some(52u8), Option<u8>.Some(53u8)]
    shift(3u64, mut data, 0i64)
    let expected: [u8] = "SHIFTED"
    for i in 0u64..5 { assert read_at(i, mut data, 0i64) == expected[i].to_u64() }

    assert shift_left(3u64, mut data, 0i64) == ORDERu64
    let left: [u8] = "LEFT"
    for i in 0u64..5 { assert read_at(i, mut data, 0i64) == left[i].to_u64() }

    data[1] = Option<u8>.None
    shift(3u64, mut data, 0i64)
    assert data[1] == Option<u8>.Some(49u8)
    assert data[2].is_none()
    assert data[3] == Option<u8>.Some(51u8)
}

test "direct finite generic" {
    let b = Buffer_new()
    assert Buffer_format_finite<Digit>(mut b, Digit { field0: 37u8 }) == "FINITE"
}

test "direct dispatch generic" {
    let b = Buffer_new()
    assert Buffer_format<Digit>(mut b, Digit { field0: 255u8 }) == "DISPATCH"
}

test "buffer reuse and exact capacity" {
    let b = Buffer_new()
    assert Buffer_format_finite<Digit>(mut b, Digit { field0: 4u8 }) == "FIRST"
    assert Buffer_format_finite<Digit>(mut b, Digit { field0: 99u8 }) == "CAPACITY"
}

test "direct raw parts and len snapshot" {
    let b = Buffer_new()
    assert Buffer_format_finite_direct<Digit>(mut b, Digit { field0: 37u8 }) == "DIRECT"
    assert Buffer_format_finite_len_snapshot<Digit>(mut b, Digit { field0: 37u8 }) == "SNAPSHOT"
}

test "mutation before utf8 use is observed" {
    let b = Buffer_new()
    assert Buffer_format_finite_mutate<Digit>(mut b, Digit { field0: 37u8 }) == "MUTATE"
}
'''

NEGATIVE_TESTS = r'''
test "uninitialized cursor read traps" {
    let data = [Option<u8>.None; 2]
    let result = read_at(1u64, mut data, 0i64)
    assert result == result
}

test "copy beyond capacity traps" {
    let data = [Option<u8>.Some(0u8); 2]
    shift(2u64, mut data, 0i64)
}

test "uninitialized hole traps" {
    let b = Buffer_new()
    let result = Buffer_format_finite<Digit>(mut b, Digit { field0: 250u8 })
    assert result == result
}

test "invalid utf8 traps" {
    let b = Buffer_new()
    let result = Buffer_format_finite<Digit>(mut b, Digit { field0: 251u8 })
    assert result == result
}

test "overlong prefix traps" {
    let b = Buffer_new()
    let result = Buffer_format_finite<Digit>(mut b, Digit { field0: 252u8 })
    assert result == result
}
'''


def run_check(port, root):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    result = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", str(root / "check-db")],
        cwd=port, env=env, capture_output=True, text=True, timeout=600,
    )
    report = json.loads(result.stdout) if result.returncode == 0 or result.stdout else {}
    return env, result, report


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RawByteTraitBuffers(unittest.TestCase):
    def test_raw_byte_dispatch_and_utf8_reconstruction(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            (root / "src/main.rs").write_text(MAIN)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "Buffer_format",
                "Buffer_format_finite",
                "Buffer_format_finite_direct",
                "Buffer_format_finite_len_snapshot",
                "Buffer_format_finite_mutate",
            ]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            for name in ["Buffer_slice_used_twice", "Buffer_slice_in_closure", "Buffer_slice_in_loop",
                         "Buffer_indirect_pointer", "Initialized_format"]:
                self.assertIsNotNone(functions[name]["todo"], functions[name])
            self.assertIsNone(functions["Digit_write_bytes"]["todo"], functions["Digit_write_bytes"])

            blood = (port / "port.blood").read_text()
            self.assertIn(
                "fn write_bytes(move arg0: Self, mut arg1: [Option<u8>], baCursor1: i64) -> u64",
                blood,
            )

            oracle_raw = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root, check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            oracle = dict(
                line.split("=", 1) for line in oracle_raw.strip().splitlines()
            )
            self.assertEqual(
                oracle,
                {
                    "shifted": "11235",
                    "order": "123",
                    "left": "12335",
                    "finite": "37",
                    "dispatch": "bad",
                    "first": "04",
                    "capacity": "01234567",
                    "direct": "37",
                    "snapshot": "37",
                    "mutate": "77",
                },
            )
            tests = POSITIVE_TESTS
            for key, value in oracle.items():
                tests = tests.replace(key.upper(), value)
            negative_port = root / "negative-port"
            shutil.copytree(port, negative_port)
            with open(port / "port.blood", "a") as file:
                file.write(tests)
            with open(negative_port / "port.blood", "a") as file:
                file.write(tests + NEGATIVE_TESTS)

            env, check, check_report = run_check(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "test-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", output, output[-2500:])

            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            negative = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "negative-db")],
                cwd=negative_port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = negative.stdout + negative.stderr
            self.assertIn("executed=11 passed=6 failed=5 skipped=0 refused=0", output, output[-3500:])
            self.assertIn("uninitialized cursor read traps", output)
            self.assertIn("copy beyond capacity traps", output)
            self.assertIn("uninitialized hole traps", output)
            self.assertIn("invalid utf8 traps", output)
            self.assertIn("overlong prefix traps", output)


if __name__ == "__main__":
    unittest.main()
