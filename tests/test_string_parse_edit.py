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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringParseEdit(unittest.TestCase):
    def translate(self, root, source):
        port = root / "port"
        subprocess.run([*CLI, source, port, "--verify"], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_from_str_discarded_error_and_truncate(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "text.rs"
            source.write_text(r"""
use std::str::FromStr;

pub fn truncate_unicode(text: &mut String, length: usize) {
    text.truncate(length);
}

fn suffix_number(text: &str, after: &str) -> Option<usize> {
    let start = text.find(after)? + after.len();
    match usize::from_str(&text[start..]) {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

fn truncate_len(n: u32) -> usize {
    let mut text = String::new();
    text.push('a');
    if n % 2 == 1 { text.push('b') }
    if n % 3 == 0 { text.push('c') }
    text.truncate(n as usize);
    text.len()
}

fn truncate_after_effect(n: u32) -> usize {
    let mut text = String::from("abcdef");
    let mut limit = n % 5;
    if n % 2 == 0 {
        text.push('x');
        limit += 1;
    }
    text.truncate(limit as usize);
    text.len()
}

pub fn parse_and_truncate(n: u32) -> u32 {
    let mut text = if n % 2 == 0 {
        String::from("error at line 12 column 3")
    } else {
        String::from("error at line 999999999999999999999999 column 3")
    };
    let line = suffix_number(&text, "line ").map(|line| line as u32).unwrap_or(17);
    let keep = if n % 2 == 0 { 5 } else { text.len() + 2 };
    text.truncate(keep);
    line + text.len() as u32 + truncate_len(n) as u32 + truncate_after_effect(n) as u32
}

pub fn parse_discard(n: u32) -> u32 {
    let text = if n % 3 == 0 { "12" } else if n % 3 == 1 { "bad" } else { "999999999999999999999999" };
    match usize::from_str(text) {
        Ok(value) => value as u32 + 1,
        Err(_) => 0,
    }
}

pub fn boxed_len(n: u32) -> u32 {
    let mut text = String::new();
    text.push('x');
    if n % 2 == 1 { text.push('y') }
    let boxed = text.into_boxed_str();
    boxed.len() as u32
}

fn generic_to_string<T: ToString>(value: T) -> String {
    value.to_string()
}

pub fn generic_text(n: u32) -> u32 {
    generic_to_string(if n % 2 == 0 { "ab" } else { "abc" }).len() as u32
}

fn double_deref(key: &String) -> &str {
    &**key
}

pub fn string_deref_len(n: u32) -> u32 {
    let mut text = String::from("ab");
    if n % 2 == 1 { text.push('c') }
    double_deref(&text).len() as u32
}

pub fn payload_is_used(n: u32) -> u32 {
    match usize::from_str(if n == 0 { "1" } else { "x" }) {
        Ok(value) => value as u32,
        Err(error) => error.to_string().len() as u32,
    }
}
""")
            port, report = self.translate(root, source)
            self.assertEqual(report["verified_samples"], 160)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["parse_and_truncate", "parse_discard", "boxed_len", "generic_text", "string_deref_len"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertTrue(items["payload_is_used"]["todo"])

            (port / "text_test.blood").write_text("""namespace baport
test "string parse edit literals" {
    assert parse_discard(0) == 13
    assert parse_discard(1) == 0
    assert parse_discard(2) == 0
    assert boxed_len(0) == 1
    assert boxed_len(1) == 2
    assert generic_to_string<str>("abc").len() == 3
    assert string_deref_len(0) == 2
    assert string_deref_len(1) == 3
    let text = "é漢!".clone()
    truncate_unicode(mut text, 8)
    assert text == "é漢!"
    truncate_unicode(mut text, 5)
    assert text == "é漢"
    truncate_unicode(mut text, 2)
    assert text == "é"
    truncate_unicode(mut text, 0)
    assert text == ""
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "blood-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
