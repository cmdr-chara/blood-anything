import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub fn numbers() -> impl Iterator<Item = i32> {
    (1..6).map(|i| i + 1)
}
pub fn sum_loop() -> i32 {
    let mut out = 0i32;
    for x in numbers() {
        out += x;
    }
    out
}
pub fn numbers_dynamic(lo: i32, hi: i32) -> impl Iterator<Item = i32> {
    (lo..hi).map(|i| i + 1)
}
pub fn sum_dynamic(lo: i32, hi: i32, calls: &mut i32) -> i32 {
    let mut out = 0i32;
    for x in numbers_dynamic({ *calls += 1; lo }, { *calls += 1; hi }) {
        out += x;
    }
    out
}
pub fn identity<T>(x: T) -> T { x }
pub fn identity_numbers_u64(lo: u64, hi: u64) -> impl Iterator<Item = u64> {
    (lo..hi).map(|i| i)
}
pub fn sum_u64(lo: u64, hi: u64) -> u64 {
    let mut out = 0u64;
    for x in identity_numbers_u64(lo, hi) {
        out += x;
    }
    out
}
pub fn inclusive_dynamic(lo: i32, hi: i32) -> impl Iterator<Item = i32> {
    (lo..=hi).map(|i| i)
}
pub fn count_inclusive_dynamic(lo: i32, hi: i32) -> u64 {
    let mut n = 0u64;
    for _x in inclusive_dynamic(lo, hi) { n += 1; }
    n
}
pub fn inclusive_numbers() -> impl Iterator<Item = i32> {
    (1..=3).map(|i| i)
}
pub fn inclusive_sum() -> i32 {
    let mut out = 0;
    for x in inclusive_numbers() { out += x; }
    out
}

pub fn plus_one() -> impl Iterator<Item = i32> {
    (1..4).map(|i| i + 1)
}
pub fn plus_two() -> impl Iterator<Item = i32> {
    (1..4).map(|i| i + 2)
}
pub fn sum_plus_one() -> i32 {
    let mut out = 0;
    for x in plus_one() { out += x; }
    out
}
pub fn sum_plus_two() -> i32 {
    let mut out = 0;
    for x in plus_two() { out += x; }
    out
}
pub fn early_break() -> i32 {
    let mut out = 0;
    for x in plus_two() {
        if x > 4 { break; }
        out += x;
    }
    out
}
pub fn effect_break(calls: &mut i32) -> i32 {
    let mut out = 0;
    for x in plus_two() {
        *calls += 1;
        if x > { *calls += 1; 4 } { break; }
        out += x;
    }
    out
}

#[derive(Copy, Clone)]
pub enum ProbeLevel { Error = 1, Warn, Info, Debug, Trace }
impl ProbeLevel {
    pub fn from_usize(x: usize) -> Option<Self> {
        match x {
            1 => Some(Self::Error),
            2 => Some(Self::Warn),
            3 => Some(Self::Info),
            4 => Some(Self::Debug),
            5 => Some(Self::Trace),
            _ => None,
        }
    }
    pub fn iter() -> impl Iterator<Item = Self> {
        (1..6).map(|i| Self::from_usize(i).unwrap())
    }
}
#[derive(Copy, Clone)]
pub enum ProbeFilter { Off, Error, Warn, Info, Debug, Trace }
impl ProbeFilter {
    pub fn from_usize(x: usize) -> Option<Self> {
        match x {
            0 => Some(Self::Off),
            1 => Some(Self::Error),
            2 => Some(Self::Warn),
            3 => Some(Self::Info),
            4 => Some(Self::Debug),
            5 => Some(Self::Trace),
            _ => None,
        }
    }
    pub fn iter() -> impl Iterator<Item = Self> {
        (0..6).map(|i| Self::from_usize(i).unwrap())
    }
}
pub fn level_probe() -> usize {
    let mut out = 0usize;
    for x in ProbeLevel::iter() { out = out * 10 + x as usize; }
    out
}
pub fn filter_probe() -> usize {
    let mut out = 1usize;
    for x in ProbeFilter::iter() { out = out * 10 + x as usize; }
    out
}

