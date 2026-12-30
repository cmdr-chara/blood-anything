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
class TypedPanicAssertTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_asserts_keep_condition_effects_differentially(self):
        source = self.root / "panic_assert.rs"
        source.write_text("""
pub fn assert_lit(n: i32) -> i32 {
    let n = if n == 0 { 1 } else { n };
    assert!(n != 0, "zero");
    n
}
pub fn assert_fmt(n: i32) -> i32 {
    let n = if n == 0 { 1 } else { n };
    assert!(n != 0, "zero {}", n.wrapping_add(1));
    n
}
pub fn direct(n: i32) -> i32 {
    let n = if n == 0 { 1 } else { n };
    if n == 0 { panic!("bad {}", n) }
    n
}
pub fn condition_effects(n: i32) -> i32 {
    let even = if n % 2 == 0 { n } else { n.wrapping_add(1) };
    let mut calls = 0i32;
    assert!({ calls = calls.wrapping_add(1); even % 2 == 0 }, "odd {}", even);
    calls.wrapping_mul(100).wrapping_add(even % 3)
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["assert_lit", "assert_fmt", "direct", "condition_effects"],
        )
        self.assertEqual(report["verified_samples"], 128)

    def test_real_aliquot_and_combinations_differentially(self):
        source = self.root / "panic_real.rs"
        source.write_text("""
fn aliquot_sum_impl(number: u64) -> u64 {
    if number == 0 {
        panic!("Input has to be positive.")
    }
    (1..=number / 2).filter(|&d| number.is_multiple_of(d)).sum()
}
fn combinations_impl(n: i64, k: i64) -> i64 {
    if n < 0 || k < 0 {
        panic!("Please insert positive values");
    }
    let mut res: i64 = 1;
    for i in 0..k {
        res *= n - i;
        res /= i + 1;
    }
    res
}
pub fn aliquot_real(n: i32) -> i32 {
    let number = (((n % 97) + 97) % 97 + 1) as u64;
    (aliquot_sum_impl(number) % 1000) as i32
}
pub fn combinations_real(n: i32) -> i32 {
    let n = (((n % 13) + 13) % 13) as i64 + 1;
    let k = (n % 4) + 1;
    (combinations_impl(n, k) % 1000) as i32
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["aliquot_real", "combinations_real"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["aliquot_sum_impl"]["todo"])
        self.assertIsNone(items["combinations_impl"]["todo"])

    def test_owned_text_in_a_panic_arm(self):
        source = self.root / "owned_text.rs"
        source.write_text("""
pub struct Config { name: String, value: Option<i32> }
impl Config {
    pub fn get(&self) -> i32 {
        match self.value {
            Some(n) => n,
            None => panic!("{} has no value", self.name),
        }
    }
}
pub fn sample(n: i32) -> i32 {
    Config { name: String::new(), value: Some(n) }.get()
}
pub struct Custom(pub i32);
impl std::fmt::Display for Custom {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::process::abort()
    }
}
pub fn custom(x: Custom) { panic!("custom {}", x) }
""")
        port = self.root / "owned_port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertIn("sample", report["verified_symbols"])
        self.assertIsNone(items["Config_get"]["todo"])
        self.assertIn("panic_fmt", items["custom"]["todo"])
        (port / "missing_test.blood").write_text("""namespace baport
test "missing value" {
    let missing = Config { name: "missing", value: .None }
    let value = Config_get(missing)
}
""")
        blood = subprocess.run(
            ["blood", "test", "--engine", "vm"], cwd=port, capture_output=True, text=True
        )
        self.assertNotEqual(blood.returncode, 0)
        self.assertIn("failed=1", blood.stdout + blood.stderr)

    def test_formatted_panic_traps_instead_of_vanishing(self):
        source = self.root / "panic_shape.rs"
        source.write_text("""
pub fn shape(n: i32) -> i32 {
    if n == i32::MIN { panic!("bad {}", n) }
    n
}
""")
        output = self.root / "shape_port"
        subprocess.run([*CLI, source, output], check=True)
        blood = (output / "port.blood").read_text()
        self.assertIn("assert false", blood)


if __name__ == "__main__":
    unittest.main()
