import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NumericText(unittest.TestCase):
    def translate(self, code, tests, blocked=()):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "sample.rs"
            source.write_text(code, encoding="utf-8")
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "64"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual([f["name"] for f in report["functions"] if f["todo"]], blocked)
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 64)
            (port / "sample_test.blood").write_text("namespace baport\n" + tests, encoding="utf-8")
            for command in ("check", "test"):
                subprocess.run(["blood", command], cwd=port, check=True)

    def test_find_and_contains_sets(self):
        self.translate(r"""
pub fn first(s: &str, set: &[char]) -> usize { str::find(s, set).unwrap_or(99) }
pub fn signed(s: &str) -> bool { s.contains(['+', '-']) }
pub fn rebound(mut s: &str) -> usize {
    s.find({ s = "new"; ['e', 'E'] }).unwrap_or(s.len())
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 6 {
        0 => "", 1 => "𐀀éE2e", 2 => "0.5e-8", 3 => "+", 4 => "a\0+é", _ => "e"
    };
    let c = if x % 3 == 0 { 'é' } else { 'E' };
    let i = s.find([c, 'e', c]).unwrap_or(s.len());
    let j = s.find(&['é', '\0'][..]).unwrap_or(99);
    let hit = str::contains(s, &[c, '𐀀']);
    (i + 16 * j + 2048 * signed(s) as usize + 4096 * hit as usize) as u64
}
pub fn predicate(s: &str) -> Option<usize> { s.find(|c| c == 'X') }
pub fn other(s: &str) -> bool { s.contains(char::is_numeric) }
""", """
test "first UTF-8 byte position and empty character sets" {
    assert first("雪Eé", [233, 69]) == 3 && first("abc", []) == 99
    assert rebound("雪E") == 3 && rebound("abcd") == 3 && rebound("E") == 0
    assert signed("2-") && !signed("21")
}
""", ["predicate", "other"])

    def test_matches_count(self):
        self.translate(r"""
pub fn count(s: &str, by: &str) -> usize { s.matches(by).count() }
pub fn dots(s: &str) -> usize { Iterator::count(str::matches(s, '.')) }
pub fn probe(x: u32) -> u64 {
    let s = match x % 5 { 0 => "", 1 => "aaaaa", 2 => "é.é.é", 3 => "𐀀𐀀", _ => ".\0." };
    let by = match x % 3 { 0 => "", 1 => "aa", _ => "é." };
    let c = if x % 2 == 0 { '.' } else { '𐀀' };
    let mut calls = 0;
    let n = s.matches({ calls += 1; [c, c, 'é'] }).count();
    (count(s, by) + dots(s) * 16 + s.matches(c).count() * 256
        + n * 4096 + calls * 65536) as u64
}
pub fn callback(s: &str) -> usize { s.matches(|c| c == 'x').count() }
pub fn consumed(s: &str) -> usize {
    let mut iter = s.matches('.');
    iter.next();
    iter.count()
}
""", """
test "non-overlapping matches and empty pattern boundaries" {
    assert count("aaa", "aa") == 1 && count("", "") == 1
    assert count("a雪𐀀", "") == 4 && count("a", "aa") == 0
    assert dots(".1.2.") == 3
}
""", ["callback", "consumed"])

    def test_strip_prefix_sets(self):
        self.translate(r"""
pub fn strip<'a>(s: &'a str, set: &[char]) -> &'a str {
    str::strip_prefix(s, set).unwrap_or(s)
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 7 {
        0 => "", 1 => "++", 2 => "-42", 3 => "é.é", 4 => "𐀀𐀀", 5 => "a+", _ => "\0!"
    };
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    let other = strip(s, &['é', '𐀀', '\0']);
    (rest.len() + 16 * other.len() + 256 * s.strip_prefix("").is_some() as usize) as u64
}
pub fn callback(s: &str) -> Option<&str> { s.strip_prefix(|c| c == 'x') }
""", """
test "remove at most one leading scalar" {
    assert strip("𐀀𐀀!", [65536]) == "𐀀!"
    assert strip("aé", [233]) == "aé" && strip("é", []) == "é"
    assert strip("", [0]) == ""
}
""", ["callback"])
