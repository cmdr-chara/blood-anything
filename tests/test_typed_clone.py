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
class TypedCloneTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_clone_independence_differentially(self):
        source = self.root / "clone.rs"
        source.write_text("""
#[derive(Clone, Copy, PartialEq)]
enum Players { X, O, Blank }
pub fn nested_clone(n: i32) -> i32 {
    let original = vec![vec![n, 1], vec![2, 3]];
    let mut copy = original.clone();
    copy[0][0] = copy[0][0].wrapping_add(10);
    original[0][0].wrapping_mul(100).wrapping_add(copy[0][0])
}
pub fn enum_board(n: i32) -> i32 {
    let board = vec![vec![Players::X, Players::Blank], vec![Players::O, Players::Blank]];
    let mut copy = board.to_owned();
    copy[0][1] = if n % 2 == 0 { Players::X } else { Players::O };
    let mut total = board.len() as i32;
    for row in &copy {
        for x in row {
            total = total.wrapping_mul(10).wrapping_add(match x {
                Players::X => 1, Players::O => 2, Players::Blank => 0,
            });
        }
    }
    total
}
pub fn scalar_clone(n: i32) -> i32 {
    let x = n.wrapping_add(1);
    x.clone()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["nested_clone", "enum_board", "scalar_clone"]
        )
        self.assertEqual(report["verified_samples"], 96)

    def test_real_kmeans_differentially(self):
        source = self.root / "kmeans.rs"
        source.write_text("""
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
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
pub fn kmeans(xs: Vec<Vec<f64>>, k: usize) -> Vec<usize> {
    assert!(xs.len() >= k);
    let n_per_cluster: usize = xs.len() / k;
    let centroids: Vec<Vec<f64>> = (0..k).map(|j| xs[j * n_per_cluster].clone()).collect();
    let mut clustering = nearest_centroids(&xs, &centroids);
    loop {
        let centroids = recompute_centroids(&xs, &clustering, k);
        let new_clustering = nearest_centroids(&xs, &centroids);
        if new_clustering.iter().zip(clustering.iter()).all(|(&za, &zb)| za == zb) {
            return clustering;
        }
        clustering = new_clustering;
    }
}
pub fn kmeans_real(n: i32) -> i32 {
    let tweak = (pos(n, 20) as f64) / 100.0;
    let xs = vec![
        vec![-1.1 - tweak], vec![-1.2], vec![-1.3], vec![-1.4],
        vec![1.1], vec![1.2], vec![1.3], vec![1.4],
    ];
    let out = kmeans(xs, 2);
    let mut total = out.len() as i32;
    for x in &out { total = total.wrapping_mul(10).wrapping_add(*x as i32); }
    total
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["kmeans_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["kmeans"]["todo"])

    def test_recursive_shared_structure_only_clones_visible_fields(self):
        source = self.root / "recursive_clone.rs"
        source.write_text("""
#[derive(Clone, Copy)]
struct Link {
    next: Option<&'static Link>,
    value: i32,
}
pub fn clone_link(link: &Link) -> i32 {
    let copy = link.clone();
    copy.value
}
pub fn follow_link(link: &Link) -> i32 {
    let copy = link.clone();
    copy.next.unwrap().value
}
""")
        output = self.root / "recursive_port"
        _, items = self.translate(source, output)
        self.assertIsNone(items["clone_link"]["todo"])
        self.assertIsNotNone(items["follow_link"]["todo"])
        self.assertIn("struct LinkView { value: i32 }", (output / "port.blood").read_text())

        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + """
static CYCLE: Link = Link { next: Some(&CYCLE), value: 42 };
fn main() {
    for link in [&CYCLE, &Link { next: None, value: -1 }] {
        println!("    assert clone_link(LinkView {{ value: {} }}) == {}", link.value, clone_link(link));
    }
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        assertions = subprocess.check_output([binary], text=True)
        (output / "link_test.blood").write_text(
            'namespace baport\ntest "clone the visible field" {\n' + assertions + '}\n'
        )
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native-db"],
            cwd=output, text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)


if __name__ == "__main__":
    unittest.main()
