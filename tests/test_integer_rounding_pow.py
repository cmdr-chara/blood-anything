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


CARGO_SOURCE = r'''
pub fn next_u64(x: u64, rhs: u64) -> u64 { x.next_multiple_of(rhs) }
pub fn next_usize(x: usize, rhs: usize) -> usize { x.next_multiple_of(rhs) }
fn set_and_return(x: &mut u64, value: u64, rhs: u64) -> u64 { *x = value; rhs }
pub fn next_rhs_mutation() -> (u64, u64) {
    let mut x = u64::MAX - 1;
    let result = x.next_multiple_of(set_and_return(&mut x, 1, 16));
    (result, x)
}
pub fn next_rhs_block() -> (u64, u64) {
    let mut x = u64::MAX - 1;
    let result = x.next_multiple_of({ x = 1; 16 });
    (result, x)
}
'''

CARGO_ORACLE = r'''
fn print_next(x: u64, rhs: u64) {
    match std::panic::catch_unwind(|| x.next_multiple_of(rhs)) {
        Ok(value) => println!("next {x} {rhs} {value}"),
        Err(_) => println!("next {x} {rhs} panic"),
    }
}
fn print_next_usize(x: usize, rhs: usize) {
    match std::panic::catch_unwind(|| x.next_multiple_of(rhs)) {
        Ok(value) => println!("next_usize {x} {rhs} {value}"),
        Err(_) => println!("next_usize {x} {rhs} panic"),
    }
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for (x, rhs) in [
        (0u64, 1u64), (1, 1), (15, 16), (16, 16), (23, 8),
        (u64::MAX - 1, 16), (u64::MAX, 8), (u64::MAX - 2, 3),
        (u64::MAX, u64::MAX), (1, 0),
    ] {
        print_next(x, rhs);
    }
    for (x, rhs) in [(0usize, 1usize), (15, 8), (usize::MAX, 8), (1, 0)] {
        print_next_usize(x, rhs);
    }
    let mutation = next_methods::next_rhs_mutation();
    println!("mutation {} {}", mutation.0, mutation.1);
    let block = next_methods::next_rhs_block();
    println!("block {} {}", block.0, block.1);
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

    def test_cargo_overflow_checks_off_wraps_and_preserves_operand_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "next_methods"\nversion = "0.1.0"\nedition = "2024"\n\n'
                '[profile.dev]\noverflow-checks = false\n'
            )
            (root / "src/lib.rs").write_text(CARGO_SOURCE)
            (root / "src/main.rs").write_text(CARGO_ORACLE)

            oracle = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"],
                cwd=root,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stderr, "")
            rows = oracle.stdout.splitlines()
            self.assertIn(f"next {2**64 - 2} 16 0", rows)
            self.assertIn(f"next {2**64 - 1} 8 0", rows)
            self.assertIn("mutation 0 1", rows)
            self.assertIn("block 0 1", rows)
            panic_rows = [row for row in rows if row.endswith(" panic")]
            self.assertEqual(len(panic_rows), 2, rows)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            self.assertEqual(translated.stderr, "")
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["diagnostics"], [])
            self.assertEqual(report["translated"], 5)
            self.assertEqual(report["blocked"], 0)
            generated = (port / "port.blood").read_text()
            self.assertIn("baLhs6.wrapping_add(baRhs6 - baRemainder6)", generated)
            self.assertNotIn("else { baLhs6 + (baRhs6 - baRemainder6) }", generated)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["next_u64", "next_usize", "next_rhs_mutation", "next_rhs_block"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            lines = ["namespace baport", "", 'test "next multiple without overflow checks" {']
            for row in rows:
                parts = row.split()
                if parts[-1] == "panic":
                    continue
                if parts[0] == "next":
                    x, rhs, output = parts[1:]
                    lines.append(f"    assert next_u64({x}u64, {rhs}u64) == {output}u64")
                elif parts[0] == "next_usize":
                    x, rhs, output = parts[1:]
                    lines.append(f"    assert next_usize({x}u64, {rhs}u64) == {output}u64")
                elif parts[0] in {"mutation", "block"}:
                    output, source = parts[1:]
                    lines.append(f"    let {parts[0]} = next_rhs_{parts[0]}()")
                    lines.append(f"    assert {parts[0]}.0 == {output}u64")
                    lines.append(f"    assert {parts[0]}.1 == {source}u64")
            lines.append("}")
            positive = port / "next_multiple_test.blood"
            positive.write_text("\n".join(lines) + "\n")
            negative = ["namespace baport", ""]
            for index, row in enumerate(panic_rows):
                parts = row.split()
                function = "next_usize" if parts[0] == "next_usize" else "next_u64"
                negative.append(f'test "next multiple zero divisor traps {index}" {{')
                negative.append(f"    let _ = {function}({parts[1]}u64, {parts[2]}u64)")
                negative.append("}")
            negative_path = port / "next_multiple_negative.blood"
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
            self.assertEqual(check.stderr, "")
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "next_multiple_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertEqual(native.stderr, "")
            self.assertEqual(
                native.stdout.strip(),
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
            )
            traps = subprocess.run(
                ["blood", "--db", str(root / "negative-db"), "test", "--engine", "native", "next_multiple_negative.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(traps.returncode, 1, traps.stdout + traps.stderr)
            self.assertEqual(traps.stdout, "")
            self.assertEqual(traps.stderr.count("blood trap: division_by_zero"), 2, traps.stderr)
            self.assertEqual(
                traps.stderr.strip().splitlines()[-1],
                "listed=0 picked=2 executed=2 passed=0 failed=2 skipped=0 refused=0",
            )


if __name__ == "__main__":
    unittest.main()
