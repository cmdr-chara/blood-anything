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
class TypedClonedTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_cloned_and_powi_differentially(self):
        source = self.root / "cloned.rs"
        source.write_text("""
fn small(n: i32) -> i32 { if n < -6 { -6 } else if n > 6 { 6 } else { n } }
pub fn cloned_sum(n: i32) -> i32 {
    [small(n), 2, 3].iter().cloned().sum()
}
pub fn cloned_collect(n: i32) -> i32 {
    let xs: Vec<i32> = [small(n), 2, 3].iter().cloned().collect();
    xs.len() as i32 * 100 + xs.iter().sum::<i32>()
}
pub fn powi_bits(n: i32) -> i32 {
    let x = (small(n) as f64) / 4.0 + 1.25;
    let e = small(n) + 4;
    (x.powi(e).to_bits() % 100000) as i32
}
pub fn powi_f32_bits(n: i32) -> u32 {
    // Large, non-power-of-two operands exercise host powf rounding.
    let x = ((n % 97) * 311 + 21871) as f32;
    x.powi(2).to_bits()
}
pub fn powi_order(n: i32) -> i32 {
    let mut effects = 0usize;
    let value = ({ effects = effects * 10 + 1; 2.0f64 }).powi({
        effects = effects * 10 + 2;
        small(n % 4)
    });
    (effects * 100) as i32 + value as i32
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["cloned_sum", "cloned_collect", "powi_bits", "powi_f32_bits", "powi_order"],
        )
        self.assertEqual(report["verified_samples"], 160)

    def test_real_npv_body_differentially(self):
        source = self.root / "npv_real.rs"
        source.write_text("""
pub fn npv_sensitivity(cash_flows: &[f64], discount_rates: &[f64]) -> Vec<f64> {
    discount_rates
        .iter()
        .cloned()
        .map(|rate| {
            cash_flows
                .iter()
                .enumerate()
                .map(|(t, &cf)| cf / (1.0 + rate).powi(t as i32))
                .sum()
        })
        .collect()
}
pub fn npv_real(n: i32) -> i32 {
    let cash = [-1000.0, 400.0, 400.0, 400.0];
    let rates = if n % 2 == 0 { [0.05, 0.1, 0.2] } else { [0.0, 0.5, 0.25] };
    let out = npv_sensitivity(&cash, &rates);
    let mut total = 0.0;
    for x in &out { total += *x; }
    (total.abs() * 100.0) as i32
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["npv_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["npv_sensitivity"]["todo"])


if __name__ == "__main__":
    unittest.main()
