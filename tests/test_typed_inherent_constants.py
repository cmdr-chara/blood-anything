import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]


SOURCE = r'''
pub trait Encoding {
    type Bits: Copy;
    const LEADING: Self::Bits;
}
impl Encoding for f32 {
    type Bits = u32;
    const LEADING: Self::Bits = 1 << 23;
}
impl Encoding for f64 {
    type Bits = u64;
    const LEADING: Self::Bits = 1 << 52;
}
pub fn leading<T: Encoding>(_: T) -> T::Bits { T::LEADING }
pub fn leading32() -> u32 { leading(1f32) }
pub fn leading64() -> u64 { leading(1f64) }

pub trait Format {
    const BIAS: u32;
    const PRECISION: u32;
    const SAT: u32;
}
impl Format for f32 {
    const BIAS: u32 = 127;
    const PRECISION: u32 = 23;
    const SAT: u32 = 255;
}
impl Format for f64 {
    const BIAS: u32 = 1023;
    const PRECISION: u32 = 52;
    const SAT: u32 = 2047;
}
pub struct Norm<T: Format> { pub value: T, pub exponent: i32 }
impl<T: Format> Norm<T> {
    const ADJUST: u32 = T::BIAS + T::PRECISION + 1;
    const SPECIAL: u32 = T::SAT - Self::ADJUST;
    pub fn from_value(value: T, raw: i32) -> Self {
        Self { value, exponent: raw - Self::ADJUST as i32 }
    }
    pub fn special(self) -> bool { self.exponent >= Self::SPECIAL as i32 }
    pub fn zero(self) -> bool { self.exponent > Self::SPECIAL as i32 }
}
pub fn single(x: i32) -> bool { Norm::from_value(0f32, x).special() }
pub fn double(x: i32) -> bool { Norm::from_value(0f64, x).zero() }
pub fn threshold<A: Format, B: Format>(_a: A, _b: B) -> u32 {
    Norm::<B>::SPECIAL + Norm::<A>::ADJUST
}
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for x in [0, 1, 150, 151, 254, 255, 256, 1076, 2046, 2047, 2048] {
        println!("test \"exponent {x}\" {{");
        for ty in ["f32", "f64"] {
            let (exponent, special, zero) = if ty == "f32" {
                (Norm::from_value(0f32, x).exponent, single(x), Norm::from_value(0f32, x).zero())
            } else {
                (Norm::from_value(0f64, x).exponent, Norm::from_value(0f64, x).special(), double(x))
            };
            let make = format!("Norm_T__from_value<{ty}>(move 0.0{ty}, {x})");
            println!("    assert {make}.exponent == ({exponent})");
            println!("    assert Norm_T__special<{ty}>(move {make}) == {special}");
            println!("    assert Norm_T__zero<{ty}>(move {make}) == {zero}");
        }
        println!("    assert single({x}) == {}", single(x));
        println!("    assert double({x}) == {}", double(x));
        println!("}}");
    }
    println!("test \"associated integer widths\" {{");
    println!("    assert leading<u32, f32>(move 1.0f32) == {}u32", leading(1f32));
    println!("    assert leading<u64, f64>(move 1.0f64) == {}u64", leading(1f64));
    println!("    assert leading32() == {}u32", leading32());
    println!("    assert leading64() == {}u64", leading64());
    println!("}}");
    println!("test \"caller parameters\" {{");
    println!("    assert threshold<f32, f64>(move 0.0f32, move 0.0f64) == {}", threshold(0f32, 0f64));
    println!("    assert threshold<f64, f32>(move 0.0f64, move 0.0f32) == {}", threshold(0f64, 0f32));
    println!("}}");
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class InherentConstants(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=13 failed=0 skipped=0 refused=0", result)

    def test_reject_unsupported_initializers(self):
        report = self.translate(SOURCE + r'''
impl<T: Format> Norm<T> {
    const DIV: u32 = 400 / T::PRECISION;
    const CONDITIONAL: u32 = if T::BIAS == 127 { 0 } else { T::SAT };
    const FLOAT: f64 = T::BIAS as f64 + 0.5;
    pub fn ratio() -> u32 { Self::DIV }
    pub fn branch() -> u32 { Self::CONDITIONAL }
    pub fn floating() -> f64 { Self::FLOAT }
}
''')
        blocked = {f["rust"].split("::")[-1] for f in report["functions"] if f["todo"]}
        self.assertEqual(blocked, {"ratio", "branch", "floating"})
