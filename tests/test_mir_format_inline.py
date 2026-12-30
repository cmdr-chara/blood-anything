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
class MirFormatInline(unittest.TestCase):
    def test_external_format_arguments_and_negative_shapes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "fmtdep"
            main = root / "main"
            (dep / "src").mkdir(parents=True)
            (main / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text("""[package]
name = "fmtdep"
version = "0.1.0"
edition = "2021"

[lib]
path = "src/lib.rs"
""")
            (dep / "src/lib.rs").write_text(r"""
use core::fmt::{Display, Formatter};

pub trait PlainExpected {
    fn describe(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result;
}

impl PlainExpected for &str {
    fn describe(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self)
    }
}

impl Display for dyn PlainExpected + '_ {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        PlainExpected::describe(self, formatter)
    }
}

pub trait PrefixedExpected {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result;
}

impl PrefixedExpected for &str {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self)
    }
}

impl Display for dyn PrefixedExpected + '_ {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("prefix:")?;
        PrefixedExpected::fmt(self, formatter)
    }
}

pub trait IsError: Sized {
    fn custom<T: Display>(msg: T) -> Self;

    fn length_error(len: usize, expected: &dyn Display) -> Self {
        Self::custom(format_args!("invalid length {len}, expected {expected}"))
    }

    fn bool_char_error(flag: bool, ch: char) -> Self {
        Self::custom(format_args!("flag {flag} char {ch}"))
    }

    fn int_error(signed: i32, unsigned: u16, big: i64) -> Self {
        Self::custom(format_args!("int {signed} unsigned {unsigned} big {big}"))
    }

    fn plain_error(expected: &dyn PlainExpected) -> Self {
        Self::custom(format_args!("expected {expected}"))
    }

    fn prefixed_error(expected: &dyn PrefixedExpected) -> Self {
        Self::custom(format_args!("expected {expected}"))
    }

    fn width_error(n: u32) -> Self {
        Self::custom(format_args!("{n:03}"))
    }

    fn debug_error(n: u32) -> Self {
        Self::custom(format_args!("{n:?}"))
    }
}
""")
            (main / "Cargo.toml").write_text("""[package]
name = "fmtmain"
version = "0.1.0"
edition = "2021"

[dependencies]
fmtdep = { path = "../fmtdep" }

[lib]
path = "src/lib.rs"

[[bin]]
name = "fmtmain-oracle"
path = "src/main.rs"
""")
            (main / "src/lib.rs").write_text(r"""
use std::fmt::{Display, Formatter};

pub struct SimpleError {
    pub text: String,
}

impl fmtdep::IsError for SimpleError {
    fn custom<T: Display>(msg: T) -> Self {
        SimpleError { text: msg.to_string() }
    }
}

pub struct WrappedError { pub text: String }
fn wrap(mut text: String) -> WrappedError {
    text.push_str("!");
    WrappedError { text }
}
impl fmtdep::IsError for WrappedError {
    fn custom<T: Display>(msg: T) -> Self {
        wrap(msg.to_string())
    }
}
pub fn wrapped(n: usize) -> String {
    <WrappedError as fmtdep::IsError>::length_error(n, &"α").text
}

pub fn custom_text<T: Display>(msg: T) -> String {
    <SimpleError as fmtdep::IsError>::custom(msg).text
}

pub fn custom_literal() -> String {
    custom_text("xy")
}

pub fn length(n: u32) -> String {
    <SimpleError as fmtdep::IsError>::length_error(n as usize, &"fewer elements in map").text
}

pub fn length_literal() -> String {
    <SimpleError as fmtdep::IsError>::length_error(9, &"fewer elements in map").text
}

pub fn bool_char(n: u32) -> String {
    let flag = n % 2 == 0;
    let ch = if n % 3 == 0 { 'x' } else { 'y' };
    <SimpleError as fmtdep::IsError>::bool_char_error(flag, ch).text
}

pub fn ints(n: u32) -> String {
    let signed = -((n % 10) as i32);
    let unsigned = (n % 60000) as u16;
    let big = -(n as i64) * 3;
    <SimpleError as fmtdep::IsError>::int_error(signed, unsigned, big).text
}

pub fn length_order(n: u32) -> (u32, String) {
    let mut calls = 0;
    let len = {
        calls += 1;
        n as usize
    };
    let expected = {
        calls += 10;
        "fewer elements in map"
    };
    let error = <SimpleError as fmtdep::IsError>::length_error(len, &expected);
    (calls, error.text)
}

pub fn width(n: u32) -> String {
    <SimpleError as fmtdep::IsError>::width_error(n).text
}

pub fn debug_width(n: u32) -> String {
    <SimpleError as fmtdep::IsError>::debug_error(n).text
}

struct Custom;
impl Display for Custom {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str("custom")
    }
}

pub fn custom_display() -> String {
    <SimpleError as fmtdep::IsError>::length_error(2, &Custom).text
}

pub fn prefixed_expected() -> String {
    <SimpleError as fmtdep::IsError>::prefixed_error(&"fewer elements in map").text
}

pub fn plain_expected() -> String {
    <SimpleError as fmtdep::IsError>::plain_error(&"fewer elements in map").text
}
""")
            (main / "src/main.rs").write_text(r"""
fn main() {
    println!("{}", fmtmain::custom_text("abc"));
    println!("{}", fmtmain::custom_literal());
    println!("{}", fmtmain::length(3));
    println!("{}", fmtmain::length(0));
    println!("{}", fmtmain::length_literal());
    println!("{}", fmtmain::bool_char(4));
    println!("{}", fmtmain::bool_char(5));
    println!("{}", fmtmain::bool_char(3));
    println!("{}", fmtmain::ints(7));
    let (calls, text) = fmtmain::length_order(12);
    println!("{calls}");
    println!("{text}");
    println!("{}", fmtmain::prefixed_expected());
    println!("{}", fmtmain::plain_expected());
    println!("{}", fmtmain::wrapped(17));
    println!("{}", fmtmain::debug_width(u32::MAX));
    println!("{}", fmtmain::custom_display());
}
""")

            oracle_result = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--bin", "fmtmain-oracle"],
                cwd=main, capture_output=True, text=True,
            )
            self.assertEqual(oracle_result.returncode, 0, oracle_result.stderr)
            oracle = oracle_result.stdout.splitlines()
            self.assertEqual(len(oracle), 16)
            self.assertTrue(oracle[11].startswith("expected prefix:"), oracle[11])
            self.assertEqual(oracle[12], "expected fewer elements in map")

            port = root / "port"
            subprocess.run(
                [*CLI, main / "Cargo.toml", port],
                check=True, capture_output=True, text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            positive = [
                "<SimpleError as fmtdep::IsError>::custom",
                "custom_text",
                "custom_display",
                "custom_literal",
                "length",
                "length_literal",
                "wrapped",
                "bool_char",
                "ints",
                "length_order",
                "plain_expected",
                "debug_width",
                "<Custom as std::fmt::Display>::fmt",
            ]
            for rust in positive:
                self.assertIsNone(items[rust]["todo"], rust)
            for rust in ["width", "prefixed_expected"]:
                self.assertTrue(items[rust]["todo"], rust)

            def text(value):
                return json.dumps(value, ensure_ascii=False)

            (port / "mir_format_test.blood").write_text(f"""namespace baport
test "external MIR format arguments" {{
    assert custom_text<str>(\"abc\") == {text(oracle[0])}
    assert custom_literal() == {text(oracle[1])}
    assert length(3) == {text(oracle[2])}
    assert length(0) == {text(oracle[3])}
    assert length_literal() == {text(oracle[4])}
    assert bool_char(4) == {text(oracle[5])}
    assert bool_char(5) == {text(oracle[6])}
    assert bool_char(3) == {text(oracle[7])}
    assert ints(7) == {text(oracle[8])}
    assert length_order(12) == ({oracle[9]}u32, {text(oracle[10])})
    assert plain_expected() == {text(oracle[12])}
    assert wrapped(17) == {text(oracle[13])}
    assert debug_width(4294967295u32) == {text(oracle[14])}
    assert custom_display() == {text(oracle[15])}
}}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
