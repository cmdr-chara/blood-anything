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
class TypedAppendTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_append_differentially(self):
        source = self.root / "append.rs"
        source.write_text("""
fn make(n: i32) -> Vec<i32> { vec![n, 2] }
pub fn temporary(n: i32) -> i32 {
    let mut x = vec![1];
    x.append(&mut make(n));
    let mut total = x.len() as i32;
    for value in &x { total = total.wrapping_mul(10).wrapping_add(*value); }
    total
}
pub fn direct_source_is_cleared(n: i32) -> i32 {
    let mut x = vec![1];
    let mut y = vec![n, 2];
    x.append(&mut y);
    (x.len() as i32).wrapping_mul(100).wrapping_add(y.len() as i32)
}
pub fn nested(n: i32) -> i32 {
    let mut x = vec![vec![1]];
    x.append(&mut vec![vec![n], vec![3]]);
    let mut total = x.len() as i32;
    for row in &x { total = total.wrapping_mul(10).wrapping_add(row[0]); }
    total
}
pub fn bools(n: i32) -> i32 {
    let mut x = vec![true];
    x.append(&mut vec![n % 2 == 0, false]);
    x.iter().filter(|value| **value).count() as i32
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["temporary", "direct_source_is_cleared", "nested", "bools"],
        )
        self.assertEqual(report["verified_samples"], 128)

    def test_real_list_subset_differentially(self):
        source = self.root / "subset.rs"
        source.write_text("""
pub fn list_subset(
    set: &[i32], n: usize, r: usize, index: usize, data: &mut [i32], i: usize,
) -> Vec<Vec<i32>> {
    let mut res = Vec::new();
    if i == r {
        let mut subset = Vec::new();
        for j in data.iter().take(r) { subset.push(*j); }
        res.push(subset);
        return res;
    }
    if index >= n { return res; }
    data[i] = set[index];
    res.append(&mut list_subset(set, n, r, index + 1, data, i + 1));
    res.append(&mut list_subset(set, n, r, index + 1, data, i));
    res
}
pub fn subset_real(n: i32) -> i32 {
    let set = [n % 17, 2, 3, 4];
    let mut data = [0, 0];
    let out = list_subset(&set, 4, 2, 0, &mut data, 0);
    let mut total = out.len() as i32;
    for row in &out {
        for x in row { total = total.wrapping_mul(31).wrapping_add(*x); }
    }
    total
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["subset_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["list_subset"]["todo"])

    def test_interior_mutability_still_rejected(self):
        source = self.root / "cell_append.rs"
        source.write_text("""
use std::cell::Cell;
pub fn append_cell(n: i32) -> usize {
    let mut x = vec![Cell::new(n)];
    x.append(&mut vec![Cell::new(1)]);
    x.len()
}
""")
        output = self.root / "cell_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(
            items["append_cell"]["todo"],
            "append requires a direct receiver and copyable data",
        )


if __name__ == "__main__":
    unittest.main()
