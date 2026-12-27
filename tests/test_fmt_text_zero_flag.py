import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI


SOURCE = r'''
use std::fmt;

pub fn pad_text(input: &str, width: usize) -> String {
    format!("{:0width$}", input, width = width)
}

pub fn pad_scalars(flag: bool, ch: char, width: usize) -> String {
    format!("{:0width$}|{:0width$}", flag, ch, width = width)
}

pub fn literal_width() -> String {
    format!("{:0width$}", "é", width = 3)
}

pub fn effects() -> (String, String) {
    let mut log = String::new();
    let out = format!(
        "{:0width$}",
        {
            log.push('1');
            "abc"
        },
        width = {
            log.push('2');
            5
        }
    );
    (log, out)
}

pub struct Padded<'a>(pub &'a str);

impl<'a> fmt::Display for Padded<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.0)
    }
}

pub fn custom(width: usize) -> String {
    format!("{:0width$}", Padded("abc"), width = width)
}
'''

RUNNER = r'''
fn main() {
    println!("{}", sample::pad_text("abc", 5));
    println!("{}", sample::pad_text("abcdef", 3));
    println!("{}", sample::pad_scalars(true, 'x', 6));
    println!("{}", sample::literal_width());
    let (log, out) = sample::effects();
    println!("{}|{}", log, out);
}
'''


def blood_string(text: str) -> str:
    out = []
    for c in text:
        code = ord(c)
        if c == "\\":
            out.append("\\\\")
        elif c == '"':
            out.append('\\"')
        elif c == "\n":
            out.append("\\n")
        elif c == "\t":
            out.append("\\t")
        elif c == "\r":
            out.append("\\r")
        elif code < 32 or code in (0x7F, 0x85, 0x200B, 0x2028, 0x2029):
            out.append(f"\\u{{{code:x}}}")
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class FormatTextZeroFlag(unittest.TestCase):
    def test_zero_flag_is_ignored_for_standard_text_scalars(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"custom": "fmt spec adt"})
            for name in ["pad_text", "pad_scalars", "literal_width", "effects"]:
                self.assertIn(name, report["symbols"])

            subprocess.run(
                ["rustc", "+nightly-2026-10-01", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", "+nightly-2026-10-01", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(oracle), 5)
            effect_log, effect_text = oracle[4].split("|", 1)
            self.assertEqual(effect_log, "12")

            (port / "behavior.blood").write_text("\n".join([
                "namespace baport",
                "",
                'test "text scalars ignore zero flag" {',
                f"    assert pad_text(\"abc\", 5u64) == {blood_string(oracle[0])}",
                f"    assert pad_text(\"abcdef\", 3u64) == {blood_string(oracle[1])}",
                f"    assert pad_scalars(true, 120u32, 6u64) == {blood_string(oracle[2])}",
                f"    assert literal_width() == {blood_string(oracle[3])}",
                f"    assert effects() == (\"12\", {blood_string(effect_text)})",
                "}",
                "",
            ]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)

    def test_static_tuple_text_constants(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(r'''
static DIGITS: &[(u8, &str)] = &[(0, "zero"), (1, "é"), (255, "\n")];
static BAD: &[(u8, &u32)] = &[(1, &2)];

pub fn lookup(i: u32) -> (u8, usize, u8) {
    let row = DIGITS[(i % 3) as usize];
    (row.0, row.1.len(), row.1.as_bytes()[0])
}

pub fn lookup_effect(x: u32) -> (u32, u8, usize) {
    let mut calls = 0;
    let row = DIGITS[{
        calls += 1;
        (x % 3) as usize
    }];
    (calls, row.0, row.1.len())
}

pub fn bad() -> u32 {
    *BAD[0].1
}
''')
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(items["lookup"]["todo"])
            self.assertIsNone(items["lookup_effect"]["todo"])
            self.assertIsNotNone(items["bad"]["todo"])

            subprocess.run(
                ["rustc", "+nightly-2026-10-01", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(r'''
fn main() {
    println!("{:?}", sample::lookup(0));
    println!("{:?}", sample::lookup(1));
    println!("{:?}", sample::lookup(2));
    println!("{:?}", sample::lookup_effect(5));
}
''')
            subprocess.run(
                ["rustc", "+nightly-2026-10-01", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(oracle, ["(0, 4, 122)", "(1, 2, 195)", "(255, 1, 10)", "(1, 255, 1)"])
            (port / "constant_behavior.blood").write_text("""namespace baport

test "static tuple text constants" {
    assert lookup(0u32) == (0u8, 4u64, 122u8)
    assert lookup(1u32) == (1u8, 2u64, 195u8)
    assert lookup(2u32) == (255u8, 1u64, 10u8)
    assert lookup_effect(5u32) == (1u32, 255u8, 1u64)
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
