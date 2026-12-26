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
MASK = (1 << 64) - 1

NEG_SOURCE = """
#[derive(Copy, Clone)]
pub struct W(pub i128);
impl core::ops::Neg for W {
    type Output = i128;
    fn neg(self) -> i128 { 42 }
}
#[derive(Copy, Clone)]
pub struct R(pub i128);
impl core::ops::Neg for R {
    type Output = i128;
    fn neg(self) -> i128 { -self }
}
pub fn custom(x: W) -> i128 { -x }
pub fn primitive(x: i128) -> i128 { -x }
pub fn recursive(x: R) -> i128 { -x }
"""

SHIFT_SOURCE = """
pub fn shl_u8(x: u8, count: i128) -> u8 { x << count }
pub fn shr_i8(x: i8, count: i128) -> i8 { x >> count }
pub fn shl_i128(x: i128, count: i128) -> i128 { x << count }
pub fn shr_u128(x: u128, count: i128) -> u128 { x >> count }
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


def blood_env():
    return {
        **os.environ,
        "BLOOD_CC": "/usr/bin/clang-19",
        "BLOOD_NO_VERDICT_CACHE": "1",
    }


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideOperatorResolution(unittest.TestCase):
    def test_custom_neg_output_wide_is_not_primitive_or_expanded_inline(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "neg.rs"
            source.write_text(NEG_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["<W as std::ops::Neg>::neg", "custom", "primitive", "recursive"]:
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("W_neg(x)", generated)
            self.assertRegex(generated, r"pub fn R_neg\(this: R\).*\{\s*R_neg\(this\)\s*\}")
            test = port / "neg_test.blood"
            test.write_text('''namespace baport
test "custom operator resolution" {
    assert custom(W { field0: (7u64, 0u64) }) == (42u64, 0u64)
    assert primitive((7u64, 0u64)) == (18446744073709551609u64, 18446744073709551615u64)
}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

    def test_release_wide_shift_count_masks_before_narrowing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "shift.rs"
            source.write_text(SHIFT_SOURCE)
            cases = [
                0,
                1,
                7,
                8,
                63,
                64,
                127,
                128,
                255,
                256,
                511,
                -1,
                -8,
                -9,
                (1 << 100) + 130,
                -(1 << 100) + 129,
            ]
            oracle = root / "oracle.rs"
            oracle.write_text(SHIFT_SOURCE + """
fn pair(x: u128) -> String { format!("({}u64, {}u64)", x as u64, x >> 64) }
fn main() {
    let cases = [""" + ",".join(f"{x}i128" for x in cases) + """];
    println!("test \\"release wide shift counts\\" {{");
    for (i, case) in cases.iter().enumerate() {
        let count = std::hint::black_box(*case);
        println!("    assert shl_u8(1, {}) == {}", pair(count as u128), shl_u8(std::hint::black_box(1), count));
        println!("    assert shr_i8(-64, {}) == {}", pair(count as u128), shr_i8(std::hint::black_box(-64), count));
        let left = std::hint::black_box(1i128 << 100);
        let wide = shl_i128(left, count);
        println!("    let l{} = shl_i128({}, {})", i, pair(left as u128), pair(count as u128));
        println!("    assert l{}.0 == {}u64 && l{}.1 == {}u64", i, wide as u64, i, (wide as u128) >> 64);
        let unsigned = std::hint::black_box(1u128 << 127);
        let shifted = shr_u128(unsigned, count);
        println!("    let r{} = shr_u128({}, {})", i, pair(unsigned), pair(count as u128));
        println!("    assert r{}.0 == {}u64 && r{}.1 == {}u64", i, shifted as u64, i, shifted >> 64);
    }
    println!("}}");
}
""")
            binary = root / "oracle"
            subprocess.run(
                [
                    "rustup", "run", TOOLCHAIN, "rustc", oracle,
                    "-C", "overflow-checks=off", "-O", "-o", binary,
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            assertions = subprocess.check_output([binary], text=True)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, "--overflow-checks", "off", source, port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            generated = (port / "port.blood").read_text()
            self.assertIn("(baShiftWide9.0 & 7).to_u8()", generated)
            self.assertIn("(baShiftWide9.0 & 7).to_i8()", generated)
            test = port / "shift_test.blood"
            test.write_text("namespace baport\n\n" + assertions)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


if __name__ == "__main__":
    unittest.main()
