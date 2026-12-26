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
class FloatClassify(unittest.TestCase):
    def test_ieee_classify_variants(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::num::FpCategory;

fn score32(value: f32) -> u32 {
    match value.classify() {
        FpCategory::Nan => 0,
        FpCategory::Infinite => 1,
        FpCategory::Zero => 2,
        FpCategory::Subnormal => 3,
        FpCategory::Normal => 4,
    }
}

fn score64(value: f64) -> u32 {
    match value.classify() {
        FpCategory::Nan => 10,
        FpCategory::Infinite => 11,
        FpCategory::Zero => 12,
        FpCategory::Subnormal => 13,
        FpCategory::Normal => 14,
    }
}

pub fn root(n: u32) -> u32 {
    let zero32 = 0.0f32;
    let zero64 = 0.0f64;
    let x32 = match n % 6 {
        0 => zero32,
        1 => -zero32,
        2 => 1e-45f32,
        3 => 1.0f32 / zero32,
        4 => zero32 / zero32,
        _ => -2.5f32,
    };
    let x64 = match (n / 2) % 6 {
        0 => zero64,
        1 => -zero64,
        2 => 5e-324f64,
        3 => -1.0f64 / zero64,
        4 => zero64 / zero64,
        _ => 3.25f64,
    };
    score32(x32) + score64(x64) + n
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["root"]["todo"])

            (port / "classify_test.blood").write_text("""namespace baport
test "float classify" {
    assert root(0) == 14
    assert root(1) == 15
    assert root(2) == 17
    assert root(3) == 16
    assert root(4) == 17
    assert root(5) == 22
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "classify_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