pub fn wide_numbers() -> impl Iterator<Item = u128> {
    (1u128..3u128).map(|i| i)
}
pub fn wide_sum() -> u128 {
    let mut out = 0;
    for x in wide_numbers() { out += x; }
    out
}
pub fn capturing(scale: i32) -> impl Iterator<Item = i32> {
    (1..3).map(move |i| i + scale)
}
pub fn capturing_sum(scale: i32) -> i32 {
    let mut out = 0;
    for x in capturing(scale) { out += x; }
    out
}
pub fn capture_mut() -> impl Iterator<Item = i32> {
    let mut n = 0i32;
    (0..2).map(move |i| { n += 1; i + n })
}
pub fn indirect() -> impl Iterator<Item = i32> {
    let f = |i| i + 1;
    (1..4).map(f)
}
'''

ORACLE_MAIN = r'''
fn main() {
    assert_eq!(sum_loop(), 20);
    let mut calls = 0;
    assert_eq!(sum_dynamic(2, 5, &mut calls), 12);
    assert_eq!(calls, 2);
    assert_eq!(sum_dynamic(5, 2, &mut calls), 0);
    assert_eq!(calls, 4);
    assert_eq!(sum_dynamic(3, 3, &mut calls), 0);
    assert_eq!(calls, 6);
    assert_eq!(sum_u64(u64::MAX - 1, u64::MAX), u64::MAX - 1);
    assert_eq!(sum_u64(3, 3), 0);
    assert_eq!(inclusive_sum(), 6);
    assert_eq!(count_inclusive_dynamic(i32::MAX - 1, i32::MAX), 2);
    assert_eq!(count_inclusive_dynamic(3, 2), 0);
    assert_eq!(identity(41i32) + 1, 42);
    assert_eq!(identity((2u8, 3u8)), (2, 3));
    assert_eq!(sum_plus_one(), 9);
    assert_eq!(sum_plus_two(), 12);
    assert_eq!(early_break(), 7);
    let mut break_calls = 0;
    assert_eq!(effect_break(&mut break_calls), 7);
    assert_eq!(break_calls, 6);
    assert_eq!(level_probe(), 12345);
    assert_eq!(filter_probe(), 1012345);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedOpaqueRangeMap(unittest.TestCase):
    def test_opaque_captureless_range_map_state(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "opaque.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2021", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            positive = {
                "numbers",
                "sum_loop",
                "numbers_dynamic",
                "sum_dynamic",
                "identity",
                "identity_numbers_u64",
                "sum_u64",
                "inclusive_dynamic",
                "count_inclusive_dynamic",
                "inclusive_numbers",
                "inclusive_sum",
                "wide_numbers",
                "plus_one",
                "plus_two",
                "sum_plus_one",
                "sum_plus_two",
                "early_break",
                "effect_break",
                "ProbeLevel_from_usize",
                "ProbeLevel_iter",
                "ProbeFilter_from_usize",
                "ProbeFilter_iter",
                "level_probe",
                "filter_probe",
            }
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            for name in {
                "wide_sum",
                "capturing",
                "capturing_sum",
                "capture_mut",
                "indirect",
            }:
                self.assertIsNotNone(items[name]["todo"], name)
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn numbers() -> Ext_std__iter__Map<(i32, i32), ()>", blood)
            self.assertIn(".iter).0 += 1", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "opaque captureless range map matches rust" {
    assert sum_loop() == 20
    let calls = 0
    assert sum_dynamic(2, 5, mut calls) == 12
    assert calls == 2
    assert sum_dynamic(5, 2, mut calls) == 0
    assert calls == 4
    assert sum_dynamic(3, 3, mut calls) == 0
    assert calls == 6
    assert sum_u64(18446744073709551614u64, 18446744073709551615u64) == 18446744073709551614u64
    assert sum_u64(3u64, 3u64) == 0u64
    assert inclusive_sum() == 6
    assert count_inclusive_dynamic(2147483646, 2147483647) == 2u64
    assert count_inclusive_dynamic(3, 2) == 0u64
    assert identity(41i32) + 1i32 == 42i32
}

test "distinct closures early break and local unwrap match rust" {
    assert sum_plus_one() == 9
    assert sum_plus_two() == 12
    assert early_break() == 7
    let calls = 0
    assert effect_break(mut calls) == 7
    assert calls == 6
    assert level_probe() == 12345u64
    assert filter_probe() == 1012345u64
}
''')
            db = root / "native" / "native.db"
            db.parent.mkdir()
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2 passed=2", result.stdout + result.stderr)


    def test_closure_coercions_are_not_zero_sized_machine_values(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "coercedep"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text('''
pub fn invoke_fn(f: fn(i32) -> i32) -> i32 { f(3) }
pub fn invoke_dyn(f: &dyn Fn(i32) -> i32) -> i32 { f(3) }
''')
            (app / "Cargo.toml").write_text(
                '[package]\nname = "coerceapp"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ncoercedep = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text('''
pub fn closure_fnptr() -> i32 { coercedep::invoke_fn(|i| i + 1) }
pub fn closure_dyn() -> i32 { coercedep::invoke_dyn(&|i| i + 2) }
''')
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["closure_fnptr"]["todo"])
            self.assertIsNotNone(items["closure_dyn"]["todo"])


if __name__ == "__main__":
    unittest.main()
