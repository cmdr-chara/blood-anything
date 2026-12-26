import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


HASH = r"""
fn hash(s: &str) -> u32 {
    let mut h = 7u32;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u32); }
    h
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextJoin(unittest.TestCase):
    def verify(self, rust, symbols):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "text.rs"
            port = source.parent / "port"
            source.write_text(HASH + rust, encoding="utf-8")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "128"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(report["verified_symbols"], symbols)
            self.assertEqual(report["verified_samples"], 128 * len(symbols))
            return {fn["name"]: fn["todo"] for fn in report["functions"]}

    def test_join_borrows_and_evaluation_order(self):
        todos = self.verify(r"""
fn range(parts: &[String], start: usize, end: usize, separator: &str) -> String {
    parts[start..end].join(separator)
}
fn paths(parts: &[&str]) -> String { parts.join("/") }
pub fn sliced(n: u32) -> u32 {
    let mut parts = vec![n.to_string(), "é".to_owned(), String::new(), "猫".to_owned()];
    let start = (n % 5) as usize;
    let x = range(&parts, start, 4, "🙂");
    let y = parts[..start].join(&parts[0]);
    parts.push(x);
    hash(&parts.join("∅")) ^ hash(&y)
}
pub fn views(n: u32) -> u32 {
    let mut s = n.to_string();
    let mut parts = vec!["ß", s.as_str(), "猫"];
    let first = paths(&parts);
    parts.push("");
    let second = parts.join(&s);
    s.push('!');
    hash(&first) ^ hash(&second) ^ hash(&s)
}
pub fn effects(n: u32) -> u32 {
    let mut i = n % 5;
    let parts = vec!["x".to_string(), "y".to_string(), "z".to_string()];
    let s = parts[{ i += 1; (i % 4) as usize }..].join(&{ i *= 3; i.to_string() });
    hash(&s) ^ i
}
pub fn temporary(n: u32) -> u32 {
    let mut i = n % 10;
    let x = { i += 1; vec![i.to_string(), "ç".to_string()] }.join(&{
        if i == 5 { return i; }
        i *= 2;
        i.to_string()
    });
    hash(&x) ^ i
}
pub fn path(p: &std::path::Path) -> std::path::PathBuf { p.join("map.info") }
pub fn bytes(parts: &[Vec<u8>]) -> Vec<u8> { parts.join(&1) }
""", ["sliced", "views", "effects", "temporary"])
        self.assertIn("join receiver", todos["path"])
        self.assertIn("join element", todos["bytes"])
