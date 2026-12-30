import json
import os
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


SOURCE = r'''
pub fn extend_slice(chars: Vec<char>) -> String {
    let mut out = String::new();
    out.extend(&chars[1..4]);
    out
}
pub fn extend_iter(chars: Vec<char>) -> String {
    let mut out = String::new();
    out.extend(chars.iter());
    out
}
pub fn extend_owned(chars: Vec<char>) -> String {
    let mut out = String::new();
    out.extend(chars);
    out
}
pub fn extend_chars() -> String {
    let mut out = String::new();
    out.extend("aé".chars());
    out
}
pub fn extend_map(chars: Vec<char>) -> String {
    let mut out = String::new();
    out.extend(chars.iter().map(|c| c.to_ascii_lowercase()));
    out
}
pub fn extend_reuse(chars: Vec<char>) -> (String, usize) {
    let mut out = String::new();
    out.extend(chars.iter());
    let n = chars.len();
    (out, n)
}
pub fn extend_mut(mut chars: Vec<char>) -> (String, usize) {
    let mut out = String::new();
    out.extend(chars.iter());
    chars.clear();
    (out, chars.len())
}
pub fn replace_digit_escapes(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%'
            && chars.get(i + 1) == Some(&'%')
            && chars.get(i + 2).is_some_and(char::is_ascii_digit)
        {
            let mut j = i + 2;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            out.push('%');
            out.extend(&chars[i + 2..j]);
            out.push_str("$s");
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(extend_slice(vec!['x', 'é', '%', '1', 'λ']), "é%1");
    assert_eq!(extend_iter(vec!['a', 'é', 'λ']), "aéλ");
    assert_eq!(extend_owned(vec!['z', '%']), "z%");
    assert_eq!(extend_chars(), "aé");
    assert_eq!(extend_map(vec!['A', 'É', 'X']), "aÉx");
    assert_eq!(extend_reuse(vec!['a', 'é']), ("aé".to_string(), 2));
    assert_eq!(extend_mut(vec!['a', 'b']), ("ab".to_string(), 0));
    assert_eq!(replace_digit_escapes("%%12 %%%%1"), "%12$s %%%1$s");
    assert_eq!(replace_digit_escapes(""), "");
    assert_eq!(replace_digit_escapes("%1 %%a %%"), "%1 %%a %%");
    assert_eq!(replace_digit_escapes("%%0 %%123x"), "%0$s %123$sx");
    assert_eq!(replace_digit_escapes("é%%12λ"), "é%12$sλ");
}
'''

TEST = r'''namespace baport
test "string extend chars" {
    assert extend_slice([120u32, 233u32, 37u32, 49u32, 955u32]) == "é%1"
    assert extend_iter([97u32, 233u32, 955u32]) == "aéλ"
    assert extend_owned([122u32, 37u32]) == "z%"
    assert extend_chars() == "aé"
    assert extend_map([65u32, 201u32, 88u32]) == "aÉx"
    let reused = extend_reuse([97u32, 233u32])
    assert reused.0 == "aé"
    assert reused.1 == 2u64
    let mutated = extend_mut([97u32, 98u32])
    assert mutated.0 == "ab"
    assert mutated.1 == 0u64
    assert replace_digit_escapes("%%12 %%%%1") == "%12\u{24}s %%%1\u{24}s"
    assert replace_digit_escapes("") == ""
    assert replace_digit_escapes("%1 %%a %%") == "%1 %%a %%"
    assert replace_digit_escapes("%%0 %%123x") == "%0\u{24}s %123\u{24}sx"
    assert replace_digit_escapes("é%%12λ") == "é%12\u{24}sλ"
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringExtendChars(unittest.TestCase):
    def test_char_sources_and_digit_escape_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "extend_slice",
                "extend_iter",
                "extend_owned",
                "extend_chars",
                "extend_map",
                "extend_reuse",
                "extend_mut",
                "replace_digit_escapes",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "string_extend_chars_test.blood").write_text(TEST)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "string_extend_chars_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
