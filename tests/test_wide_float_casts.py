import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


ORACLE = r'''
use std::fmt::Write as _;

fn ints() -> Vec<i128> {
    let mut values = vec![
        0, 1, -1, (1i128 << 64) - 1, 1i128 << 64, -(1i128 << 64),
        1i128 << 53, -(1i128 << 53), 1i128 << 100, -(1i128 << 100),
        (1i128 << 100) + 1, (1i128 << 100) - 1, -((1i128 << 100) + 1),
        i128::MAX, i128::MIN, i128::MIN + 1,
        0x8123456789abcdefedcba98765432110u128 as i128,
    ];
    for k in [24, 25, 52, 53, 54, 63, 64, 65, 76, 77, 100, 126, 127] {
        let base = 1i128 << k;
        for delta in [-2, -1, 0, 1, 2] {
            if k < 127 || delta <= 0 { values.push(base + delta); }
            if k < 127 { values.push(-(base + delta)); }
        }
    }
    let mut state = 0x8123456789abcdefedcba98765432110u128;
    for _ in 0..200 {
        state = state.wrapping_mul(0x5851f42d4c957f2d14057b7ef767814f).wrapping_add(1);
        values.push(state as i128);
    }
    values
}

fn float64s() -> Vec<u64> {
    let mut values = vec![
        0, 0x8000000000000000, 0x3ff0000000000000, 0xbff0000000000000,
        0x3fefffffffffffff, 0xbfefffffffffffff, 0x7ff0000000000000,
        0xfff0000000000000, 0x7ff8000000000001, 0xfff8000000000001,
        1, 0x8000000000000001,
    ];
    for e in [1022, 1023, 1024, 1074, 1075, 1100, 1149, 1150, 1151] {
        for f in [0u64, 1, 1 << 51, (1 << 52) - 1] {
            let bits = ((e as u64) << 52) | f;
            values.push(bits);
            values.push(bits | (1 << 63));
        }
    }
    let mut state = 0x123456789abcdef1u64;
    for _ in 0..150 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        values.push(state);
    }
    values
}

fn float32s() -> Vec<u32> {
    let mut values = vec![
        0, 0x80000000, 0x3f800000, 0xbf800000, 0x3f7fffff, 0xbf7fffff,
        0x7f800000, 0xff800000, 0x7fc00001, 0xffc00001, 1, 0x80000001,
    ];
    for e in [126, 127, 128, 130, 150, 180, 253, 254] {
        for f in [0u32, 1, 1 << 22, (1 << 23) - 1] {
            let bits = (e << 23) | f;
            values.push(bits);
            values.push(bits | 0x80000000);
        }
    }
    let mut state = 0x12345671u32;
    for _ in 0..150 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        values.push(state);
    }
    values
}

fn main() {
    let mut out = String::new();
    for x in ints() {
        let ux = x as u128;
        writeln!(out, "I {x} {} {} {} {}", (x as f32).to_bits(), (x as f64).to_bits(), (ux as f32).to_bits(), (ux as f64).to_bits()).unwrap();
    }
    for bits in float64s() {
        let x = f64::from_bits(bits);
        writeln!(out, "F64 {bits} {} {}", x as i128, x as u128).unwrap();
    }
    for bits in float32s() {
        let x = f32::from_bits(bits);
        writeln!(out, "F32 {bits} {} {}", x as i128, x as u128).unwrap();
    }
    print!("{out}");
}
'''


def pair_lines(call, value):
    value &= (1 << 128) - 1
    lo = value & ((1 << 64) - 1)
    hi = value >> 64
    return f"    assert {call}.0 == {lo}u64 && {call}.1 == {hi}u64"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideFloatCasts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_wide_float_casts_round_correctly(self):
        source = self.root / "casts.rs"
        source.write_text("""
pub fn i128_to_f32(x: i128) -> f32 { x as f32 }
pub fn i128_to_f64(x: i128) -> f64 { x as f64 }
pub fn u128_to_f32(x: u128) -> f32 { x as f32 }
pub fn u128_to_f64(x: u128) -> f64 { x as f64 }
pub fn f32_to_i128(x: f32) -> i128 { x as i128 }
pub fn f64_to_i128(x: f64) -> i128 { x as i128 }
pub fn f32_to_u128(x: f32) -> u128 { x as u128 }
pub fn f64_to_u128(x: f64) -> u128 { x as u128 }
pub fn exact32(x: i128) -> f32 {
    debug_assert_eq!((x as f32) as i128, x);
    x as f32
}
pub fn exact64(x: i128) -> f64 {
    debug_assert_eq!((x as f64) as i128, x);
    x as f64
}
""")
        port = self.root / "port"
        subprocess.run([*CLI, source, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {f["name"]: f for f in report["functions"]}
        names = [
            "i128_to_f32", "i128_to_f64", "u128_to_f32", "u128_to_f64",
            "f32_to_i128", "f64_to_i128", "f32_to_u128", "f64_to_u128",
            "exact32", "exact64",
        ]
        for name in names:
            self.assertIsNone(items[name]["todo"], name)

        oracle_rs = self.root / "oracle.rs"
        oracle_bin = self.root / "oracle"
        oracle_rs.write_text(ORACLE)
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", oracle_rs, "-O", "-o", oracle_bin],
            check=True,
        )
        rows = subprocess.check_output([oracle_bin], text=True).splitlines()

        lines = ["namespace baport", "", 'test "wide float casts" {']
        integer_count = float_count = 0
        exact_cases = {
            "0", "1", "-1", str(1 << 53), str(-(1 << 53)),
            str(1 << 100), str(-(1 << 100)), str(-(1 << 127)),
        }
        for row in rows:
            parts = row.split()
            if parts[0] == "I":
                x = int(parts[1])
                ux = x & ((1 << 128) - 1)
                lo = ux & ((1 << 64) - 1)
                hi = ux >> 64
                arg = f"({lo}u64, {hi}u64)"
                f32bits = int(parts[2])
                f64bits = int(parts[3])
                uf32bits = int(parts[4])
                uf64bits = int(parts[5])
                lines.append(f"    assert i128_to_f32({arg}).to_bits() == {f32bits}u32")
                lines.append(f"    assert i128_to_f64({arg}).to_bits() == {f64bits}u64")
                lines.append(f"    assert u128_to_f32({arg}).to_bits() == {uf32bits}u32")
                lines.append(f"    assert u128_to_f64({arg}).to_bits() == {uf64bits}u64")
                if parts[1] in exact_cases:
                    lines.append(f"    assert exact32({arg}).to_bits() == {f32bits}u32")
                    lines.append(f"    assert exact64({arg}).to_bits() == {f64bits}u64")
                integer_count += 1
            elif parts[0] == "F64":
                bits, signed, unsigned = map(int, parts[1:])
                arg = f"f64.from_bits({bits}u64)"
                lines.append(pair_lines(f"f64_to_i128({arg})", signed))
                lines.append(pair_lines(f"f64_to_u128({arg})", unsigned))
                float_count += 1
            else:
                bits, signed, unsigned = map(int, parts[1:])
                arg = f"f32.from_bits({bits}u32)"
                lines.append(pair_lines(f"f32_to_i128({arg})", signed))
                lines.append(pair_lines(f"f32_to_u128({arg})", unsigned))
                float_count += 1
        lines.append("}")
        (port / "wide_cast_test.blood").write_text("\n".join(lines) + "\n")
        subprocess.run(["blood", "test"], cwd=port, check=True)
        self.assertGreaterEqual(integer_count, 200)
        self.assertGreaterEqual(float_count, 300)
