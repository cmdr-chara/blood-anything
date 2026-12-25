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
class StdSubslice(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_subslice_shapes_verify(self):
        source = self.root / "subslice.rs"
        source.write_text("""
pub fn copy_range(seed: u64) -> u64 {
    let mut digest = [0u32; 8];
    let words = [1u32, 2, 3, 4];
    let i = (seed % 2) as usize;
    digest[i * 4..i * 4 + 4].copy_from_slice(&words);
    digest.iter().fold(0u64, |a, &w| a.wrapping_mul(31).wrapping_add(w as u64))
}
pub fn copy_to(seed: u64) -> u64 {
    let mut w = [0u32; 20];
    let m = [7u32; 16];
    w[..16].copy_from_slice(&m);
    w.iter().fold(seed, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn copy_from(seed: u64) -> u64 {
    let mut tmp = [0u32; 6];
    let start = (seed % 3) as usize;
    let len = 6 - start;
    let mut src = [0u32; 6];
    let mut i = 0usize;
    while i < 6 {
        src[i] = (i + 5) as u32;
        i += 1;
    }
    tmp[start..].copy_from_slice(&src[..len]);
    tmp.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn sort_range(seed: u64) -> u64 {
    let mut v = vec![9u32, 7, 5, 3, 1, 8, 6, 4, 2, 0];
    let a = (seed % 3) as usize;
    v[a + 1..a + 5].sort();
    v.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn sort_unstable_seed(seed: u64) -> u64 {
    let mut v = vec![9u32, 7, 5, 3, 1, 8, 6, 4, 2, 0];
    v.sort_unstable();
    v.iter().fold(seed, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn sort_strs_seed(seed: u64) -> u64 {
    let mut v: Vec<&str> = vec!["pear", "apple", "banana"];
    v.sort();
    v.iter().fold(seed, |a, s| a.wrapping_mul(31).wrapping_add(s.len() as u64))
}
pub fn fill_seed(seed: u64) -> u64 {
    let mut v = vec![0u32; 6];
    let value = (seed % 100) as u32;
    v.fill(value);
    v[2..4].fill(value.wrapping_add(1));
    v.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn swap_seed(seed: u64) -> u64 {
    let mut v = vec![10u32, 20, 30, 40, 50];
    let a = (seed % 5) as usize;
    let b = ((seed / 5) % 5) as usize;
    v.swap(a, b);
    v.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
""")
        output = self.root / "out"
        report, functions = self.translate(
            source, output, "--verify", "--edges", "--count", "200"
        )
        self.assertEqual(
            report["verified_symbols"],
            [
                "copy_range",
                "copy_to",
                "copy_from",
                "sort_range",
                "sort_unstable_seed",
                "sort_strs_seed",
                "fill_seed",
                "swap_seed",
            ],
        )

    def test_inclusive_range_stays_todo(self):
        source = self.root / "incl.rs"
        source.write_text("""
pub fn sort_inclusive(v: &mut Vec<u32>) {
    v[1..=2].sort();
}
""")
        output = self.root / "out"
        _, functions = self.translate(source, output)
        self.assertIsNotNone(functions["sort_inclusive"].get("todo"))

    def test_reversed_range_stays_todo(self):
        source = self.root / "rev.rs"
        source.write_text("""
use std::ops::Range;
pub fn copy_reversed(v: &mut Vec<u32>, src: &[u32]) {
    v[Range { end: 4, start: 1 }].copy_from_slice(src);
}
""")
        output = self.root / "out"
        _, functions = self.translate(source, output)
        self.assertIsNotNone(functions["copy_reversed"].get("todo"))

    def test_fill_non_scalar_stays_todo(self):
        source = self.root / "fillns.rs"
        source.write_text("""
pub fn fill_strings(v: &mut Vec<String>, x: String) {
    v.fill(x);
}
""")
        output = self.root / "out"
        _, functions = self.translate(source, output)
        self.assertEqual(
            functions["fill_strings"].get("todo"), "fill of a non-scalar element"
        )

    def test_subslice_sort_non_scalar_stays_todo(self):
        source = self.root / "sortns.rs"
        source.write_text("""
pub fn sort_vecs(v: &mut Vec<Vec<u32>>) {
    v[1..3].sort();
}
""")
        output = self.root / "out"
        _, functions = self.translate(source, output)
        self.assertEqual(
            functions["sort_vecs"].get("todo"), "sort of a non-scalar element"
        )

    def test_subslice_start_beyond_the_end_stops(self):
        source = self.root / "beyond.rs"
        source.write_text("""
pub fn fill_from(n: usize) -> i32 { let mut d = [1, 2, 3, 4]; d[n..].fill(9); d[0] ^ d[3] }
pub fn sort_from(n: usize) -> i32 { let mut d = [1, 2, 3, 4]; d[n..].sort(); d[0] ^ d[3] }
""")
        output = self.root / "out"
        _, functions = self.translate(source, output)
        self.assertEqual([n for n, f in functions.items() if f.get("todo")], [])
        (output / "edge_test.blood").write_text(
            "namespace baport\n"
            'test "at the end" { assert fill_from(4) == 5\n assert sort_from(4) == 5 }\n'
        )
        run = subprocess.run(["blood", "test"], cwd=output, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        for name in ["fill_from", "sort_from"]:
            (output / "edge_test.blood").write_text(
                f'namespace baport\ntest "past the end" {{ let v = {name}(5)\n assert v == v }}\n'
            )
            run = subprocess.run(["blood", "test"], cwd=output, capture_output=True, text=True)
            self.assertIn("failed=1", run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
