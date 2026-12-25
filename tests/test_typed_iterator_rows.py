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
class TypedIteratorRowTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_shared_rows_differentially(self):
        source = self.root / "iterator_rows.rs"
        source.write_text("""
pub fn row_tuple(n: i32) -> i32 {
    let rows = vec![vec![n as i32, 1], vec![n.wrapping_add(2), 3]];
    let mut total = 0i32;
    for (i, row) in rows.iter().enumerate() {
        total = total
            .wrapping_add((i as i32).wrapping_mul(100))
            .wrapping_add(row[0].wrapping_mul(10))
            .wrapping_add(row[1]);
    }
    total
}
pub fn zip_vec_rows(n: i32) -> i32 {
    let left = vec![vec![n as i32, 1], vec![n.wrapping_add(2), 3]];
    let right = vec![vec![4i32, 5], vec![6, 7]];
    let mut total = 0i32;
    for (a, b) in left.iter().zip(right.iter()) {
        total = total
            .wrapping_add(a[0].wrapping_mul(1000))
            .wrapping_add(a[1].wrapping_mul(100))
            .wrapping_add(b[0].wrapping_mul(10))
            .wrapping_add(b[1]);
    }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["row_tuple", "zip_vec_rows"])
        self.assertEqual(report["verified_samples"], 64)

    def test_real_nearest_centroids_differentially(self):
        source = self.root / "nearest_centroids.rs"
        source.write_text("""
fn distance(x: &[f64], y: &[f64]) -> f64 {
    x.iter().zip(y.iter()).fold(0.0, |dist, (&xi, &yi)| dist + (xi - yi).powi(2))
}
fn nearest_centroids(xs: &[Vec<f64>], centroids: &[Vec<f64>]) -> Vec<usize> {
    xs.iter().map(|xi| {
        let (argmin, _) = centroids.iter().enumerate().fold(
            (0_usize, f64::INFINITY),
            |(min_ix, min_dist), (ix, ci)| {
                let dist = distance(xi, ci);
                if dist < min_dist { (ix, dist) } else { (min_ix, min_dist) }
            },
        );
        argmin
    }).collect()
}
pub fn nearest_real(n: i32) -> i32 {
    let xs = vec![vec![n as f64, 0.0], vec![10.0, 0.0], vec![-10.0, 0.0]];
    let centroids = vec![vec![9.0, 0.0], vec![-9.0, 0.0], vec![0.0, 0.0]];
    let out = nearest_centroids(&xs, &centroids);
    let mut total = 0i32;
    for x in &out {
        total = total.wrapping_mul(10).wrapping_add(*x as i32);
    }
    total
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["nearest_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["nearest_centroids"]["todo"])
        self.assertIsNone(items["distance"]["todo"])

    def test_interior_mutability_still_rejected(self):
        source = self.root / "cell_rows.rs"
        source.write_text("""
use std::cell::Cell;
pub fn cell_rows(rows: &Vec<Cell<i32>>) -> i32 {
    let mut total = 0;
    for (_, row) in rows.iter().enumerate() {
        total += row.get();
    }
    total
}
""")
        output = self.root / "cell_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["cell_rows"]["todo"], "non-scalar iterator tuple")


if __name__ == "__main__":
    unittest.main()
