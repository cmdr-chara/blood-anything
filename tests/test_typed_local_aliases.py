import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalAliases(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "alias.rs"
        self.port = Path(tmp.name) / "port"

    def verify(self, source):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_mutable_constructor_storage(self):
        todos = self.verify("""
struct Reader<'a> { buf: &'a [u8], pos: usize }
impl<'a> Reader<'a> {
    fn new(buf: &'a [u8], calls: &mut u32) -> Self {
        *calls += 1;
        Self { buf, pos: 0 }
    }
    fn read(&mut self) -> u32 {
        let b = self.buf[self.pos];
        self.pos += 1;
        b as u32
    }
}
pub struct Stats { sum: u32 }
pub fn probe(x: u32) -> u32 {
    let bytes = [x as u8, 20, 33];
    let mut calls = 0;
    let r = &mut Reader::new(&bytes, &mut calls);
    let s = &mut Stats { sum: r.read() };
    let slot = &mut s.sum;
    *slot += r.read();
    s.sum + r.pos as u32 * 100 + calls * 1000
}
pub fn rebind(other: &mut Stats) {
    let mut r = &mut Stats { sum: 1 };
    r.sum += 1;
    r = other;
    r.sum += 1;
}
pub fn conditional(a: &mut Stats, b: &mut Stats, left: bool) {
    let r = if left { a } else { b };
    r.sum += 1;
}
""")
        for name in ("conditional", "rebind"):
            self.assertEqual(todos[name], "local mutable reference alias")

    def test_overlapping_field_borrows_fail_before_emission(self):
        self.source.write_text("""
struct Stats { sum: u32 }
pub fn overlap() -> u32 {
    let s = &mut Stats { sum: 0 };
    let a = &mut s.sum;
    let b = &mut s.sum;
    *a += 2;
    *b
}
""")
        run = subprocess.run([*CLI, self.source, self.port], capture_output=True, text=True)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("E0499", run.stderr)
        self.assertFalse((self.port / "port.blood").exists())
