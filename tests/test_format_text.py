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
class FormatText(unittest.TestCase):
    def test_display_text_order_and_single_evaluation(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "text.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
use std::fmt;

#[derive(Clone, Copy)]
pub struct Point { x: i32, y: u8 }
pub struct Held { point: Point }
pub enum Kind { Plain, Signed(i32), Named { n: i64 } }
pub struct Tail(i32);
pub struct Swap(i32, i32);
pub struct Fail(i32);

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "({},{})", self.x, self.y) }
}
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kind::Plain => f.write_str("a\"\\\n\u{1}é"),
            Kind::Signed(n) if *n < 0 => { f.write_str("neg")?; write!(f, "{}", n) }
            Kind::Signed(n) => write!(f, "{{{}}}", n),
            Kind::Named { n } => {
                for i in 0..3 { write!(f, "{}{}", if i == 0 { "" } else { "," }, n)?; }
                Ok(())
            }
        }
    }
}
impl fmt::Display for Tail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("t")?;
        if self.0 > 3 { Ok(f.write_str("deep")?) } else { Ok(()) }
    }
}
impl fmt::Display for Swap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{1}-{0}", self.0, self.1) }
}
impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 { return Err(fmt::Error); }
        f.write_str("ok")
    }
}

fn hash(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
fn bump(i: &mut i32) -> Held { *i += 1; Held { point: Point { x: *i, y: 1 } } }

pub fn point(x: i32, y: u8) -> u32 { hash(&Point { x, y }.to_string()) }
pub fn kind(n: i32) -> u32 {
    let k = if n % 3 == 0 { Kind::Plain } else if n % 3 == 1 { Kind::Signed(n) } else { Kind::Named { n: n as i64 * 99999 } };
    hash(&k.to_string()) ^ hash(&format!("<{}>", k))
}
pub fn tail(n: i32) -> u32 { hash(&Tail(n % 8).to_string()) }
pub fn swap(n: i32) -> u32 { hash(&Swap(n, 4).to_string()) }
pub fn once(n: i32) -> i32 { let mut i = n % 100; let s = format!("{}", bump(&mut i).point); hash(&s) as i32 ^ i }
pub fn order(n: i32) -> u32 { let mut i = n % 100; hash(&format!("{2}{0}{1}", { i += 1; i }, { i *= 2; i }, 7)) }
pub fn width(n: i32) -> u32 { hash(&format!("{:>5}", n)) }
pub fn repeated(n: i32) -> u32 { hash(&format!("{0}{0}", n)) }
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "200"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(
                report["verified_symbols"], ["point", "kind", "tail", "swap", "once", "order"]
            )
            for name in ("Fail_fmt", "width", "repeated"):
                self.assertIsNotNone(todos[name], name)
