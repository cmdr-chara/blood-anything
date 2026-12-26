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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideDivision(unittest.TestCase):
    def test_unsigned_u128_division_and_remainder(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "division.rs"
            source.write_text("""
pub fn div(a: u128, b: u128) -> u128 { a / b }
pub fn rem(a: u128, b: u128) -> u128 { a % b }
pub fn modular(base: u128, exponent: u64, modulus: u128) -> u128 {
    let mut out = 1u128;
    let mut square = base % modulus;
    let mut bit = 0;
    while bit < exponent {
        square = (square * square) % modulus;
        out = (out * square) % modulus;
        bit += 1;
    }
    out
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text("""
fn main() {
    let mut values = vec![
        (0u128, 1u128),
        (1, 1),
        (u128::MAX, 1),
        (u128::MAX, 3),
        (u128::MAX, u64::MAX as u128),
        ((1u128 << 127) - 1, (1u128 << 64) + 3),
        (1u128 << 127, (1u128 << 65) + 1),
        ((1u128 << 100) + 12345, 7),
    ];
    let mut state = 0x8123456789abcdefedcba98765432110u128;
    for _ in 0..32 {
        state = state.wrapping_mul(0x5851f42d4c957f2d14057b7ef767814f).wrapping_add(1);
        let divisor = (state % (1u128 << 96)) | 1;
        values.push((state, divisor));
    }
    for (a, b) in values {
        println!("{a} {b} {} {}", a / b, a % b);
    }
    println!("modular {}", division::modular(123456789, 24, 1000000007));
}
""")
            # The include-free oracle cannot use the private module path, so add
            # a local copy of the public caller body.
            text = oracle.read_text().replace("division::modular", "modular")
            text = text.replace('fn main() {', """fn modular(base: u128, exponent: u64, modulus: u128) -> u128 {
    let mut out = 1u128;
    let mut square = base % modulus;
    let mut bit = 0;
    while bit < exponent {
        square = (square * square) % modulus;
        out = (out * square) % modulus;
        bit += 1;
    }
    out
}
fn main() {""")
            oracle.write_text(text)
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                check=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])

            lines = ['test "u128 division and remainder" {']
            for row in rows:
                parts = row.split()
                if parts[0] == "modular":
                    lines.append(f"    assert baport.modular((123456789u64, 0u64), 24, (1000000007u64, 0u64)) == ({int(parts[1])}u64, 0u64)")
                    continue
                a, b, q, r = map(int, parts)
                mask = (1 << 64) - 1
                left = f"({a & mask}u64, {a >> 64}u64)"
                right = f"({b & mask}u64, {b >> 64}u64)"
                lines.append(f"    assert baport.div({left}, {right}) == ({q & mask}u64, {q >> 64}u64)")
                lines.append(f"    assert baport.rem({left}, {right}) == ({r & mask}u64, {r >> 64}u64)")
            lines.append("}")
            test = port / "wide_division_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            }
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


if __name__ == "__main__":
    unittest.main()
