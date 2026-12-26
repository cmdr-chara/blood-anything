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
                ["blood", "check", "--json", "--all-errors"],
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
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
