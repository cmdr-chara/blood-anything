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
class TypedToOwnedTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_copies_are_independent_differentially(self):
        source = self.root / "to_owned.rs"
        source.write_text("""
fn copy_slice(xs: &[i32], n: i32) -> i32 {
    let mut v = xs.to_owned();
    v[0] = v[0].wrapping_add(n);
    v[0] + v.len() as i32
}
fn copy_vec(xs: &Vec<Vec<i32>>, n: i32) -> i32 {
    let mut v = xs.to_owned();
    v[0][0] = v[0][0].wrapping_add(n);
    v[0][0] + v.len() as i32
}
pub fn scalar(n: i32) -> i32 {
    let x = n as f64;
    (x.to_owned() * 2.0) as i32
}
pub fn slice_independent(n: i32) -> i32 {
    let data = [n, 2];
    copy_slice(&data, 3).wrapping_mul(100).wrapping_add(data[0])
}
pub fn nested_independent(n: i32) -> i32 {
    let data = vec![vec![n, 2], vec![3, 4]];
    copy_vec(&data, 3).wrapping_mul(100).wrapping_add(data[0][0])
}
pub fn text(n: i32) -> i32 {
    let s = if n % 2 == 0 { "ab" } else { "abc" };
    let owned = s.to_owned();
    owned.len() as i32
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["scalar", "slice_independent", "nested_independent", "text"],
        )
        self.assertEqual(report["verified_samples"], 128)

    def test_real_bodies_differentially(self):
        source = self.root / "to_owned_real.rs"
        source.write_text("""
pub fn leaky_relu(vector: &Vec<f64>, alpha: f64) -> Vec<f64> {
    let mut _vector = vector.to_owned();
    for value in &mut _vector {
        if value < &mut 0. {
            *value *= alpha;
        }
    }
    _vector
}
pub fn theoretical_rot13(text: &str) -> String {
    let mut pos: u8 = 0;
    let mut npos: u8 = 0;
    text.to_owned()
        .chars()
        .map(|mut c| {
            if c.is_ascii_lowercase() {
                pos = c as u8 - b'a';
                npos = (pos + 13) % 26;
                c = (npos + b'a') as char;
                c
            } else {
                c
            }
        })
        .collect()
}
pub fn leaky_real(n: i32) -> i32 {
    let v = vec![-2.0, 0.5, n as f64 / 100.0];
    let out = leaky_relu(&v, 0.1);
    let mut total = 0i32;
    for x in &out {
        total = total.wrapping_mul(31).wrapping_add((x * 1000.0) as i32);
    }
    total
}
pub fn rot13_real(n: i32) -> i32 {
    let text = if n % 2 == 0 { "abcXYZ" } else { "rust" };
    let out = theoretical_rot13(text);
    let mut total = 0i32;
    for c in out.chars() {
        total = total.wrapping_mul(31).wrapping_add(c as i32);
    }
    total
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["leaky_real", "rot13_real"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["leaky_relu"]["todo"])
        self.assertIsNone(items["theoretical_rot13"]["todo"])

    def test_interior_mutability_still_rejected(self):
        source = self.root / "cell_owned.rs"
        source.write_text("""
use std::cell::Cell;
pub fn copy_cells(xs: &Vec<Cell<i32>>) -> i32 {
    xs.to_owned()[0].get()
}
""")
        output = self.root / "cell_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["copy_cells"]["todo"], "to_vec element")


if __name__ == "__main__":
    unittest.main()
