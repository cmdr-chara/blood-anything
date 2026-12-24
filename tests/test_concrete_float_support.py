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
class ConcreteFloatSupport(unittest.TestCase):
    def test_concrete_associated_constants_and_copysign(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "concrete_float.rs"
            source.write_text("""
trait Bits {
    type Int;
    const SIG_MASK: Self::Int;
    const EXP_BIAS: Self::Int;
}

impl Bits for f64 {
    type Int = u64;
    const SIG_MASK: Self::Int = (1 << 52) - 1;
    const EXP_BIAS: Self::Int = 1023;
}

pub fn concrete_mask(x: f64) -> u64 {
    x.to_bits() & f64::SIG_MASK
}

pub fn concrete_bias(x: f64) -> u64 {
    (x.to_bits() >> 52) % (2 * f64::EXP_BIAS + 1)
}

pub fn float_copysign(x: f64, y: f64) -> f64 {
    x.copysign(y + 0.0)
}

pub fn float_copysign32(x: f32, y: f32) -> f32 {
    x.copysign(y + 0.0)
}

pub fn generic_mask<F: Bits<Int = u64>>(x: u64) -> u64 {
    x & F::SIG_MASK
}

pub fn concrete_generic_mask(x: u64) -> u64 {
    generic_mask::<f64>(x)
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "64"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            exact = ["concrete_mask", "concrete_bias", "float_copysign", "float_copysign32", "concrete_generic_mask"]
            for name in exact:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(report["verified_symbols"], exact)
            self.assertEqual(report["verified_samples"], 64 * len(exact))
            self.assertIsNone(items["generic_mask"]["todo"])
