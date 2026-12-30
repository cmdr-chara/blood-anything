import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Interpolation(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "text.rs"
        path.write_text(source, encoding="utf-8")
        port = path.parent / "port"
        result = subprocess.run(
            [*CLI, path, port, "--verify", "--edges", "--count", "128"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        return json.loads((port / "translation.json").read_text())

    def test_literal_dollars_and_argument_order(self):
        report = self.translate(r'''
const ROOT: &str = "$dummy_root";
static NAMES: [&str; 4] = ["$tex.file", "_$AssimpFbx$", "$$name", "${n}"];
fn hash(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
pub fn literal(n: u32) -> u32 {
    let k = NAMES[(n % 4) as usize];
    let fixed = format!("$raw.$${{literal}}");
    hash(ROOT) ^ hash(k) ^ hash("$n${1+2}$$\\$\"\n\0é$") ^ hash(&fixed)
}
pub fn named(n: u32) -> u32 {
    let k = NAMES[(n % 4) as usize];
    hash(&format!("$raw.{k}/ErosionConfig${n}/${{n}}/${}/{}$", "$mat.shadingm", n))
}
pub fn order(n: u32) -> u32 {
    let mut i = n % 100;
    let s = format!("$raw.{1}-{0:x}-{0}-{1:?}", { i += 1; i }, { i *= 2; i });
    hash(&s) ^ i
}
pub fn width(n: u32) -> u32 {
    let mut i = n % 3;
    let s = format!("${1:0width$}$ {0}", { i += 1; i }, { i *= 2; i }, width = { i += 1; i as usize });
    hash(&s) ^ i
}
#[derive(Debug)]
struct Entry(u32);
pub fn debug(n: u32) -> u32 {
    let mut i = n % 100;
    let s = format!("${0:?}/{0:?}", { i += 1; Entry(i) });
    hash(&s) ^ i
}
pub fn early(n: u32) -> u32 {
    let mut i = n % 100;
    let s = format!("${1}/{0}", { i += 1; i }, { if i < 50 { return i; } i * 3 });
    hash(&s)
}
''')
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["literal", "named", "order", "width", "debug", "early"]
        )
        self.assertEqual(report["verified_samples"], 768)

    def test_unsupported_specifiers_still_block(self):
        report = self.translate(r'''
pub fn debug_str() -> String { format!("${:?}", "$raw") }
pub fn check_debug(n: u32) -> u32 {
    debug_str().bytes().fold(n, |h, b| h.wrapping_mul(31).wrapping_add(b as u32))
}
pub fn precision(n: f64) -> String { format!("${n:.2}") }
pub fn valid(n: u32) -> u32 { format!("${n}$").len() as u32 }
''')
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["debug_str"])
        self.assertIn("fmt format shape", todos["precision"])
        self.assertEqual(report["verified_symbols"], ["check_debug", "valid"])
