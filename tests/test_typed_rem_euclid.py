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
class TypedRemEuclidTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_signed_and_unsigned_rem_euclid_differentially(self):
        source = self.root / "rem.rs"
        source.write_text("""
fn divisor(n: i32, bits: i32) -> i32 {
    let span = 2 * bits + 1;
    let mut d = (n % span) - bits;
    if d == 0 { d = span; }
    d
}
pub fn rem_i8(n: i32) -> i32 {
    let mut x = (n / 3) as i8;
    if x == i8::MIN { x += 1; }
    let d = divisor(n, 5) as i8;
    x.rem_euclid(d) as i32
}
pub fn rem_i32(n: i32) -> i32 {
    let mut x = n / 3;
    if x == i32::MIN { x += 1; }
    let d = divisor(n, 1000);
    x.rem_euclid(d)
}
pub fn rem_i64(n: i32) -> i64 {
    let x = (n as i64).wrapping_mul(123456789) / 3;
    let d = divisor(n, 1000) as i64;
    x.rem_euclid(d)
}
pub fn rem_u8(n: i32) -> u32 {
    let x = (n / 3) as u8;
    let mut d = divisor(n, 5) as u8;
    if d == 0 { d = 1; }
    x.rem_euclid(d) as u32
}
pub fn rem_u64(n: i32) -> u64 {
    let x = (n as u64).wrapping_mul(123456789);
    let mut d = divisor(n, 1000) as u64;
    if d == 0 { d = 1; }
    x.rem_euclid(d)
}
""")
        report, _ = self.translate(source, self.root / "rem_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["rem_i8", "rem_i32", "rem_i64", "rem_u8", "rem_u64"],
        )
        self.assertEqual(report["verified_samples"], 160)

    def test_real_image_gcd_differentially(self):
        source = self.root / "gcd.rs"
        source.write_text("""
const fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a.rem_euclid(b));
    }
    a
}
pub fn gcd_real(n: i32) -> u32 {
    let a = (n as u32).wrapping_mul(97).wrapping_add(36);
    let b = ((n % 1000) as u32).wrapping_add(12);
    gcd(a, b)
}
""")
        report, items = self.translate(source, self.root / "gcd_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["gcd_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["gcd"]["todo"])


if __name__ == "__main__":
    unittest.main()
