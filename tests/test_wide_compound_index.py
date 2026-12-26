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
class WideCompoundIndex(unittest.TestCase):
    def test_indexed_wide_products_and_compound_assignment(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide_compound.rs"
            source.write_text(r"""
fn matrix_multiply(multiplier: &[Vec<u128>], multiplicand: &[Vec<u128>]) -> Vec<Vec<u128>> {
    let mut result: Vec<Vec<u128>> = vec![];
    let mut temp;
    let row_right_length = multiplicand[0].len();
    for row_left in 0..multiplier.len() {
        if multiplier[row_left].len() != multiplicand.len() {
            panic!("Matrix dimensions do not match");
        }
        result.push(vec![]);
        for column_right in 0..multiplicand[0].len() {
            temp = 0;
            for row_right in 0..multiplicand.len() {
                if row_right_length != multiplicand[row_right].len() {
                    panic!("Matrix dimensions do not match");
                }
                temp += multiplier[row_left][row_right] * multiplicand[row_right][column_right];
            }
            result[row_left].push(temp);
        }
    }
    result
}
fn matrix_power(base: &Vec<Vec<u128>>, power: u32) -> Vec<Vec<u128>> {
    let identity_matrix: Vec<Vec<u128>> = vec![vec![1, 0], vec![0, 1]];
    vec![base; power as usize]
        .iter()
        .fold(identity_matrix, |acc, x| matrix_multiply(&acc, x))
}
fn matrix_fibonacci(n: u32) -> u128 {
    let multiplier: Vec<Vec<u128>> = vec![vec![1, 1], vec![1, 0]];
    let multiplier = matrix_power(&multiplier, n);
    let initial_fib_matrix: Vec<Vec<u128>> = vec![vec![1], vec![0]];
    let res = matrix_multiply(&multiplier, &initial_fib_matrix);
    res[1][0]
}
pub fn fibonacci_low(seed: u32) -> u64 { matrix_fibonacci((seed % 100) + 1) as u64 }
pub fn fibonacci_high(seed: u32) -> u64 { (matrix_fibonacci((seed % 100) + 1) >> 64) as u64 }
pub fn direct_compound(a: u128, b: u128) -> u128 {
    let mut out = a;
    out += b;
    out *= 3;
    out /= 5;
    out %= 1000000007;
    out
}
pub fn compound_order(mut out: u128) -> u128 {
    out += { out = 90; 20 };
    out /= { out = out + 10; 5 };
    out
}
pub fn signed_compound(a: i128, b: i128) -> i128 {
    let mut out = a;
    out += b;
    out *= 3;
    out -= 7;
    out /= 5;
    out %= 1000000007;
    out
}
""")
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertCountEqual(report["verified_symbols"], ["fibonacci_high", "fibonacci_low"])
            self.assertEqual(report["verified_samples"], 64)
            self.assertIsNone(items["matrix_multiply"]["todo"])
            self.assertIsNone(items["matrix_power"]["todo"])
            self.assertIsNone(items["direct_compound"]["todo"])
            self.assertIsNone(items["signed_compound"]["todo"])

            cases = [
                (0, 0),
                (1 << 80, (1 << 65) + 3),
                ((1 << 64) - 1, (1 << 64) - 1),
                (123456789, 987654321),
            ]
            signed_cases = [
                (0, 0),
                (1 << 80, -((1 << 65) + 3)),
                (-(1 << 70), (1 << 40) - 9),
                (123456789, -987654321),
                (-123456789, 987654321),
            ]
            oracle = root / "compound_oracle.rs"
            oracle.write_text("""fn direct_compound(a: u128, b: u128) -> u128 {
    let mut out = a;
    out += b;
    out *= 3;
    out /= 5;
    out %= 1000000007;
    out
}
fn signed_compound(a: i128, b: i128) -> i128 {
    let mut out = a;
    out += b;
    out *= 3;
    out -= 7;
    out /= 5;
    out %= 1000000007;
    out
}
fn main() {
""" + "".join(f'    println!("{{}}", direct_compound({a}u128, {b}u128));\n' for a, b in cases) + "".join(f'    println!("{{}}", signed_compound({a}i128, {b}i128));\n' for a, b in signed_cases) + "}\n")
            binary = root / "compound-oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                check=True,
            )
            all_rows = [int(row) for row in subprocess.check_output([binary], text=True).splitlines()]
            expected_rows = all_rows[:len(cases)]
            signed_expected_rows = all_rows[len(cases):]
            lines = ['test "direct u128 compound assignment" {']
            mask = (1 << 64) - 1
            def pair(value):
                value %= 1 << 128
                return f"({value & mask}u64, {value >> 64}u64)"
            for (a, b), expected in zip(cases, expected_rows):
                lines.append(
                    f"    assert baport.direct_compound({pair(a)}, {pair(b)}) == {pair(expected)}"
                )
            for (a, b), expected in zip(signed_cases, signed_expected_rows):
                lines.append(
                    f"    assert baport.signed_compound({pair(a)}, {pair(b)}) == {pair(expected)}"
                )
            lines.append("    assert baport.compound_order((1u64, 0u64)) == (24u64, 0u64)")
            lines.append("}")
            test = port / "wide_compound_test.blood"
            test.write_text("\n".join(lines) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={
                    **os.environ,
                    "BLOOD_CC": "/usr/bin/clang-19",
                    "BLOOD_NO_VERDICT_CACHE": "1",
                },
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


if __name__ == "__main__":
    unittest.main()
