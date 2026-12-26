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
class CompoundReferenceAssignment(unittest.TestCase):
    def test_standard_forwarding_and_custom_override_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "compound_reference.rs"
            source.write_text(r"""
use std::ops::AddAssign;
fn referenced(xs: &[u64]) -> u64 {
    let mut out = 0;
    for x in xs { out += x; }
    out
}
fn modulo(mut number: u32, values: &[u32]) -> u32 {
    for value in values { number %= value; }
    number
}
pub fn sum_case(seed: u64) -> u64 { referenced(&[seed % 100, 7, seed % 13]) }
pub fn mod_case(seed: u64) -> u64 { modulo((seed % 1000 + 100) as u32, &[17, 5, 3]) as u64 }
pub struct N { value: u64 }
impl AddAssign<&u64> for N {
    fn add_assign(&mut self, rhs: &u64) { self.value += rhs * 2; }
}
pub fn custom(seed: u64) -> u64 {
    let mut n = N { value: 0 };
    let x = seed % 10;
    n += &x;
    n += &x;
    n.value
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
            self.assertCountEqual(report["verified_symbols"], ["sum_case", "mod_case", "custom"])
            self.assertEqual(report["verified_samples"], 96)
            self.assertTrue(all(item["todo"] is None for item in report["functions"]))


if __name__ == "__main__":
    unittest.main()
