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
pub fn probe(x: u64) -> u64 {
    let width = (x % 18) as usize;
    let mut digest = 0u64;
    for b in padded(x, width, x as i32).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    for b in other(x as i8).bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(b as u64);
    }
    digest
}
pub fn alternate(x: u32) -> String { format!("{x:#08x}") }
pub fn signed(x: u32) -> String { format!("{x:+08x}") }
""", ["alternate", "signed"])
        (port / "width_test.blood").write_text("""namespace baport
test "padded radix" {
    assert padded(0, 0, 0) == "0x0.0p+0"
    assert padded(171, 6, 15) == "0x1.0000abp+15"
    assert padded(255, 1, -7) == "0x1.ffp-7"
    assert padded(1, 65535, 0).len() == 65542
    assert other(-1) == "00FF|00377|11111111"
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
