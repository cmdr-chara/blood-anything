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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class IntegerTryFromUnwrap(unittest.TestCase):
    def translate(self, source: Path, port: Path, *args: str):
        result = subprocess.run(
            [*CLI, source, port, *args], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        check = subprocess.run(
            ["blood", "check"], cwd=port, capture_output=True, text=True
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_infallible_conversions_and_single_evaluation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "conversions.rs"
            port = root / "port"
            source.write_text(r"""
fn bump(x: &mut u8) -> u8 { *x = x.saturating_add(1); *x }
pub fn convert_once(x: &mut u8) -> u32 { let converted = u32::try_from(bump(x)).unwrap(); converted + (*x as u32) }
pub fn into_once(x: &mut u8) -> u32 { let converted: u32 = bump(x).try_into().unwrap(); converted + (*x as u32) }
pub fn widening(x: u8) -> u32 { u32::try_from(x).unwrap() }
pub fn into_widening(x: u8) -> u32 { x.try_into().unwrap() }
pub fn same(x: u64) -> u64 { u64::try_from(x).unwrap() }
pub fn signed_widening(x: i16) -> i32 { i32::try_from(x).unwrap() }
pub fn literal() -> u32 { 1.try_into().unwrap() }
""")
            report = self.translate(source, port, "--verify", "--edges", "--count", "30")
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(
                report["verified_symbols"], ["widening", "into_widening", "same", "signed_widening", "literal"]
            )
            self.assertEqual(report["verified_samples"], 150)
            (port / "order.blood").write_text('''namespace baport

test "conversion evaluates input once" {
    let x: u8 = 4
    assert convert_once(mut x) == 10
    assert x == 5
    let y: u8 = 254
    assert convert_once(mut y) == 510
    assert y == 255
    let z: u8 = 4
    assert into_once(mut z) == 10
    assert z == 5
    assert literal() == 1
}
''')
            result = subprocess.run(
                ["blood", "test"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


    def test_infallible_conversion_with_mapped_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "mapped.rs"
            port = root / "port"
            source.write_text(r"""
pub fn mapped(x: &mut u8) -> Result<i32, u16> {
    Ok(i32::try_from({ *x += 1; *x }).map_err(|_| 7u8)?)
}
pub fn via_into(x: i16) -> Result<i64, u16> {
    Ok(x.try_into().map_err(|_| 7u8)?)
}
pub fn effectful_callee(x: &mut u8) -> Result<i32, u16> {
    Ok(({ *x += 1; i32::try_from })(*x).map_err(|_| 7u8)?)
}
pub fn narrow(x: u32) -> Result<u8, u16> {
    Ok(x.try_into().map_err(|_| 7u8)?)
}
pub fn captured(x: u8, code: u8) -> Result<u32, u16> {
    Ok(x.try_into().map_err(|_| code)?)
}
""")
            report = self.translate(source, port)
            self.assertCountEqual(report["symbols"], ["mapped", "via_into"])
            self.assertEqual(report["blocked"], 3)
            (port / "mapped_test.blood").write_text("""namespace baport

test "mapped conversion evaluates the operand once" {
    let x: u8 = 254
    assert match (try mapped(mut x)) { .Ok(n) => n == 255, _ => false }
    assert x == 255
    assert match (try via_into(-32768)) { .Ok(n) => n == -32768, _ => false }
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0", result.stdout + result.stderr)

    def test_all_integer_conversion_pairs_pass_blood_check(self):
        types = ["u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize"]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "matrix.rs"
            port = root / "port"
            source.write_text(
                "\n".join(
                    f"pub fn c_{source_type}_{dest_type}(x: {source_type}) -> {dest_type} "
                    f"{{ {dest_type}::try_from(x).unwrap() }}"
                    for source_type in types
                    for dest_type in types
                )
            )
            report = self.translate(source, port)
            self.assertEqual(report["translated"], 100)
            self.assertEqual(report["blocked"], 0)


    def test_noncopy_input_manual_impls_and_result(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "noncopy.rs"
            port = root / "port"
            source.write_text(r"""
pub struct Owned { pub x: u32 }
impl Clone for Owned { fn clone(&self) -> Self { Owned { x: self.x } } }
impl PartialEq for Owned { fn eq(&self, other: &Self) -> bool { self.x == other.x } }
impl Default for Owned { fn default() -> Self { Owned { x: 3 } } }
fn take_owned(o: Owned) -> u32 { o.x }
pub fn convert_owned(o: Owned) -> i32 { i32::try_from(take_owned(o)).unwrap() }
pub fn convert_result(x: u32) -> Result<i32, u32> {
    if x == 0 { Err(7) } else { Ok(i32::try_from(x).unwrap()) }
}
""")
            report = self.translate(source, port)
            self.assertEqual(report["blocked"], 0)
            blood = (port / "port.blood").read_text()
            self.assertEqual(blood.count("= take_owned(move o)"), 1)
            (port / "behavior.blood").write_text("""namespace baport

test "noncopy conversion input" {
    let a = Owned { x: 7 }
    assert convert_owned(move a) == 7
    let b = Owned_default()
    assert Owned_eq(Owned_clone(b), Owned { x: 3 })
    assert (try convert_result(0)).is_err()
    assert convert_result(5)? == 5
}
""")
            result = subprocess.run(
                ["blood", "test"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_failed_conversion_traps_like_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "narrowing.rs"
            port = root / "port"
            source.write_text(r"""
pub fn narrowing(x: u32) -> i32 { i32::try_from(x).unwrap() }
pub fn signed_narrowing(x: i32) -> u32 { u32::try_from(x).unwrap() }
pub fn narrowing_into(x: u32) -> i32 { x.try_into().unwrap() }
pub fn signed_narrowing_into(x: i32) -> u32 { x.try_into().unwrap() }
pub fn expect_conversion(x: u32) -> i32 { i32::try_from(x).expect("small") }
""")
            report = self.translate(source, port)
            self.assertEqual(report["blocked"], 0)
            (port / "panic.blood").write_text("""namespace baport

test "conversion success" {
    assert expect_conversion(2147483647) == 2147483647
    assert narrowing(5) == 5
    assert signed_narrowing(7) == 7
    assert narrowing_into(5) == 5
    assert signed_narrowing_into(7) == 7
}

test "expect overflow" {
    assert expect_conversion(2147483648) >= 0
}

test "conversion overflow" {
    assert narrowing(2147483648) >= 0
}

test "negative conversion overflow" {
    assert signed_narrowing(-1) >= 0
}

test "try_into overflow" {
    assert narrowing_into(2147483648) >= 0
}

test "negative try_into overflow" {
    assert signed_narrowing_into(-1) >= 0
}
""")
            success = subprocess.run(
                ["blood", "test", "conversion success", "--engine", "native"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(success.returncode, 0, success.stdout + success.stderr)
            for test in ["expect overflow", "conversion overflow", "negative conversion overflow", "try_into overflow", "negative try_into overflow"]:
                blood = subprocess.run(
                    ["blood", "test", test, "--engine", "native"],
                    cwd=port,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(blood.returncode, 0)
                self.assertIn("blood trap:", blood.stdout + blood.stderr)
            runner = root / "runner.rs"
            runner.write_text(
                'fn main() {\n'
                '    assert!(std::panic::catch_unwind(|| narrowing(2147483648)).is_err());\n'
                '    assert!(std::panic::catch_unwind(|| signed_narrowing(-1)).is_err());\n'
                '}\n'
                'fn narrowing(x: u32) -> i32 { i32::try_from(x).unwrap() }\n'
                'fn signed_narrowing(x: i32) -> u32 { u32::try_from(x).unwrap() }\n'
            )
            binary = root / "runner"
            compile_result = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", runner, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stdout + rust.stderr)

    def test_expect_evaluates_message_once_and_wide_conversions_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            port = root / "port"
            source.write_text(r"""
pub fn expect_conversion(x: u32, y: &mut u32) -> i32 {
    i32::try_from(x).expect({ *y += 1; "small" })
}
pub fn probe(x: u32) -> u32 {
    let mut count = 0;
    let n = expect_conversion(x & 0x7fff_ffff, &mut count);
    (n as u32) ^ count
}
pub fn wide(x: u128) -> u64 { u64::try_from(x).unwrap() }
pub fn wide_into(x: u128) -> u64 { x.try_into().unwrap() }
""")
            report = self.translate(source, port, "--verify", "--edges")
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["expect_conversion"])
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)
            self.assertEqual(todos["wide"], "unsupported integer conversion")
            self.assertEqual(todos["wide_into"], "unsupported integer conversion")
