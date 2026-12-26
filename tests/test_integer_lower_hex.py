import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = """
use std::fmt;

pub struct Wrapped<T>(pub T);
impl fmt::LowerHex for Wrapped<i32> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(&self.0, f)
    }
}

pub struct Tagged<T>(pub i16, pub T);
impl<T> fmt::Display for Tagged<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("v=")?;
        fmt::LowerHex::fmt(&self.0, f)
    }
}

pub struct Wide(pub i128, pub u128);
impl fmt::Display for Wide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(&self.0, f)?;
        f.write_str("/")?;
        fmt::LowerHex::fmt(&self.1, f)
    }
}

pub struct Pair(pub i32, pub u64);
impl fmt::Display for Pair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(&self.0, f)?;
        f.write_str("/")?;
        fmt::LowerHex::fmt(&self.1, f)
    }
}

fn digest(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
pub fn tagged(x: i16) -> u32 { digest(&format!("{}", Tagged(x, 2u8))) }
pub fn pair(x: i32, y: u64) -> u32 { digest(&format!("{}", Pair(x, y))) }

pub fn width(x: i16) -> String { format!("{:>12}", Tagged(x, 2u8)) }
pub fn zero(x: i16) -> String { format!("{:012}", Tagged(x, 2u8)) }
pub fn sign(x: i16) -> String { format!("{:+}", Tagged(x, 2u8)) }
pub fn alternate(x: i16) -> String { format!("{:#}", Tagged(x, 2u8)) }
pub fn precision(x: i16) -> String { format!("{:.5}", Tagged(x, 2u8)) }
pub fn alt_hex(x: i32) -> String { format!("{:#x}", Wrapped(x)) }
pub fn width_hex(x: i32) -> String { format!("{:08x}", Wrapped(x)) }
"""

DIRECT = """
namespace baport

test "direct integer formatters" {
    assert Wrapped_i32__fmt(Wrapped<i32> { field0: -1 }) == "ffffffff"
    assert Wrapped_i32__fmt(Wrapped<i32> { field0: 0 }) == "0"
    assert Tagged_T__fmt<u8>(Tagged<u8> { field0: -2, field1: 9u8 }) == "v=fffe"
    let max = 18446744073709551615u64
    assert Wide_fmt(Wide { field0: (max, max), field1: (1u64, 1u64) }) == "ffffffffffffffffffffffffffffffff/10000000000000001"
    assert Wide_fmt(Wide { field0: (0u64, 0u64), field1: (max, 0u64) }) == "0/ffffffffffffffff"
}
"""


class TestIntegerLowerHex(unittest.TestCase):
    def test_direct_and_forwarded_formatters(self):
        with tempfile.TemporaryDirectory() as root:
            src = Path(root) / "probe.rs"
            src.write_text(SOURCE)
            out = Path(root) / "out"
            subprocess.run(
                [*CLI, src, out, "--verify", "--edges", "--count", "256"],
                cwd=ROOT, check=True,
            )
            report = json.loads((out / "translation.json").read_text())
            self.assertCountEqual(report["verified_symbols"], ["tagged", "pair"])
            self.assertEqual(report["verified_samples"], 512)
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {
                "width", "zero", "sign", "alternate", "precision", "alt_hex", "width_hex",
            })
            (out / "direct_test.blood").write_text(DIRECT)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=out, check=True)


if __name__ == "__main__":
    unittest.main()
