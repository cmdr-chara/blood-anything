import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

MASK = (1 << 64) - 1

SOURCE = """
fn mark(log: &mut u64, mark: u64, value: i128) -> i128 {
    *log = *log * 10 + mark;
    value
}
pub fn product_i128(lo: i128, hi: i128) -> i128 { (lo..=hi).product() }
pub fn product_u128(lo: u128, hi: u128) -> u128 { (lo..=hi).product() }
pub fn ordered() -> u64 {
    let mut log = 0u64;
    let product: i128 = (mark(&mut log, 1, 2)..=mark(&mut log, 2, 3)).product();
    product as u64 * 100 + log
}
"""


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideRangeProduct(unittest.TestCase):
    def test_signed_unsigned_empty_endpoint_and_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide_range.rs"
            source.write_text(SOURCE)
            signed_cases = [
                (0, 0),
                (1, 1),
                (1, 5),
                (2, 3),
                (-5, -2),
                (-2, 2),
                (-1, 0),
                (5, 1),
                (5, -5),
                (-3, -1),
                (1, 0),
                (-(1 << 127), -(1 << 127)),
                (((1 << 127) - 1), ((1 << 127) - 1)),
            ]
            unsigned_cases = [
                (1, 1),
                (1, 6),
                (2, 4),
                (5, 1),
                (0, 2),
                ((1 << 128) - 1, (1 << 128) - 1),
            ]
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + """
fn main() {
""" + "".join(
                f'    println!("s {{}}", product_i128({lo}i128, {hi}i128));\n'
                for lo, hi in signed_cases
            ) + "".join(
                f'    println!("u {{}}", product_u128({lo}u128, {hi}u128));\n'
                for lo, hi in unsigned_cases
            ) + '    println!("o {}", ordered());\n'
                '    let overflowed = std::panic::catch_unwind(|| product_i128(2, 34)).is_err();\n'
                '    println!("overflowed {}", overflowed as u8);\n'
                "}\n")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            expected_signed = [int(row.split()[1]) for row in rows if row.startswith("s ")]
            expected_unsigned = [int(row.split()[1]) for row in rows if row.startswith("u ")]
            self.assertEqual([int(row.split()[1]) for row in rows if row.startswith("o ")], [612])
            self.assertEqual([row for row in rows if row.startswith("overflowed ")], ["overflowed 1"])

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])

            lines = ['test "wide inclusive range products" {']
            for (lo, hi), expected in zip(signed_cases, expected_signed):
                lines.append(f"    assert baport.product_i128({pair(lo)}, {pair(hi)}) == {pair(expected)}")
            for (lo, hi), expected in zip(unsigned_cases, expected_unsigned):
                lines.append(f"    assert baport.product_u128({pair(lo)}, {pair(hi)}) == {pair(expected)}")
            lines.append("    assert baport.ordered() == 612u64")
            lines.append("}")
            test = port / "wide_range_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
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
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

            overflow = port / "overflow_test.blood"
            overflow.write_text(
                'test "wide range product overflow" { let ignored = baport.product_i128((2u64, 0u64), (34u64, 0u64)) }\n'
            )
            negative = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "overflow-db", overflow],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("assertion_failed", negative.stdout + negative.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", negative.stdout + negative.stderr)


if __name__ == "__main__":
    unittest.main()
