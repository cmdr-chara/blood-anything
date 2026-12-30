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
class TypedRoundTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_round_bits_differentially(self):
        source = self.root / "round.rs"
        source.write_text("""
pub fn round32(n: i32) -> u32 { let x = (n as f32) / 16.0; x.round().to_bits() }
pub fn round64(n: i32) -> u64 { let x = (n as f64) / 16.0; x.round().to_bits() }
pub fn even32(n: i32) -> u32 {
    let mut x = (n % 8) as f32;
    ({ x += 0.5; x }).round_ties_even().to_bits() ^ x.to_bits()
}
pub fn even64(n: i32) -> u64 {
    let mut x = (n % 8) as f64;
    ({ x -= 0.5; x }).round_ties_even().to_bits() ^ x.to_bits()
}
pub fn roundhalf32(n: i32) -> u32 {
    let base = ((n % 8) - 4) as f32;
    let x = base + 0.5;
    x.round().to_bits()
}
pub fn roundhalf64(n: i32) -> u64 {
    let base = ((n % 8) - 4) as f64;
    let x = base + 0.5;
    x.round().to_bits()
}
""")
        report, _ = self.translate(source, self.root / "round_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["round32", "round64", "roundhalf32", "roundhalf64", "even32", "even64"],
        )
        self.assertEqual(report["verified_samples"], 192)

    def test_real_image_nearest_from_differentially(self):
        source = self.root / "nearest.rs"
        source.write_text("""
pub(crate) trait NearestFrom<T> {
    fn nearest_from(value: T) -> Self;
    fn clamp_nearest_from(value: T) -> Self;
}
macro_rules! impl_nearest_from_f32_for_ints {
    ($($t:ty),+) => { $(
        impl NearestFrom<f32> for $t {
            fn nearest_from(value: f32) -> Self {
                value.round() as $t
            }
            fn clamp_nearest_from(value: f32) -> Self {
                Self::nearest_from(value)
            }
        }
    )+ };
}
impl_nearest_from_f32_for_ints!(u32, u64, usize, i8, i16, i32, i64, isize);
pub fn nearest_unsigned(n: i32) -> u64 {
    let x = (n as f32) / 16.0;
    <u32 as NearestFrom<f32>>::nearest_from(x) as u64
        + (<u64 as NearestFrom<f32>>::nearest_from(x) << 32)
}
pub fn nearest_signed(n: i32) -> u64 {
    let x = (n as f32) / 16.0;
    let a = <i8 as NearestFrom<f32>>::nearest_from(x) as i64;
    let b = <i16 as NearestFrom<f32>>::nearest_from(x) as i64;
    let c = <i32 as NearestFrom<f32>>::nearest_from(x) as i64;
    ((a + 1000) as u64) ^ (((b + 1000) as u64) << 20) ^ (((c + 1000) as u64) << 40)
}
pub fn clamp_nearest(n: i32) -> u64 {
    let x = (n as f32) / 16.0;
    <u32 as NearestFrom<f32>>::clamp_nearest_from(x) as u64
        + ((<i8 as NearestFrom<f32>>::clamp_nearest_from(x) as i64 + 1000) as u64)
}
""")
        report, items = self.translate(source, self.root / "nearest_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["nearest_unsigned", "nearest_signed", "clamp_nearest"],
        )
        self.assertEqual(report["verified_samples"], 96)
        self.assertIsNone(items["u32_nearest_from"]["todo"])
        self.assertIsNone(items["i8_nearest_from"]["todo"])

    def test_real_present_value_and_decimal_round_differentially(self):
        source = self.root / "present.rs"
        source.write_text("""
#[derive(PartialEq, Eq, Debug)]
pub enum PresentValueError {
    NegetiveDiscount,
    EmptyCashFlow,
}
pub fn present_value(discount_rate: f64, cash_flows: Vec<f64>) -> Result<f64, PresentValueError> {
    if discount_rate < 0.0 {
        return Err(PresentValueError::NegetiveDiscount);
    }
    if cash_flows.is_empty() {
        return Err(PresentValueError::EmptyCashFlow);
    }
    let present_value = cash_flows
        .iter()
        .enumerate()
        .map(|(i, &cash_flow)| cash_flow / (1.0 + discount_rate).powi(i as i32))
        .sum::<f64>();
    Ok(round(present_value))
}
fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}
pub fn present_real(n: i32) -> u64 {
    let rate = ((n % 100) as f64) / 1000.0;
    let flows = vec![100.0, 110.0 + (n % 7) as f64, 90.0];
    match present_value(rate, flows) { Ok(x) => x.to_bits(), Err(_) => 0 }
}
pub fn round_two_real(n: i32) -> u64 {
    let value = (n as f64) / 64.0;
    ((value * 100.0).round() / 100.0).to_bits()
}
""")
        report, items = self.translate(source, self.root / "present_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["present_real", "round_two_real"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["present_value"]["todo"])
        self.assertIsNone(items["round"]["todo"])


if __name__ == "__main__":
    unittest.main()
