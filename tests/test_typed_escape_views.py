import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EscapeViews(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "views.rs"
        path.write_text(source)
        out = path.parent / "port"
        subprocess.run([*CLI, path, out, *flags], check=True, stdout=subprocess.PIPE)
        subprocess.run(["blood", "check"], cwd=out, check=True)
        return json.loads((out / "translation.json").read_text())

    def differential(self, source):
        report = self.translate(source, "--verify", "--edges", "--count", "64")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertIn("probe", report["verified_symbols"])
        self.assertGreaterEqual(report["verified_samples"], 64)

    def test_conditional_text(self):
        self.differential(r"""
fn sound(lit: bool, running: Option<&str>) -> Option<&str> {
    lit.then(|| running.unwrap_or("FireplaceRunning"))
}
fn prefix(name: &str, end: usize, index: i32) -> Option<(&str, i32)> {
    (index != -1).then(|| (&name[..end], index))
}
pub fn probe(x: u32) -> u32 {
    let keep = x % 2 == 0;
    let sound_name = if x % 3 == 0 { None } else { Some("é!") };
    let selected = sound(keep, sound_name).unwrap_or("");
    let end = if keep { 2 } else { 100 };
    let n = match prefix("é_7", end, if keep { 7 } else { -1 }) {
        Some((s, i)) if s == "é" => i as u32,
        _ => 0,
    };
    let mut hits = 0u32;
    let lazy = keep.then(|| { hits += 1; &"hello"[1..] });
    let eager = keep.then_some({ hits += 10; ("hi", 5u32) });
    selected.len() as u32 + n * 100 + hits * 1000
        + lazy.unwrap_or("").len() as u32 + if eager.is_some() { 1 } else { 0 }
}
""")

    def test_conditional_aliases(self):
        report = self.translate(r"""
use std::cell::Cell;
pub fn cell(s: &Cell<u16>, b: bool) -> Option<&Cell<u16>> { b.then(|| s) }
pub fn cells(s: &[Cell<u16>], b: bool) -> Option<&[Cell<u16>]> { b.then_some(s) }
pub fn view(s: &[u16], b: bool) -> bool { b.then(|| s).is_some() }
""")
        self.assertEqual(report["blocked"], 3)
        self.assertEqual({f["todo"] for f in report["functions"]}, {"escaping borrow", "then payload"})
