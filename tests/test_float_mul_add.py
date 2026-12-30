import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = """
pub fn single(x: f32, y: f32, z: f32) -> f32 { x.mul_add(y, z) }
pub fn double(x: f64, y: f64, z: f64) -> f64 { x.mul_add(y, z) }
pub fn single_path(x: f32, y: f32, z: f32) -> f32 { f32::mul_add(x, y, z) }
pub fn double_path(x: f64, y: f64, z: f64) -> f64 { f64::mul_add(x, y, z) }

fn next(x: &mut f32) -> f32 { *x += 1.0; *x }
pub fn ordered(mut x: f32) -> f32 {
    let r = next(&mut x).mul_add(next(&mut x), next(&mut x));
    r + x
}

trait Other { fn mul_add(self, y: f64, z: f64) -> f64; }
impl Other for f64 { fn mul_add(self, y: f64, z: f64) -> f64 { self - y - z } }
pub fn custom(x: f64, y: f64, z: f64) -> f64 { Other::mul_add(x, y, z) }
"""

ORACLE = """
macro_rules! cases {
    ($ty:ident, $nan:expr) => {{
        let eps = $ty::EPSILON;
        let nan = $ty::from_bits($nan);
        for (x, y, z) in [
            // A separate multiply rounds to 1 or overflows before the add.
            (1.0 + eps, 1.0 - eps, -1.0),
            ($ty::MAX, 2.0, -$ty::MAX),
            (-0.0, 2.0, -0.0),
            ($ty::from_bits(1), 0.5, $ty::from_bits(1)),
            (nan, 2.0, 3.0),
            (1.0, nan, 3.0),
            (1.0, 2.0, nan),
            ($ty::INFINITY, 0.0, 1.0),
        ] {
            let (a, b, c) = std::hint::black_box((x, y, z));
            println!("{} {} {} {} {}", stringify!($ty), a.to_bits(), b.to_bits(),
                     c.to_bits(), a.mul_add(b, c).to_bits());
        }
    }};
}
fn main() {
    cases!(f32, 0x7fc01234);
    cases!(f64, 0xfff8000000001234);
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class FloatMulAdd(unittest.TestCase):
    def test_native_fused_multiply_add(self):
        if TOOLCHAIN not in subprocess.check_output(["rustup", "toolchain", "list"], text=True):
            self.skipTest("requires the pinned rustc-dev nightly")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "mul_add.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 source, port, "--verify", "--edges", "--count", "128"],
                check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(report["verified_symbols"], [
                "single", "double", "single_path", "double_path", "ordered", "custom",
            ])
            self.assertEqual(report["verified_samples"], 6 * 128)
            self.assertEqual(report["blocked"], 0)
            oracle = root / "oracle.rs"
            binary = root / ("oracle.exe" if os.name == "nt" else "oracle")
            oracle.write_text(ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 16)
            lines = ['namespace baport', 'test "fused multiply add bits" {']
            for row in rows:
                ty, a, b, c, expected = row.split()
                name = {"f32": "single", "f64": "double"}[ty]
                args = ", ".join(f"{ty}.from_bits({bits})" for bits in (a, b, c))
                for function in (name, name + "_path"):
                    lines.append(f"    assert {function}({args}).to_bits() == {expected}")
            lines.append("}")
            (port / "fused_test.blood").write_text("\n".join(lines))
            subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
