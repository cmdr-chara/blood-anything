import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class TypedNamedCallbacks(unittest.TestCase):
    def translate(self, code, *args):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "callbacks.rs"
            source.write_text(code)
            port = root / "port"
            result = subprocess.run([*CLI, source, port, *args], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            return json.loads((port / "translation.json").read_text())

    def test_character_functions(self):
        report = self.translate(r"""
pub fn blank(n: u32) -> u32 {
    let mut calls = 0;
    let s = match n % 4 {
        0 => "",
        1 => " \u{85}\u{a0}\u{2003}\u{3000}",
        2 => " \u{1c}",
        _ => "\u{200b}猫",
    };
    let blank = { calls += 1; s }.chars().all(char::is_whitespace);
    let width = s.chars().map(char::len_utf8).sum::<usize>();
    calls + 2 * blank as u32 + 4 * width as u32
}
pub fn ascii(n: u32) -> u32 {
    let s = if n % 2 == 0 { "éA9\u{130}F" } else { "\t\u{b}\u{c} " };
    let hex = s.chars().filter(char::is_ascii_hexdigit).count();
    let spaces = s.bytes().filter(u8::is_ascii_whitespace).count();
    let digits = s.as_bytes().iter().any(u8::is_ascii_digit);
    hex as u32 + 16 * spaces as u32 + 256 * digits as u32
}
pub fn numeric(n: u32) -> u32 {
    let s = if n % 2 == 0 { "猫é" } else { "a௧" };
    s.chars().any(char::is_numeric) as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertCountEqual(report["verified_symbols"], ["blank", "ascii", "numeric"])
        self.assertEqual(report["verified_samples"], 120)

    def test_reject_dynamic_or_effectful_items(self):
        report = self.translate(r"""
pub fn dynamic(s: &str, f: fn(char) -> bool) -> bool { s.chars().all(f) }
fn is_whitespace(c: char) -> bool { c == 'x' }
pub fn effects(s: &str) -> usize {
    let mut calls = 0;
    let ok = s.chars().all({ calls += 1; is_whitespace });
    calls + ok as usize
}
pub fn effects_std(s: &str) -> usize {
    let mut calls = 0;
    let n = s.chars().filter({ calls += 1; char::is_ascii_digit }).count();
    calls + n
}
""")
        items = {f["name"]: f for f in report["functions"]}
        for name in ["dynamic", "effects", "effects_std"]:
            self.assertEqual(items[name]["todo"], "iterator callback is not a closure", name)


if __name__ == "__main__":
    unittest.main()
