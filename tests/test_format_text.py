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
                report["verified_symbols"],
                ["point", "kind", "tail", "swap", "once", "order", "width", "repeated"],
            )
            for name in ("Fail_fmt",):
                self.assertIsNotNone(todos[name], name)

    def test_format_specs_debug_and_nested(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "specs.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
fn hash(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
#[derive(Debug)]
pub struct T1(i32);
#[derive(Debug)]
pub struct S { x: i32, y: u8 }
#[derive(Debug)]
pub enum En { A, B(i32), C { x: i32 } }
pub fn width_right(n: i32) -> u32 { hash(&format!("{:>6}", n)) }
pub fn width_left(n: i32) -> u32 { hash(&format!("{:<6}", n)) }
pub fn width_center(n: i32) -> u32 { hash(&format!("{:^7}", n)) }
pub fn width_str(n: i32) -> u32 { hash(&format!("{:>5}-{:>5}", if n % 2 == 0 { "ab" } else { "abcde" }, n)) }
pub fn zero_pad(n: u32) -> u32 { hash(&format!("{:06}", n % 1000000)) }
pub fn sign_width(n: i32) -> u32 { hash(&format!("{:+7}", n)) }
pub fn zero_sign(n: u32) -> u32 { hash(&format!("{:+06}", n % 100000)) }
pub fn reuse(n: i32) -> u32 { hash(&format!("{0}{0}{1}", n, n % 7)) }
pub fn reorder(n: i32) -> u32 { hash(&format!("{1}-{0}-{1}", n, n % 5)) }
pub fn dyn_width(n: i32, w: u32) -> u32 { hash(&format!("{:>w$}", n % 1000, w = (w % 8 + 1) as usize)) }
pub fn long_lit(n: i32) -> u32 { hash(&format!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa{}end", n)) }
pub fn nested(n: i32) -> u32 { hash(&format!("[{}]", format!("{:>4}", n))) }
pub fn debug_int(n: i32) -> u32 { hash(&format!("{:?}", n)) }
pub fn debug_bool(n: i32) -> u32 { hash(&format!("{:?}", n % 2 == 0)) }
pub fn debug_struct(n: i32) -> u32 { hash(&format!("{:?}", S { x: n, y: (n % 200) as u8 })) }
pub fn debug_tuple(n: i32) -> u32 { hash(&format!("{:?}", T1(n))) }
pub fn debug_enum(n: i32) -> u32 {
    let v = if n % 3 == 0 { En::A } else if n % 3 == 1 { En::B(n) } else { En::C { x: n } };
    hash(&format!("{:?}", v))
}
pub fn float_fmt(n: i32) -> u32 { hash(&format!("{}", n as f64)) }
pub fn signed_zero(n: i32) -> u32 { hash(&format!("{:05}", n)) }
pub fn prec_str(n: i32) -> u32 { hash(&format!("{:.2}", "abcde")) }
pub fn debug_str(n: i32) -> u32 { hash(&format!("{:?}", "ab")) }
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
                report["verified_symbols"],
                [
                    "width_right", "width_left", "width_center", "width_str",
                    "zero_pad", "sign_width", "zero_sign", "reuse", "reorder",
                    "dyn_width", "long_lit", "nested", "debug_int", "debug_bool",
                    "debug_struct", "debug_tuple", "debug_enum",
                ],
            )
            for name in ("float_fmt", "signed_zero", "prec_str", "debug_str"):
                self.assertIsNotNone(todos[name], name)

    def test_formatted_panic_evaluates_arguments(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "panics.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
pub fn guarded(x: f32) -> f32 {
    if x == 1e30 {
        panic!("input out of range: {}", x as i32);
    }
    x * 2.0
}
pub fn plain(n: u32) -> u32 {
    if n == 123456789u32 {
        panic!("impossible");
    }
    (n % 5) + 1
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["guarded", "plain"])

    def test_spec_on_local_display_follows_formatter_rules(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "speclocal.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
use std::fmt;
pub struct D(pub i32);
impl fmt::Display for D {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "d{}", self.0)
    }
}
pub struct S;
impl fmt::Display for S {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("e'")
    }
}
pub struct F(pub i32);
impl fmt::Display for F {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}
fn hash(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
// The width rides on the formatter; write-only implementations ignore it,
// so the text is NOT padded. Verification compares exactly that output.
pub fn d_wide(n: i32) -> u32 { hash(&format!("{:>8}", D(n % 100))) }
pub fn s_wide(n: i32) -> u32 { hash(&format!("{:<4}", S)) ^ (n as u32 & 1) }
pub fn d_nowidth(n: i32) -> u32 { hash(&format!("{:+}", D(n % 100))) }
// A char literal argument needs an annotated temporary.
pub fn char_width(n: i32) -> u32 { hash(&format!("{:>3}", 'c')) + (n as u32 & 1) }
// Forwarding implementations keep the spec semantics unknown: TODO.
pub fn f_fwd(n: i32) -> u32 { hash(&format!("{:>8}", F(n % 100))) }
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(
                report["verified_symbols"], ["d_wide", "s_wide", "d_nowidth", "char_width"]
            )
            self.assertIsNotNone(todos["f_fwd"], "forwarding implementations stay TODO")
