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
class TypedPowfTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_finite_powf_bits_differentially(self):
        source = self.root / "powf.rs"
        source.write_text("""
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
pub fn pow_finite(n: i32) -> u64 {
    let small = (pos(n, 1000)) as f64 / 37.0;
    let base = match pos(n, 6) {
        0 => small, 1 => -small, 2 => 2.0, 3 => -2.0, 4 => 0.0, _ => 1.0,
    };
    let exponent = match pos(n / 6, 5) {
        0 => 2.0, 1 => -2.0, 2 => 3.0, 3 => -3.0, _ => 0.0,
    };
    base.powf(exponent).to_bits()
}
pub fn pow_positive(n: i32) -> u64 {
    let small = (pos(n, 1000)) as f64 / 37.0;
    let exponent = match pos(n / 7, 6) {
        0 => small / 3.0, 1 => -small / 5.0, 2 => 2.5,
        3 => -2.5, 4 => 0.5, _ => -0.5,
    };
    (1.0 + small).powf(exponent).to_bits()
}
pub fn operand_order(n: i32) -> u64 {
    let mut effects = 1.0f64;
    let base = { effects += 2.0; effects };
    let exponent = { effects *= 3.0; n % 5 + 2 };
    base.powf(exponent as f64).to_bits()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["pow_finite", "pow_positive", "operand_order"]
        )
        self.assertEqual(report["verified_samples"], 96)

    def test_real_elu_and_huber_differentially(self):
        source = self.root / "powf_real.rs"
        source.write_text("""
use std::f64::consts::E;
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
pub fn exponential_linear_unit(vector: &Vec<f64>, alpha: f64) -> Vec<f64> {
    let mut _vector = vector.to_owned();
    for value in &mut _vector {
        if value < &mut 0. {
            *value *= alpha * (E.powf(*value) - 1.);
        }
    }
    _vector
}
pub fn elu_real(n: i32) -> u64 {
    let x = (pos(n, 200) as f64) / 20.0 - 5.0;
    let vector = vec![x, 2.0, -3.0];
    let out = exponential_linear_unit(&vector, 0.01);
    let mut hash = 0u64;
    for x in &out { hash = hash.wrapping_mul(31).wrapping_add(x.to_bits()); }
    hash
}
pub fn huber_loss(actual: &[f64], predicted: &[f64], delta: f64) -> f64 {
    let mut loss: Vec<f64> = Vec::new();
    for (a, p) in actual.iter().zip(predicted.iter()) {
        if (a - p).abs() <= delta {
            loss.push(0.5 * (a - p).powf(2.));
        } else {
            loss.push(delta * (a - p).abs() - (0.5 * delta));
        }
    }
    loss.iter().sum()
}
pub fn huber_real(n: i32) -> u64 {
    let x = (pos(n, 100) as f64) / 10.0;
    let actual = vec![x, 2.0, 3.0];
    let predicted = vec![5.0, 2.5, 1.0];
    huber_loss(&actual, &predicted, 1.0).to_bits()
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["elu_real", "huber_real"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["exponential_linear_unit"]["todo"])
        self.assertIsNone(items["huber_loss"]["todo"])


if __name__ == "__main__":
    unittest.main()
