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
pub fn hex_value(text: &str) -> Result<u32, &'static str> {
    match u32::from_str_radix(text, 16) {
        Ok(value) => Ok(value),
        Err(_e) => Err("bad radix"),
    }
}

pub fn utf8_len(bytes: &[u8]) -> Result<usize, &'static str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.len()),
        Err(_e) => Err("bad utf8"),
    }
}

pub fn parsed_len(text: &str) -> Result<usize, &'static str> {
    match text.parse::<u32>() {
        Ok(value) => Ok(value as usize),
        Err(_parse_error) => Err("bad integer"),
    }
}

pub fn radix_order(text: &str, calls: &mut u32) -> Result<u32, &'static str> {
    let input = {
        *calls = *calls * 10 + 1;
        text
    };
    let radix = {
        *calls = *calls * 10 + 2;
        16
    };
    match u32::from_str_radix(input, radix) {
        Ok(value) => Ok(value),
        Err(_e) => Err("bad radix"),
    }
}

pub fn radix_error_used(text: &str) -> Result<u32, String> {
    match u32::from_str_radix(text, 16) {
        Ok(value) => Ok(value),
        Err(e) => Err(format!("bad radix: {e}")),
    }
}

pub fn radix_error_closure(text: &str) -> Result<u32, String> {
    match u32::from_str_radix(text, 16) {
        Ok(value) => Ok(value),
        Err(e) => {
            let show = || format!("bad radix: {e}");
            Err(show())
        }
    }
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(hex_value("ff"), Ok(255));
    assert_eq!(hex_value("+2a"), Ok(42));
    assert_eq!(hex_value("100000000"), Err("bad radix"));
    assert_eq!(hex_value("zz"), Err("bad radix"));
    assert_eq!(utf8_len("é中".as_bytes()), Ok(5));
    assert_eq!(utf8_len(&[0xff]), Err("bad utf8"));
    assert_eq!(parsed_len("42"), Ok(42));
    assert_eq!(parsed_len("4294967296"), Err("bad integer"));
    let mut calls = 0;
    assert_eq!(radix_order("2a", &mut calls), Ok(42));
    assert_eq!(calls, 12);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParseResultMatch(unittest.TestCase):
    def test_result_match_discarding_parse_error(self):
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
            for name in ["hex_value", "utf8_len", "parsed_len", "radix_order"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["radix_error_used"]["todo"])
            self.assertIsNotNone(items["radix_error_closure"]["todo"])

            (port / "parse_match_test.blood").write_text('''namespace baport
test "parse Result match" {
    assert match (try hex_value("ff")) { .Ok(v) => v == 255, _ => false }
    assert match (try hex_value("+2a")) { .Ok(v) => v == 42, _ => false }
    assert match (try hex_value("100000000")) { .Err(e) => e.value == "bad radix", _ => false }
    assert match (try hex_value("zz")) { .Err(e) => e.value == "bad radix", _ => false }
    let bytes: Vec<u8> = [195, 169, 228, 184, 173]
    assert match (try utf8_len(bytes[..])) { .Ok(v) => v == 5, _ => false }
    let bad: Vec<u8> = [255]
    assert match (try utf8_len(bad[..])) { .Err(e) => e.value == "bad utf8", _ => false }
    assert match (try parsed_len("42")) { .Ok(v) => v == 42, _ => false }
    assert match (try parsed_len("4294967296")) { .Err(e) => e.value == "bad integer", _ => false }
    let calls: u32 = 0
    assert match (try radix_order("2a", mut calls)) { .Ok(v) => v == 42, _ => false }
    assert calls == 12
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "parse_match_test.blood"],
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
