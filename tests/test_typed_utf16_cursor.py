import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub fn evaluated(a: &str, b: &str) -> u32 {
    let mut calls = 0;
    let _order = { calls += 1; a }.encode_utf16()
        .cmp({ calls *= 10; b }.encode_utf16());
    calls
}

pub fn same(a: &str, b: &str) -> bool {
    let mut left = a.encode_utf16();
    let mut right = b.encode_utf16();
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) => {
                if x == y { continue; }
                return false;
            }
            _ => return false,
        }
    }
}

pub fn read(mut s: &str) -> u64 {
    let mut calls = 0u64;
    let mut it = { calls += 1; s }.encode_utf16();
    s = "replacement";
    let mut total = calls;
    while let Some(unit) = it.next() {
        total = total.wrapping_mul(65537).wrapping_add(unit as u64);
    }
    assert!(it.next().is_none());
    total.wrapping_add(s.len() as u64)
}

pub fn first_pair(s: String) -> (Option<u16>, Option<u16>) {
    let mut it = s.encode_utf16();
    (it.next(), it.next())
}
"""

ORACLE = r"""
fn main() {
    let texts = ["", "a", "ab", "a\0", "é", "\u{ffff}", "\u{10000}", "\u{10001}",
                 "\u{10400}", "\u{10ffff}", "a\u{1f680}b", "a\u{1f680}"];
    println!("namespace baport");
    for (i, a) in texts.iter().enumerate() {
        println!("test \"cursor {i}\" {{");
        let left = a.escape_unicode().to_string();
        println!("    assert read(\"{left}\") == {}", read(a));
        println!("    assert evaluated(\"{left}\", \"a\") == {}", evaluated(a, "a"));
        for b in texts {
            println!("    assert same(\"{left}\", \"{}\") == {}", b.escape_unicode(), same(a, b));
            println!("    assert match compare(\"{left}\", \"{}\") {{ .{:?} => true, _ => false }}",
                     b.escape_unicode(), compare(a, b));
        }
        let (x, y) = first_pair(a.to_string());
        println!("    let (x, y) = first_pair(\"{left}\")");
        println!("    assert x == Option<u16>.{x:?} && y == Option<u16>.{y:?}");
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Utf16Cursor(unittest.TestCase):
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

    def test_independent_cursors_and_surrogate_order(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE, encoding="utf-8")
        executable = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", executable], check=True)
        (self.port / "cursor_test.blood").write_bytes(subprocess.check_output([executable]))
        result = subprocess.check_output(["blood", "test", "--engine", "native"],
                                         cwd=self.port, text=True)
        self.assertIn("passed=12 failed=0 skipped=0 refused=0", result)

    def test_unsupported_cursor_uses_stay_blocked(self):
        report = self.translate("""
pub fn first(s: &str) -> Option<u16> {
    let mut it = s.encode_utf16();
    it.next()
}
pub fn alias(s: &str) -> Option<u16> {
    let mut it = s.encode_utf16();
    let other = &mut it;
    other.next()
}
pub fn replaced(s: &str) -> Option<u16> {
    let mut it = s.encode_utf16();
    it.next();
    it = "replacement".encode_utf16();
    it.next()
}
pub fn partial(s: &str) -> Vec<u16> {
    let mut it = s.encode_utf16();
    it.next();
    it.collect()
}
pub fn moved(s: &str) -> Option<u16> {
    let mut it = s.encode_utf16();
    it.next();
    let mut other = it;
    other.next()
}
""")
        self.assertEqual(report["symbols"], ["first"])
        self.assertEqual(report["blocked"], 4)
