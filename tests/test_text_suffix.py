import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextSuffix(unittest.TestCase):
    def translate(self, code, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        source = Path(tmp.name) / "suffix.rs"
        source.write_text(code, encoding="utf-8")
        self.port = Path(tmp.name) / "port"
        subprocess.run([*CLI, source, self.port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_reverse_search_and_single_suffix(self):
        report = self.translate(r"""
pub fn number(s: &str) -> &str {
    s.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(s)
}
pub fn short(s: &str) -> &str {
    match s.rfind(['.', '$']) { Some(i) => &s[i + 1..], None => s }
}
pub fn last(s: &str, by: &str) -> usize { s.rfind(by).unwrap_or(99) }
pub fn separator(s: &str) -> usize { s.rfind(std::path::MAIN_SEPARATOR).unwrap_or(99) }
pub fn cut<'a>(s: &'a str, by: &str) -> &'a str { s.strip_suffix(by).unwrap_or("miss") }
pub fn set(s: &str, by: &[char]) -> usize { str::rfind(s, by).unwrap_or(99) }
pub fn rebound(mut s: &str) -> usize {
    let at = s.rfind({ s = "new"; 'a' }).unwrap_or(99);
    let prefix = str::strip_suffix(s, { s = "old"; ['w'] }).unwrap_or(s);
    at * 100 + prefix.len()
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 6 {
        0 => "", 1 => "é.雪.雪", 2 => "aaa", 3 => "x.Ff", 4 => "𐀀é𐀀", _ => "a\0b\0"
    };
    let c = match x % 4 { 0 => '𐀀', 1 => '雪', 2 => 'a', _ => '\0' };
    let by = match x % 3 { 0 => "", 1 => ".雪", _ => "aa" };
    let a = s.strip_suffix(c).unwrap_or("miss").len();
    let b = s.rfind(c).unwrap_or(99);
    let d = s.strip_suffix(&['雪', '𐀀'][..]).unwrap_or(s).len();
    let e = s.rfind(['𐀀', 'é', '雪']).unwrap_or(99);
    let low = a + 16 * b + 2048 * d + 32768 * e;
    let high = last(s, by) + 128 * cut(s, by).len() + 2048 * number(s).len()
        + 32768 * short(s).len();
    low as u64 + ((high as u64) << 24)
}
pub fn order() -> usize {
    let mut n = 0;
    let i = { n += 1; "雪.x" }.rfind([ { n = n * 10 + 2; '.' }, 'a' ]).unwrap_or(99);
    let t = { n = n * 10 + 3; "ff" }.strip_suffix({ n = n * 10 + 4; 'f' }).unwrap_or("");
    n * 100 + i * 10 + t.len()
}
""", "--verify", "--edges", "--count", "48")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 48)
        (self.port / "suffix_test.blood").write_text(r"""namespace baport
test "one suffix and last byte offset" {
    assert number("1fD") == "1f" && number("f1") == "f1" && number("") == ""
    assert short("é.a\u{24}雪") == "雪" && short("abc.") == "" && short("a") == "a"
    assert last("aaa", "aa") == 1 && last("雪", "") == 3 && last("", "") == 0
    assert last("aaa", "b") == 99 && last("雪.雪", "雪") == 4
    assert set("雪é𐀀", [233, 65536]) == 5 && set("abc", []) == 99
    assert cut("ab", "abc") == "miss" && cut("abc", "") == "abc" && cut("雪", "雪") == ""
    assert order() == 123431 && rebound("ba") == 102
}
""", encoding="utf-8")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_predicates_stay_blocked_and_local_methods_keep_their_behavior(self):
        report = self.translate("""
pub fn predicate(s: &str) -> Option<usize> { s.rfind(|c| c == 'a') }
pub fn callback(s: &str) -> Option<&str> { s.strip_suffix(|c| c == 'a') }
struct Other(u32);
impl Other {
    fn rfind(&self, _: char) -> u32 { self.0 + 1 }
    fn strip_suffix(&self, _: &str) -> u32 { self.0 + 2 }
}
pub fn custom(x: u8) -> u32 {
    let item = Other(x as u32);
    item.rfind('a') + item.strip_suffix("a")
}
""", "--verify", "--edges")
        blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
        self.assertEqual(blocked, {"predicate": "rfind pattern", "callback": "strip_suffix pattern"})
        self.assertEqual(report["verified_symbols"], ["custom"])
