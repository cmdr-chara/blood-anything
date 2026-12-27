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
class TypedToStringTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_scalar_to_string_differentially(self):
        source = self.root / "to_string.rs"
        source.write_text("""
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
fn score(s: &str) -> i32 {
    let mut hash = 0i32;
    for c in s.chars() { hash = hash.wrapping_mul(31).wrapping_add(c as i32); }
    hash
}
pub fn signed_string(n: i32) -> i32 { score(&n.to_string()) }
pub fn unsigned_string(n: i32) -> i32 {
    let x = (pos(n, 1000) as u64).wrapping_mul(37);
    score(&x.to_string())
}
pub fn bool_char_string(n: i32) -> i32 {
    score(&(n % 2 == 0).to_string()) + score(&'ß'.to_string())
}
pub fn char_repeat(n: i32) -> i32 {
    score(&('x'.to_string().repeat((pos(n, 7) + 1) as usize)))
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["signed_string", "unsigned_string", "bool_char_string", "char_repeat"],
        )
        self.assertEqual(report["verified_samples"], 128)

    def test_real_octal_and_run_length_differentially(self):
        source = self.root / "to_string_real.rs"
        source.write_text("""
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
fn score(s: &str) -> i32 {
    let mut hash = 0i32;
    for c in s.chars() { hash = hash.wrapping_mul(31).wrapping_add(c as i32); }
    hash
}
pub fn decimal_to_octal(decimal_num: u64) -> String {
    if decimal_num == 0 { return "0".to_string(); }
    let mut num = decimal_num;
    let mut octal = String::new();
    while num > 0 {
        let remainder = num % 8;
        octal.push_str(&remainder.to_string());
        num /= 8;
    }
    octal.chars().rev().collect()
}
pub fn octal_real(n: i32) -> i32 {
    score(&decimal_to_octal(pos(n, 1000) as u64))
}
pub fn run_length_encoding(target: &str) -> String {
    if target.trim().is_empty() { return "".to_string(); }
    let mut count: i32 = 0;
    let mut base_character: String = "".to_string();
    let mut encoded_target = String::new();
    for c in target.chars() {
        if base_character == *"" { base_character = c.to_string(); }
        if c.to_string() == base_character {
            count += 1;
        } else {
            encoded_target.push_str(&count.to_string());
            count = 1;
            encoded_target.push_str(&base_character);
            base_character = c.to_string();
        }
    }
    encoded_target.push_str(&count.to_string());
    encoded_target.push_str(&base_character);
    encoded_target
}
pub fn rle_real(n: i32) -> i32 {
    let s = match pos(n, 4) {
        0 => "aaabbc", 1 => "x", 2 => "ßßaaxx", _ => "  ",
    };
    score(&run_length_encoding(s))
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["octal_real", "rle_real"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["decimal_to_octal"]["todo"])
        self.assertIsNone(items["run_length_encoding"]["todo"])

    def test_float_to_string_length_differentially(self):
        source = self.root / "float_string.rs"
        source.write_text("""
pub fn float_string(n: i32) -> usize {
    (n as f64).to_string().len()
}
pub fn float_length(n: i32) -> i32 {
    float_string(n) as i32
}
""")
        output = self.root / "float_port"
        report, items = self.translate(source, output, "--verify", "--edges")
        self.assertIsNone(items["float_string"]["todo"])
        self.assertEqual(report["verified_symbols"], ["float_length"])
        self.assertEqual(report["verified_samples"], 32)


if __name__ == "__main__":
    unittest.main()
