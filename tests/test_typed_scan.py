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
class TypedScanTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_scan_differentially(self):
        source = self.root / "scan.rs"
        source.write_text("""
fn small(n: i32) -> i32 { if n < -10 { -10 } else if n > 10 { 10 } else { n } }
pub fn prefix(n: i32) -> i32 {
    [small(n), 2, 3].iter().scan(0, |acc, x| { *acc += *x; Some(*acc) }).sum()
}
pub fn none_stops_terminal(n: i32) -> i32 {
    let out: Vec<i32> = (1..=4).scan(0, |acc, x| {
        *acc += x;
        if x == 2 { None } else { Some(*acc) }
    }).collect();
    out.len() as i32 * 100 + out.iter().sum::<i32>() + n % 2
}
pub fn state_order(n: i32) -> i32 {
    let mut effects = 0usize;
    let total = ({ effects = effects * 10 + 3; [1, 2, 3] }).iter().scan(
        { effects = effects * 10 + 1; small(n) },
        |acc, x| { *acc += *x; Some(*acc) },
    ).sum::<i32>();
    (effects * 100) as i32 + total
}
pub fn collect_vec(n: i32) -> i32 {
    let xs: Vec<i32> = [small(n), 2, 3].iter().scan(1, |acc, x| {
        *acc *= *x;
        Some(*acc)
    }).collect();
    xs.len() as i32 * 100 + xs.iter().sum::<i32>()
}
pub fn downstream_filter(n: i32) -> i32 {
    [small(n), 2, 3].iter().scan(0, |acc, x| { *acc += *x; Some(*acc) })
        .filter(|x| *x % 2 == 0)
        .sum()
}
pub fn indexed_source(n: i32) -> i32 {
    let matrix = vec![vec![small(n), 2], vec![3, 4]];
    matrix[(((n % 2) + 2) % 2) as usize].iter().scan(0, |acc, x| {
        *acc += *x;
        Some(*acc)
    }).sum()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "prefix", "none_stops_terminal", "state_order", "collect_vec",
                "downstream_filter", "indexed_source",
            ],
        )
        self.assertEqual(report["verified_samples"], 192)


    def test_real_scan_body_differentially(self):
        source = self.root / "scan_real.rs"
        source.write_text("""
use std::cmp::min;
#[derive(Debug, PartialEq, Eq)]
pub enum MatrixError {
    EmptyMatrix,
    NonRectangularMatrix,
}
pub fn minimum_cost_path(matrix: Vec<Vec<usize>>) -> Result<usize, MatrixError> {
    if !matrix.iter().all(|row| row.len() == matrix[0].len()) {
        return Err(MatrixError::NonRectangularMatrix);
    }
    if matrix.is_empty() || matrix.iter().all(|row| row.is_empty()) {
        return Err(MatrixError::EmptyMatrix);
    }
    let mut cost = matrix[0]
        .iter()
        .scan(0, |acc, &val| {
            *acc += val;
            Some(*acc)
        })
        .collect::<Vec<_>>();
    for row in matrix.iter().skip(1) {
        cost[0] += row[0];
        for col in 1..matrix[0].len() {
            cost[col] = row[col] + min(cost[col - 1], cost[col]);
        }
    }
    Ok(cost[matrix[0].len() - 1])
}
pub fn cost_real(n: i32) -> i32 {
    let matrix = if n % 2 == 0 {
        vec![vec![2usize, 1, 4], vec![2, 1, 3], vec![3, 2, 1]]
    } else {
        vec![vec![1usize, 2], vec![3, 1]]
    };
    match minimum_cost_path(matrix) { Ok(x) => x as i32, Err(_) => -1 }
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["cost_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["minimum_cost_path"]["todo"])

    def test_scan_limits_are_todos(self):
        source = self.root / "scan_limits.rs"
        source.write_text("""
#[derive(Copy, Clone)]
struct N(i32);
pub fn noncopy(n: i32) -> i32 {
    [n].iter().scan(0, |_acc, x| Some(N(*x))).count() as i32
}
pub fn mutable_item(n: i32) -> i32 {
    let mut xs = [n];
    xs.iter_mut().scan(0, |acc, x| { *acc += *x; Some(*acc) }).sum()
}
""")
        report, items = self.translate(source, self.root / "limit_port")
        # A Copy scalar struct is plain data and is copied exactly.
        self.assertEqual(report["translated"], 2)
        self.assertEqual(report["blocked"], 0)
        self.assertIsNone(items["noncopy"]["todo"])
        self.assertIsNone(items["mutable_item"]["todo"])


if __name__ == "__main__":
    unittest.main()
