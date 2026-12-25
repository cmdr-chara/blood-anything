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
class HexFloatParserSupport(unittest.TestCase):
    def test_text_errors_slice_patterns_and_reassignable_slices(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "hex_patterns.rs"
            source.write_text("""
pub struct ParseError(&'static str);

fn parse_byte(x: u8) -> Result<u8, ParseError> {
    if x == 0 { Err(ParseError("bad zero")) } else { Ok(x) }
}

pub fn error_text(x: u8) -> u8 {
    match parse_byte(x % 3) {
        Ok(v) => v,
        Err(ParseError(s)) => {
            if s == "bad zero" { 9 } else { 8 }
        }
    }
}

pub fn reassign_slice(mut b: &[u8]) -> u8 {
    b = &b[1..];
    b[0]
}

fn reassign_abc() -> u8 { reassign_slice(&[97, 98, 99]) }
fn reassign_xyz() -> u8 { reassign_slice(&[120, 121, 122]) }

pub fn reassign_fixed(x: u8) -> u8 {
    match x % 2 { 0 => reassign_abc(), _ => reassign_xyz() }
}

fn text_second(mut s: &str) -> u8 {
    s = &s[1..];
    s.as_bytes()[0]
}

fn text_local_second(x: &str) -> u8 {
    let mut s = x;
    s = &s[1..];
    s.as_bytes()[0]
}

pub fn reassign_text_fixed(x: u8) -> u8 {
    match x % 2 {
        0 => text_second("abc"),
        _ => text_local_second("xyz"),
    }
}

pub fn classify(mut b: &[u8]) -> u8 {
    if let &[b'-' | b'+', ref rest @ ..] = b {
        b = rest;
    }
    let mut dots = 0u8;
    while let &[c, ref rest @ ..] = b {
        b = rest;
        if c == b'.' {
            dots += 1;
            break;
        }
    }
    match *b {
        [b'i' | b'I', b'n' | b'N', b'f' | b'F'] => 10 + dots,
        [b'0', b'x' | b'X', ref rest @ ..] => 20 + rest.len() as u8 + dots,
        _ => dots,
    }
}

fn classify_inf() -> u8 { classify(&[105, 110, 102]) }
fn classify_neginf() -> u8 { classify(&[45, 73, 78, 70]) }
fn classify_hex() -> u8 { classify(&[43, 48, 120, 97, 98]) }
fn classify_dotinf() -> u8 { classify(&[46, 105, 110, 102]) }
fn classify_x() -> u8 { classify(&[120]) }
fn classify_empty() -> u8 { classify(&[]) }

pub fn classify_fixed(x: u8) -> u8 {
    match x % 6 {
        0 => classify_inf(),
        1 => classify_neginf(),
        2 => classify_hex(),
        3 => classify_dotinf(),
        4 => classify_x(),
        _ => classify_empty(),
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub struct Flags(u8);
impl Flags {
    pub const OK: Self = Self(0);
}

pub fn constant_pattern(x: u8) -> u8 {
    let flag = if x % 2 == 0 { Flags::OK } else { Flags(1) };
    match (x % 3, flag) {
        (0, Flags::OK) => 7,
        (_, f) if f.0 == 1 => 8,
        _ => 9,
    }
}

pub fn suffix_pattern(x: &[u8]) -> u8 {
    match *x {
        [b'a', ref _rest @ .., b'z'] => 1,
        _ => 0,
    }
}

pub fn non_scalar_pattern(x: &[Option<u8>]) -> u8 {
    match *x {
        [Some(_), ..] => 1,
        _ => 0,
    }
}

pub fn alternating_constant(x: u8) -> u8 {
    match (x, Flags::OK) {
        (0, Flags::OK) | (1, Flags::OK) => 1,
        _ => 0,
    }
}

pub fn formatted_panic(x: u8) -> u8 {
    if x == 0 { panic!("{}", x) }
    x
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--count", "16"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            translated = [
                "parse_byte",
                "error_text",
                "reassign_slice",
                "reassign_fixed",
                "reassign_text_fixed",
                "classify",
                "classify_fixed",
                "constant_pattern",
            ]
            for name in translated:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(report["verified_samples"], 80)
            self.assertEqual(
                report["verified_symbols"],
                [
                    "error_text",
                    "reassign_fixed",
                    "reassign_text_fixed",
                    "classify_fixed",
                    "constant_pattern",
                ],
            )
            self.assertIn("suffix", items["suffix_pattern"]["todo"])
            self.assertIn("non-scalar", items["non_scalar_pattern"]["todo"])
            self.assertIn("alternative", items["alternating_constant"]["todo"])
            self.assertIsNotNone(items["formatted_panic"]["todo"])
            blood = (port / "module.blood").read_text()
            self.assertIn("while true { match", blood)
            self.assertIn(".len() == 3", blood)
            self.assertIn("field0: \"bad zero\"", blood)
