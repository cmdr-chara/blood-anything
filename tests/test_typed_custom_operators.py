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
class TypedCustomOperatorTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_real_point_subtraction_differentially(self):
        source = self.root / "point_ops.rs"
        source.write_text("""
use std::ops::Sub;
#[derive(Clone, Debug, PartialEq)]
pub struct Point { pub x: f64, pub y: f64 }
impl Point {
    pub fn new(x: f64, y: f64) -> Point { Point { x, y } }
    pub fn consecutive_orientation(&self, b: &Point, c: &Point) -> f64 {
        let p1 = b - self;
        let p2 = c - self;
        p1.cross_prod(&p2)
    }
    pub fn cross_prod(&self, other: &Point) -> f64 {
        self.x * other.y - self.y * other.x
    }
}
impl Sub for &Point {
    type Output = Point;
    fn sub(self, other: Self) -> Point {
        let x = self.x - other.x;
        let y = self.y - other.y;
        Point::new(x, y)
    }
}
pub fn point_real(n: i32) -> i32 {
    let a = Point::new(n as f64, 1.0);
    let b = Point::new(1.0, 2.0);
    let c = Point::new(2.0, 1.0);
    (a.consecutive_orientation(&b, &c) * 1000.0) as i32
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        # The derived Debug impl is attempted but float fields stay TODO; derived
        # implementations are reported separately from the function inventory.
        self.assertEqual(report["blocked"], 0)
        derived = {item["name"]: item for item in report["derived"]}
        self.assertEqual(derived["Point_fmt_debug"]["todo"], "fmt debug value")
        self.assertEqual(report["verified_symbols"], ["point_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["Point_consecutive_orientation"]["todo"])
        self.assertIsNone(items["_Point_sub"]["todo"])

    def test_operand_effects_keep_left_to_right_order(self):
        source = self.root / "operator_order.rs"
        source.write_text("""
use std::ops::Sub;
#[derive(Copy, Clone)]
struct Scalar(i32);
impl Sub for Scalar {
    type Output = Scalar;
    fn sub(self, other: Self) -> Scalar { Scalar(self.0 - other.0) }
}
pub fn ordered(n: i32) -> i32 {
    let mut order = 0i32;
    let small = ((n % 50) + 50) % 50;
    let value = ({ order = order * 10 + 1; Scalar(small) })
        - ({ order = order * 10 + 2; Scalar(1) });
    order.wrapping_mul(100).wrapping_add(value.0 % 10)
}
""")
        report, _ = self.translate(source, self.root / "order_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["ordered"])
        self.assertEqual(report["verified_samples"], 32)

    def test_custom_index_is_not_emitted_as_builtin_indexing(self):
        source = self.root / "custom_index.rs"
        source.write_text("""
struct Pair(i32, i32);
pub fn read(pair: &Pair, n: i32) -> i32 {
    pair[n as usize]
}
impl std::ops::Index<usize> for Pair {
    type Output = i32;
    fn index(&self, index: usize) -> &Self::Output {
        if index == 0 { &self.0 } else { &self.1 }
    }
}
pub fn read_wrapped(n: i32) -> i32 {
    let small = ((n % 50) + 50) % 50;
    let pair = Pair(small, small + 1);
    read(&pair, small % 2)
}
""")
        output = self.root / "index_port"
        subprocess.run([*CLI, source, output, "--verify", "--edges"], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["read"]["todo"])
        self.assertIsNone(items["Pair_index"]["todo"])
        self.assertEqual(report["verified_symbols"], ["read_wrapped"])
        self.assertEqual(report["verified_samples"], 32)


if __name__ == "__main__":
    unittest.main()
