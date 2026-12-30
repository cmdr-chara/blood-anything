import filecmp
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
fn code(c: Option<char>) -> u32 {
    c.map(|ch| ch as u32).unwrap_or(u32::MAX)
}

pub fn expand(raw: u32) -> [u32; 7] {
    match char::from_u32(raw) {
        None => [u32::MAX; 7],
        Some(c) => {
            let mut up = c.to_uppercase();
            let mut lo = c.to_lowercase();
            let result = [c as u32, code(up.next()), code(lo.next()),
                          code(up.next()), code(lo.next()), code(up.next()), code(lo.next())];
            assert!(up.next().is_none());
            assert!(lo.next().is_none());
            result
        }
    }
}

pub fn single(unit: u16) -> u16 {
    char::from_u32(unit as u32).map(|ch| {
        let mut letters = ch.to_uppercase();
        match (letters.next(), letters.next()) {
            (Some(first), None) if first as u32 <= 0xffff => first as u16,
            _ => unit,
        }
    }).unwrap_or(unit)
}
"""

ORACLE = r"""
fn main() {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for raw in (0..=0x110000).chain([u32::MAX]) {
        for value in expand(raw) {
            out.write_all(&value.to_le_bytes()).unwrap();
        }
    }
    for unit in 0..=u16::MAX {
        out.write_all(&single(unit).to_le_bytes()).unwrap();
    }
}
"""

PROBE = """
namespace baport
fn main() {
    let bytes = std.bytes.Bytes.new()
    let raw = 0u32
    while raw <= 0x110001 {
        let input = if raw == 0x110001 { 0xffffffffu32 } else { raw }
        for value in expand(input) { bytes.push_u32_le(value) }
        raw += 1
    }
    let unit = 0u32
    while unit < 65536 {
        bytes.push_u16_le(single(unit.to_u16()))
        unit += 1
    }
    provide { std.sys.Host } {
        let success = try { std.sys.Stdio.write_out(bytes)?; true } catch { std.sys.IoError { .. } => false }
        assert success
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CharCase(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        sample = self.root / "sample.rs"
        sample.write_text(source, encoding="utf-8")
        subprocess.run([*CLI, sample, self.port], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_all_scalar_mappings(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE, encoding="utf-8")
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "-O", oracle,
                        "-o", self.root / "oracle"], check=True)
        (self.port / "probe.blood").write_text(PROBE, encoding="utf-8")
        subprocess.run(["blood", "build", "baport.main", "-o", self.root / "probe"],
                       cwd=self.port, check=True)
        for name in ("oracle", "probe"):
            with (self.root / f"{name}.bin").open("wb") as output:
                subprocess.run([self.root / name], stdout=output, check=True)
        self.assertTrue(filecmp.cmp(self.root / "oracle.bin", self.root / "probe.bin", shallow=False))

    def test_unsupported_case_iterator_uses(self):
        report = self.translate("""
pub fn decode(raw: u32) -> Option<char> { char::from_u32(raw) }
pub struct Different;
impl Different {
    pub fn from_u32(_: u32) -> Option<char> { Some('k') }
}
pub fn custom(raw: u32) -> Option<char> { Different::from_u32(raw) }
pub fn last(c: char) -> Option<char> {
    let mut it = c.to_lowercase();
    it.next_back()
}
pub fn moved(c: char) -> Option<char> {
    let mut it = c.to_uppercase();
    it.next();
    let mut other = it;
    other.next()
}
""")
        self.assertCountEqual(report["symbols"], ["decode", "Different_from_u32", "custom"])
        self.assertEqual(report["blocked"], 2)
        self.assertNotIn("BA_UP_KEYS", (self.port / "port.blood").read_text())
        (self.port / "custom_test.blood").write_text("""namespace baport
test "only inherent char conversion validates scalars" {
    assert decode(0xd800) == Option<u32>.None
    assert custom(0xd800) == Option<u32>.Some(107)
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port, check=True)
