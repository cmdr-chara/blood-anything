import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

SOURCE = r'''
pub fn pieces<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    s.split(sep).collect()
}
pub fn reordered<'a>(mut s: &'a str, sep: &str) -> (usize, Vec<&'a str>) {
    let mut calls = 0;
    let fields = ({ calls += 1; s }).split({ calls *= 3; s = "abc"; sep });
    (calls + s.len(), fields.collect())
}
pub fn direct(s: &str, sep: char) -> Vec<&str> {
    s.split(sep).collect::<Vec<&str>>()
}
pub fn stored(mut s: &str, sep: char) -> Vec<&str> {
    let fields = s.split(sep);
    s = "other";
    if s.is_empty() { return vec![]; }
    Iterator::collect(fields)
}
pub fn ordered(s: &str) -> (usize, Vec<&str>) {
    let mut n = 0;
    let fields = ({ n += 1; s }).split({ n *= 3; ',' });
    (n, fields.collect())
}
pub fn tail(s: &str, sep: char) -> Option<&str> {
    let mut parts = direct(s, sep);
    parts.pop()
}
pub fn cleaned(s: &str, sep: char) -> Vec<&str> {
    let mut parts: Vec<_> = s.split(sep).collect();
    while parts.last().is_some_and(|field| field.is_empty()) { parts.pop(); }
    parts
}
pub fn spans(mut s: &str, delimiter: impl Fn(char) -> bool) -> Vec<&str> {
    let original = s;
    let mut it = s.char_indices().peekable();
    s = "";
    let mut start = s.len();
    let mut fields = Vec::new();
    while let Some((i, ch)) = it.next() {
        if !delimiter(ch) { continue; }
        fields.push(&original[start..i]);
        start = i + ch.len_utf8();
        while let Some(&(_, next)) = it.peek() {
            if !delimiter(next) { break; }
            if let Some(&(j, repeated)) = it.peek() {
                start = j + repeated.len_utf8();
            }
            it.next();
        }
    }
    fields.push(&original[start..]);
    fields
}
'''

ORACLE = r'''
fn check(name: &str, values: Vec<&str>) {
    println!("    assert {name}.len() == {}", values.len());
    for (i, value) in values.iter().enumerate() {
        println!("    assert {name}[{i}] == \"{}\"", value.escape_unicode());
    }
}
fn main() {
    println!("namespace baport");
    for (i, (s, sep)) in [("", ','), (",,,", ','), ("a,,b,,", ','), ("é中😊", ','),
                          ("界é界界🐈界", '界'), ("🐈🐈a🐈", '🐈'), ("a\0\0b", '\0'),
                          ("éméé", 'é')].into_iter().enumerate() {
        let q = format!("\"{}\"", s.escape_unicode());
        let c = sep as u32;
        println!("test \"fields {i}\" {{");
        for (j, pattern) in ["", "界", "é中", ",,", "🐈", "\0"].into_iter().enumerate() {
            let p = format!("\"{}\"", pattern.escape_unicode());
            println!("    let p{j} = pieces({q}, {p})");
            check(&format!("p{j}"), pieces(s, pattern));
            let (count, expected) = reordered(s, pattern);
            println!("    let (c{j}, r{j}) = reordered({q}, {p})");
            println!("    assert c{j} == {count}");
            check(&format!("r{j}"), expected);
        }
        for (name, values) in [("direct", direct(s, sep)), ("stored", stored(s, sep)),
                               ("cleaned", cleaned(s, sep))] {
            println!("    let {name}Result = {name}({q}, {c})");
            check(&format!("{name}Result"), values);
        }
        println!("    let (count, items) = ordered({q})");
        let (count, items) = ordered(s);
        println!("    assert count == {count}");
        check("items", items);
        println!("    let runs = spans({q}, {{ (ch: u32) -> bool => ch == {c} }})");
        check("runs", spans(s, |ch| ch == sep));
        let last = tail(s, sep).unwrap().escape_unicode();
        println!("    assert match tail({q}, {c}) {{ .Some(x) => x == \"{last}\", .None => false }}");
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class SplitBorrows(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        sample = self.root / "sample.rs"
        sample.write_text(source)
        subprocess.run([*CLI, sample, self.port], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_owned_fields_and_cursor(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        executable = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", executable], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([executable]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=8 failed=0 skipped=0 refused=0", result)

    def test_unsupported_cursor_and_borrows(self):
        report = self.translate(r'''
pub fn width(c: char) -> usize { c.len_utf8() }
pub fn mutable(s: &str) {
    let mut it = s.char_indices().peekable();
    it.peek_mut();
}
pub fn alias(s: &str) {
    let mut it = s.char_indices().peekable();
    let other = &mut it;
    other.next();
}
pub fn partial(s: &str) -> Vec<&str> {
    let mut fields = s.split(',');
    fields.next();
    fields.collect()
}
pub fn borrowed(s: &[i32]) -> Option<&i32> {
    let mut values = vec![&s[0]];
    values.pop()
}
''')
        self.assertEqual(report["symbols"], ["width"])
        self.assertEqual(report["blocked"], 4)
