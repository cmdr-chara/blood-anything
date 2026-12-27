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
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
#![feature(int_roundings)]
pub fn next_u64(x: u64, rhs: u64) -> u64 { x.next_multiple_of(rhs) }
pub fn next_usize(x: usize, rhs: usize) -> usize { x.next_multiple_of(rhs) }
pub fn satpow_u8(x: u8, exp: u32) -> u8 { x.saturating_pow(exp) }
pub fn satpow_u64(x: u64, exp: u32) -> u64 { x.saturating_pow(exp) }
pub fn satpow_usize(x: usize, exp: u32) -> usize { x.saturating_pow(exp) }
pub fn signed_next(x: i64, rhs: i64) -> i64 { x.next_multiple_of(rhs) }
pub fn signed_satpow(x: i64, exp: u32) -> i64 { x.saturating_pow(exp) }
'''

ORACLE = r'''
fn print_next(x: u64, rhs: u64) {
    let result = std::panic::catch_unwind(|| x.next_multiple_of(rhs));
    if let Ok(value) = result {
        println!("next {x} {rhs} {value}");
    } else {
        println!("next {x} {rhs} panic");
    }
}
fn main() {
    let values = [0u64, 1, 2, 15, 16, 23, u64::MAX - 1, u64::MAX];
    let divisors = [1u64, 2, 3, 8, 16, u64::MAX];
    for x in values {
        for rhs in divisors {
            print_next(x, rhs);
        }
    }
    print_next(1, 0);
    for x in [0usize, 1, 15, 16, 23, usize::MAX] {
        for rhs in [1usize, 2, 8, usize::MAX] {
            if let Ok(value) = std::panic::catch_unwind(|| x.next_multiple_of(rhs)) {
                println!("next_usize {x} {rhs} {value}");
            }
        }
    }
    for x in [0u8, 1, 2, 3, 10, 15, u8::MAX] {
        for exp in [0u32, 1, 2, 3, 4, 8, 16, u32::MAX] {
            println!("sat8 {x} {exp} {}", x.saturating_pow(exp));
        }
    }
    for x in [0u64, 1, 2, 3, 10, 1u64 << 32, (1u64 << 32) + 1, u64::MAX] {
        for exp in [0u32, 1, 2, 3, 4, 31, 32, 33, 63, 64, 65, u32::MAX] {
            println!("sat64 {x} {exp} {}", x.saturating_pow(exp));
        }
    }
    for x in [0usize, 1, 2, 3, usize::MAX] {
        for exp in [0u32, 1, 2, 3, 31, 32, 33, u32::MAX] {
            println!("satsize {x} {exp} {}", x.saturating_pow(exp));
        }
    }
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class IntegerRoundingPow(unittest.TestCase):
    def test_unsigned_next_multiple_and_saturating_pow_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-C", "overflow-checks=on", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertTrue(any(row.endswith(" panic") for row in rows), rows[:5])

            source = root / "integer_methods.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["next_u64", "next_usize", "satpow_u8", "satpow_u64", "satpow_usize"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["signed_next"]["todo"])
            self.assertIsNotNone(items["signed_satpow"]["todo"])

            lines = ["namespace baport", "", 'test "unsigned integer rounding and saturating pow" {']
            negative_rows = []
            for row in rows:
                parts = row.split()
                kind = parts[0]
                if kind == "next":
                    x, rhs, output = parts[1:]
                    if output == "panic":
                        negative_rows.append((x, rhs))
                    else:
                        lines.append(f"    assert next_u64({x}u64, {rhs}u64) == {output}u64")
                elif kind == "next_usize":
                    x, rhs, output = parts[1:]
                    lines.append(f"    assert next_usize({x}u64, {rhs}u64) == {output}u64")
                elif kind == "sat8":
                    x, exp, output = parts[1:]
                    lines.append(f"    assert satpow_u8({x}u8, {exp}u32) == {output}u8")
                elif kind == "sat64":
                    x, exp, output = parts[1:]
                    lines.append(f"    assert satpow_u64({x}u64, {exp}u32) == {output}u64")
                elif kind == "satsize":
                    x, exp, output = parts[1:]
                    lines.append(f"    assert satpow_usize({x}u64, {exp}u32) == {output}u64")
            lines.append("}")
            self.assertGreater(len(lines), 200)
            positive = port / "integer_methods_test.blood"
            positive.write_text("\n".join(lines) + "\n")
            negative = ["namespace baport", ""]
            for index, (x, rhs) in enumerate(negative_rows):
                negative.append(f'test "next multiple trap {index}" {{')
                negative.append(f"    let _ = next_u64({x}u64, {rhs}u64)")
                negative.append("}")
            negative_path = port / "integer_methods_negative.blood"
            negative_path.write_text("\n".join(negative) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "integer_methods_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
            traps = subprocess.run(
                ["blood", "--db", str(root / "negative-db"), "test", "--engine", "native", "integer_methods_negative.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(traps.returncode, 0, traps.stdout + traps.stderr)
            self.assertIn(
                f"executed={len(negative_rows)} passed=0 failed={len(negative_rows)}",
                traps.stdout + traps.stderr,
            )


if __name__ == "__main__":
    unittest.main()
