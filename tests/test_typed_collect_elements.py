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
class TypedCollectElementTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_nested_vector_and_tuple_collections_differentially(self):
        source = self.root / "collect_elements.rs"
        source.write_text("""
fn get_minor(matrix: &[Vec<i32>], row: usize, col: usize) -> Vec<Vec<i32>> {
    matrix.iter().enumerate()
        .filter(|(i, _)| *i != row)
        .map(|(_, r)| {
            r.iter().enumerate()
                .filter(|(j, _)| *j != col)
                .map(|(_, &val)| val)
                .collect()
        })
        .collect()
}
pub fn minor_real(n: i32) -> i32 {
    let matrix = vec![vec![n, 2, 3], vec![4, 5, 6], vec![7, 8, 9]];
    let out = get_minor(&matrix, 1, 1);
    let mut total = out.len() as i32;
    for row in &out {
        for x in row {
            total = total.wrapping_mul(31).wrapping_add(*x);
        }
    }
    total
}
pub fn tuple_collect(n: i32) -> i32 {
    let xs = [1i32, 2, 3];
    let out: Vec<(u64, i32)> = xs.iter().enumerate()
        .map(|(i, x)| (i as u64, x.wrapping_add(n)))
        .collect();
    let mut total = 0i32;
    for (i, x) in &out {
        total = total.wrapping_mul(10).wrapping_add(*i as i32).wrapping_add(*x);
    }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["minor_real", "tuple_collect"])
        self.assertEqual(report["verified_samples"], 64)

    def test_real_recompute_centroids_differentially(self):
        source = self.root / "recompute_centroids.rs"
        source.write_text("""
fn recompute_centroids(xs: &[Vec<f64>], clustering: &[usize], k: usize) -> Vec<Vec<f64>> {
    let ndims = xs[0].len();
    (0..k).map(|cluster_ix| {
        let mut centroid: Vec<f64> = vec![0.0; ndims];
        let mut n_cluster: f64 = 0.0;
        xs.iter().zip(clustering.iter()).for_each(|(xi, &zi)| {
            if zi == cluster_ix {
                n_cluster += 1.0;
                xi.iter().enumerate().for_each(|(j, &x_ij)| {
                    centroid[j] += x_ij;
                });
            }
        });
        centroid.iter().map(|&c_j| c_j / n_cluster).collect()
    }).collect()
}
pub fn recompute_real(n: i32) -> i32 {
    let xs = vec![vec![n as f64, 0.0], vec![2.0, 0.0], vec![10.0, 0.0]];
    let clustering = vec![0usize, 0, 1];
    let out = recompute_centroids(&xs, &clustering, 2);
    let mut total = out.len() as i32;
    for row in &out {
        for x in row {
            total = total.wrapping_mul(31).wrapping_add((x * 100.0) as i32);
        }
    }
    total
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["recompute_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["recompute_centroids"]["todo"])

    def test_interior_mutability_still_rejected(self):
        source = self.root / "cell_collect.rs"
        source.write_text("""
use std::cell::Cell;
pub fn collect_cell(rows: &Vec<Cell<i32>>) -> usize {
    let out: Vec<&Cell<i32>> = rows.iter().collect();
    out.len()
}
""")
        output = self.root / "cell_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["collect_cell"]["todo"], "collect element")


if __name__ == "__main__":
    unittest.main()
