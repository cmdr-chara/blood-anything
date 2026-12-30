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

TRIAL_SOURCE = """
fn floor(value: f64, scale: u8) -> f64 {
    let multiplier = 10i64.pow(scale as u32) as f64;
    (value * multiplier).floor()
}

fn double_to_int(amount: f64) -> i128 {
    amount.round() as i128
}

pub fn trial_division(mut num: i128) -> Vec<i128> {
    if num < 0 {
        return trial_division(-num);
    }
    let mut result: Vec<i128> = vec![];

    if num == 0 {
        return result;
    }

    while num % 2 == 0 {
        result.push(2);
        num /= 2;
        num = double_to_int(floor(num as f64, 0))
    }
    let mut f: i128 = 3;

    while f.pow(2) <= num {
        if num % f == 0 {
            result.push(f);
            num /= f;
            num = double_to_int(floor(num as f64, 0))
        } else {
            f += 2
        }
    }

    if num != 1 {
        result.push(num)
    }
    result
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TrialDivisionWide(unittest.TestCase):
    def test_trial_division_literals_and_nested_negation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "trial.rs"
            source.write_text(TRIAL_SOURCE + """
pub fn direct_literal() -> i128 { 2 }
pub fn direct_unsigned() -> u128 { 2 }
pub fn nested_neg(a: i128, flag: bool) -> i128 {
    if flag { -a } else { a }
}
""")
            oracle = root / "oracle.rs"
            cases = [
                0,
                1,
                9,
                -9,
                10,
                11,
                33,
                2003,
                100001,
                (1 << 100) * 81 * 35,
                -((1 << 100) * 81 * 35),
                (1 << 96) * 17,
            ]
            oracle.write_text(TRIAL_SOURCE + """
fn main() {
""" + "".join(
                f'    println!("{{}}", trial_division({case}i128).iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));\n'
                for case in cases
            ) + "}\n")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            expected = [
                [int(part) for part in row.split(",")] if row else []
                for row in rows
            ]

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["trial_division", "direct_literal", "direct_unsigned", "nested_neg"]:
                self.assertIsNone(items[name]["todo"], name)

            lines = ['test "trial division wide inputs" {']
            for index, (case, factors) in enumerate(zip(cases, expected)):
                lines.append(f"    let r{index} = baport.trial_division({pair(case)})")
                lines.append(f"    assert r{index}.len() == {len(factors)}")
                for position, factor in enumerate(factors):
                    lines.append(f"    assert r{index}[{position}] == {pair(factor)}")
            lines.append("}")
            lines.append('test "wide literals and nested negation" {')
            lines.append(f"    assert baport.direct_literal() == {pair(2)}")
            lines.append(f"    assert baport.direct_unsigned() == {pair(2)}")
            lines.append(f"    assert baport.nested_neg({pair(5)}, true) == {pair(-5)}")
            lines.append(f"    assert baport.nested_neg({pair(-7)}, false) == {pair(-7)}")
            lines.append("}")
            test = port / "trial_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_CC": os.environ.get("BLOOD_CC", "clang"),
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
            self.assertIn("executed=2 passed=2", result.stdout)

            min_pair = pair(-(1 << 127))
            negative = port / "neg_min_test.blood"
            negative.write_text(
                'test "nested negation minimum overflow" { let ignored = baport.nested_neg('
                + min_pair
                + ", true) }\n"
            )
            negative_result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-db", negative],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(negative_result.returncode, 0)
            self.assertIn("blood trap", negative_result.stdout + negative_result.stderr)


if __name__ == "__main__":
    unittest.main()
