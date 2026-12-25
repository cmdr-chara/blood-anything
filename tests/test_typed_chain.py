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
class TypedChainTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_chars_chain_differentially(self):
        source = self.root / "chain.rs"
        source.write_text("""
fn small(n: i32) -> i32 { if n < -10 { -10 } else if n > 10 { 10 } else { n } }
pub fn simple(n: i32) -> i32 {
    let take = (small(n) % 4 + 4) % 4;
    let out: String = "abcd".chars().take(take as usize).chain("xy".chars()).collect();
    out.len() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>()
}
pub fn zero(n: i32) -> i32 {
    let out: String = "ab".chars().take(0).chain("ç".chars()).collect();
    out.chars().count() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>() + n % 2
}
pub fn no_take(n: i32) -> i32 {
    let out: String = "a".chars().chain("β".chars()).collect();
    out.len() as i32 + out.chars().count() as i32 * 10 + n % 2
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["simple", "zero", "no_take"])
        self.assertEqual(report["verified_samples"], 96)

    def test_real_limit_string_len_differentially(self):
        source = self.root / "chain_real.rs"
        source.write_text("""
fn limit_string_len(s: &str, len: usize) -> String {
    let s_char_len = s.chars().count();
    if s_char_len > len {
        s.chars().take(len).chain("...".chars()).collect()
    } else {
        s.into()
    }
}
pub fn limit_real(n: i32) -> i32 {
    let text = if n % 2 == 0 { "abcdef" } else { "ab" };
    let out = limit_string_len(text, 4);
    out.len() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>()
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["limit_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["limit_string_len"]["todo"])

    def test_chain_limits_are_todos(self):
        source = self.root / "chain_limits.rs"
        source.write_text("""
pub fn arrays(n: i32) -> i32 {
    [n].iter().chain([2].iter()).sum()
}
pub fn mapped(n: i32) -> i32 {
    "a".chars().map(|c| c).chain("b".chars()).count() as i32
}
""")
        report, items = self.translate(source, self.root / "limit_port")
        self.assertEqual(report["translated"], 0)
        self.assertEqual(report["blocked"], 2)
        self.assertIn("chain source", items["arrays"]["todo"])
        self.assertIn("chain source", items["mapped"]["todo"])


if __name__ == "__main__":
    unittest.main()
