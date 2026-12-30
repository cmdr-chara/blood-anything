import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RadixWidth(unittest.TestCase):
    def translate(self, source, blocked):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "sample.rs"
        path.write_text(source)
        port = path.parent / "port"
        subprocess.run([*CLI, path, port, "--verify", "--edges", "--count", "64"], check=True)
        report = json.loads((port / "translation.json").read_text())
        self.assertCountEqual([f["name"] for f in report["functions"] if f["todo"]], blocked)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 64)
        return port

    def test_radix_width_and_signed_exponent(self):
        port = self.translate(r"""
use std::fmt;
pub struct Part { sig: u64, width: usize, exp: i32 }
impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let leading = if self.sig == 0 { "0." } else { "1." };
        let sig = self.sig;
        let width = self.width;
        let exp = self.exp;
        write!(f, "0x{leading}{sig:0width$x}p{exp:+}")
    }
}
pub fn padded(sig: u64, width: usize, exp: i32) -> String {
    format!("{}", Part { sig, width, exp })
}
pub fn other(n: i8) -> String { format!("{n:04X}|{n:05o}|{n:03b}") }
pub fn debug_hex(n: i8, width: usize) -> String {
    format!("{n:#04X?}|{n:#0width$x?}|{n:05X?}|{n:03x?}|{n:#01x?}")
}
pub fn hex_list(bytes: &[u8], signed: [i16; 2], width: usize) -> String {
    format!("{bytes:02x?}|{signed:0width$X?}")
}
pub fn pretty(bytes: &[u8]) -> String { format!("{bytes:#02x?}") }
pub fn write_ref(n: u8) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    write!(&mut out, "{n:04x}|").unwrap();
    write!(&mut &mut out, "{n:05o}").unwrap();
    out
}
pub fn write_nonlocal(out: &mut String, n: u8) {
    use std::fmt::Write as _;
    write!(&mut *out, "{n:04x}").unwrap();
}
pub fn probe(x: u64) -> u64 {
    let width = (x % 18) as usize;
    let mut digest = 0u64;
    for b in padded(x, width, x as i32).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    for b in other(x as i8).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    for b in debug_hex(x as i8, width).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    for b in hex_list(&[x as u8, 0, 255], [x as i16, -1], width).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    for b in write_ref(x as u8).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    digest
}
pub fn alternate(x: u32) -> String { format!("{x:#08x}") }
pub fn signed(x: u32) -> String { format!("{x:+08x}") }
pub fn nested(x: Option<u8>) -> String { format!("{x:#04X?}") }
""", ["alternate", "signed", "write_nonlocal", "nested", "pretty"])
        (port / "width_test.blood").write_text("""namespace baport
test "padded radix" {
    assert padded(0, 0, 0) == "0x0.0p+0"
    assert padded(171, 6, 15) == "0x1.0000abp+15"
    assert padded(255, 1, -7) == "0x1.ffp-7"
    assert padded(1, 65535, 0).len() == 65542
    assert other(-1) == "00FF|00377|11111111"
    assert debug_hex(-1, 2) == "0xFF|0xff|000FF|0ff|0xff"
    assert debug_hex(11, 5) == "0x0B|0x00b|0000B|00b|0xb"
    let empty: Vec<u8> = []
    assert hex_list(empty[..], [-1, 11], 3) == "[]|[FFFF, 00B]"
    assert write_ref(0) == "0000|00000"
    assert write_ref(10) == "000a|00012"
    assert write_ref(255) == "00ff|00377"
}
test "width overflow" {
    let text = padded(1, 65536, 0)
    assert text.len() > 0
}
""")
        subprocess.run(["blood", "check"], cwd=port, check=True)
        subprocess.run(["blood", "test", "padded radix", "--engine", "native"], cwd=port, check=True)
        trap = subprocess.run(["blood", "test", "width overflow", "--engine", "native"],
                              cwd=port, capture_output=True, text=True)
        self.assertNotEqual(trap.returncode, 0)
        self.assertIn("blood trap:", trap.stdout + trap.stderr)

    def test_projected_radix_bits(self):
        port = self.translate(r"""
use std::fmt::{self, LowerHex};
pub trait Bits: Copy {
    type Word: Copy + LowerHex;
    fn bits(self) -> Self::Word;
}
impl Bits for f32 {
    type Word = u32;
    fn bits(self) -> u32 { self.to_bits() }
}
impl Bits for f64 {
    type Word = u64;
    fn bits(self) -> u64 { self.to_bits() }
}
pub struct Part<T> { x: T, width: usize, exp: i32 }
impl<T: Bits> fmt::Display for Part<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sig = self.x.bits();
        let leading = if self.exp < 0 { "0." } else { "1." };
        let width = self.width;
        let exp = self.exp;
        write!(f, "0x{leading}{sig:0width$x}p{exp:+}")
    }
}
pub fn probe(x: u64) -> u64 {
    let width = (x % 19) as usize;
    let a = format!("{}", Part { x: f32::from_bits(x as u32), width, exp: x as i32 });
    let b = format!("{}", Part { x: f64::from_bits(x), width, exp: -1022 });
    let mut digest = 0u64;
    for byte in a.bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(byte as u64);
    }
    for byte in b.bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(byte as u64);
    }
    digest
}
pub trait Mixed { type Value: LowerHex; }
impl Mixed for u8 { type Value = u32; }
impl Mixed for u16 { type Value = u128; }
pub fn wide<T: Mixed>(x: T::Value) -> String { format!("{x:04x}") }
""", ["wide"])
        (port / "projected_test.blood").write_text("""namespace baport
test "generic radix projection" {
    assert Part_T__fmt<u32, f32>(Part<f32> { x: f32.from_bits(10), width: 6, exp: 0 }) == "0x1.00000ap+0"
    assert Part_T__fmt<u64, f64>(Part<f64> { x: f64.from_bits(0x1000000ff), width: 13, exp: -1022 }) == "0x0.00001000000ffp-1022"
    assert Part_T__fmt<u64, f64>(Part<f64> { x: f64.from_bits(0x3ff0000000000000), width: 1, exp: 9 }) == "0x1.3ff0000000000000p+9"
}
""")
        subprocess.run(["blood", "check"], cwd=port, check=True)
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
