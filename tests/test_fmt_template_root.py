import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FormatTemplateRoot(unittest.TestCase):
    def test_only_direct_templates_are_lowered(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "sample.rs"
            port = Path(tmp) / "port"
            source.write_text(r"""
use std::fmt;

pub fn count(x: u32, w: usize) -> usize {
    let mut n = 0;
    let _s = fmt::format((format_args!("{x:0w$x}"), n += 1).0);
    n
}
pub fn second(x: u32) -> String {
    fmt::format((format_args!("{x:04x}"), format_args!("{x:08b}")).1)
}
pub fn indexed(x: u32, i: usize) -> String {
    fmt::format([format_args!("{x:04x}"), format_args!("{x:08b}")][i])
}
pub fn wrapped(x: u32) -> String {
    fmt::format(std::hint::black_box(format_args!("{x:04x}")))
}
pub fn statement() -> usize {
    let mut n = 0;
    let _s = fmt::format({ n += 1; format_args!("literal") });
    n
}
pub struct Bad(pub u32);
impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let x = self.0;
        f.write_fmt((format_args!("{x:04x}"), if x == 15 { return f.write_str("early"); }).0)
    }
}
pub struct Good(pub u32);
impl fmt::Display for Good {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "value=")?;
        write!(f, "{:04X}", self.0)
    }
}
pub fn probe(x: u32) -> u64 {
    let w = (x % 12) as usize;
    let mut n = 0u64;
    let padded = fmt::format(format_args!("{0:0w$x}/{0:b}", { n += 1; x }));
    let folded = format!("{}!", "ok");
    let text = format!("{} {padded} {folded}", Good(x));
    let mut h = n;
    for b in text.bytes() {
        h = h.wrapping_mul(257u64).wrapping_add(b as u64);
    }
    h
}
""")
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "64"], check=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {
                "count": "fmt format shape",
                "second": "fmt format shape",
                "indexed": "fmt format shape",
                "wrapped": "fmt format shape",
                "statement": "fmt format shape",
                "Bad_fmt": "fmt write shape",
            })
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 64)
            subprocess.run(["blood", "check"], cwd=port, check=True)
