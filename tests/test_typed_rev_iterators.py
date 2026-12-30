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
class TypedReverseIteratorTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_reverse_slices_differentially(self):
        source = self.root / "rev_slices.rs"
        source.write_text("""
fn small(n: i32) -> i32 { if n < -10 { -10 } else if n > 10 { 10 } else { n } }
fn slice_sum(xs: &[i32]) -> i32 { xs.iter().rev().sum() }
pub fn simple(n: i32) -> i32 { [small(n), 2, 3, 4].iter().rev().sum() }
pub fn slice(n: i32) -> i32 { let xs = [small(n), 2, 3, 4]; slice_sum(&xs) }
pub fn order(n: i32) -> i32 {
    let mut effects = 0;
    let total = [1, 2, 3].iter().rev().map(|x| { effects = effects * 10 + *x; *x }).sum::<i32>();
    total * 1000 + effects
}
pub fn vector(n: i32) -> i32 { vec![small(n), 2, 3].into_iter().rev().sum() }
pub fn enumerate_after(n: i32) -> i32 {
    [small(n), 2, 3].iter().rev().enumerate().map(|(i, x)| (i as i32) * 10 + *x).sum()
}
pub fn fold_order(n: i32) -> i32 {
    [1, 2, 3].iter().rev().fold(small(n), |acc, x| acc * 10 + *x)
}
pub fn chars_sum(n: i32) -> i32 {
    let text = if n % 2 == 0 { "abç" } else { "xy" };
    text.chars().rev().map(|c| c as u32 as i32).sum()
}
pub fn zip_after(n: i32) -> i32 {
    let ys = [1, 2, 3];
    [small(n), 2, 3].iter().rev().zip(&ys).map(|(x, y)| *x * 10 + *y).sum()
}
pub fn empty(n: i32) -> i32 { let xs: [i32; 0] = []; xs.iter().rev().sum::<i32>() + n % 2 }
fn pick_len(n: i32) -> usize { if n < 0 { 0 } else if n > 6 { 6 } else { n as usize } }
pub fn range_sum(n: i32) -> i32 { (1..pick_len(n) + 2).rev().map(|x| x as i32).sum() }
pub fn range_order(n: i32) -> i32 {
    let mut effects = 0;
    let total = (1..4).rev().map(|x| { effects = effects * 10 + x as i32; x as i32 }).sum::<i32>();
    total * 1000 + effects
}
pub fn range_inclusive(n: i32) -> i32 { (1..=pick_len(n) + 1).rev().map(|x| x as i32).sum() }
pub fn range_empty(n: i32) -> i32 { (2..2).rev().map(|x| x as i32).sum::<i32>() + n % 2 }
pub fn range_fold(n: i32) -> i32 { (1..4).rev().fold(n % 2, |acc, x| acc * 10 + x as i32) }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "simple",
                "slice",
                "order",
                "vector",
                "enumerate_after",
                "fold_order",
                "chars_sum",
                "zip_after",
                "empty",
                "range_sum",
                "range_order",
                "range_inclusive",
                "range_empty",
                "range_fold",
            ],
        )
        self.assertEqual(report["verified_samples"], 448)
        self.assertIsNone(items["slice_sum"]["todo"])

    def test_immediate_local_chars_reverse(self):
        source = self.root / "chars.rs"
        source.write_text("""
pub fn reverse_local(text: &str) -> String {
    let chars = text.chars();
    chars.rev().collect()
}
pub fn digits(mut n: u64) -> String {
    let mut out = String::new();
    loop {
        out.push_str(&(n % 2).to_string());
        n /= 2;
        if n == 0 { break; }
    }
    let bits = out.chars();
    bits.rev().collect()
}
pub fn text_probe(n: u64) -> u64 {
    let text = match n % 4 { 0 => "", 1 => "é中𝄞", 2 => "é", _ => "aab" };
    let mut hash = 0u64;
    for b in reverse_local(text).bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(b as u64);
    }
    for b in digits(n).bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(b as u64);
    }
    hash
}
""")
        report, items = self.translate(
            source, self.root / "chars_port", "--verify", "--edges", "--count", "128"
        )
        self.assertIsNone(items["digits"]["todo"])
        self.assertIsNone(items["reverse_local"]["todo"])
        self.assertEqual(report["verified_symbols"], ["text_probe"])
        self.assertEqual(report["verified_samples"], 128)

    def test_real_reverse_body_differentially(self):
        source = self.root / "reverse_real.rs"
        source.write_text("""
pub fn reverse(text: &str) -> String {
    text.chars().rev().collect()
}
pub fn reverse_real(n: i32) -> i32 {
    let text = if n % 3 == 0 { "abc" } else if n % 3 == 1 { "你好" } else { "" };
    reverse(text).len() as i32 + n % 2
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["reverse_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["reverse"]["todo"])


    def test_real_gray_code_body_differentially(self):
        source = self.root / "gray_real.rs"
        source.write_text("""
#[derive(Debug, PartialEq)]
pub enum GrayCodeError {
    ZeroBitCount,
}
pub fn generate_gray_code(n: usize) -> Result<Vec<String>, GrayCodeError> {
    if n == 0 {
        return Err(GrayCodeError::ZeroBitCount);
    }
    let num_codes = 1 << n;
    let mut result = Vec::with_capacity(num_codes);
    for i in 0..num_codes {
        let gray = i ^ (i >> 1);
        let gray_code = (0..n)
            .rev()
            .map(|bit| if gray & (1 << bit) != 0 { '1' } else { '0' })
            .collect::<String>();
        result.push(gray_code);
    }
    Ok(result)
}
pub fn gray_probe(n: i32) -> i32 {
    match generate_gray_code((if n < 0 { 0 } else if n > 5 { 5 } else { n }) as usize) {
        Ok(v) => {
            let mut total = v.len() as i32;
            for x in &v {
                total = (total + x.len() as i32 * 17) % 1000;
            }
            total
        }
        Err(_) => -1,
    }
}
""")
        report, items = self.translate(source, self.root / "gray_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["gray_probe"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["generate_gray_code"]["todo"])

    def test_reverse_limits_are_todos(self):
        source = self.root / "reverse_limits.rs"
        source.write_text("""
pub fn enumerate_before(n: i32) -> i32 {
    [n, 2].iter().enumerate().rev().map(|(_, x)| *x).sum()
}
pub fn mutable(n: i32) -> i32 {
    let mut xs = [n, 2];
    for x in xs.iter_mut().rev() { *x += 1; }
    xs[0] + xs[1]
}
pub fn strings(n: i32) -> i32 {
    [n.to_string(), 2.to_string()].iter().rev().count() as i32
}
pub fn mapped_before(n: i32) -> i32 {
    [n, 2].iter().map(|x| *x + 1).rev().sum()
}
""")
        report, items = self.translate(source, self.root / "limit_port", "--verify")
        self.assertEqual(report["translated"], 3)
        self.assertEqual(report["blocked"], 1)
        self.assertCountEqual(report["verified_symbols"], ["mutable", "mapped_before", "strings"])
        self.assertIn("rev source", items["enumerate_before"]["todo"])
        self.assertIsNone(items["strings"]["todo"])
        self.assertIsNone(items["mapped_before"]["todo"])


if __name__ == "__main__":
    unittest.main()
