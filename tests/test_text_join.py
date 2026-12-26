import json
import os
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
    def verify(self, rust, symbols, native=None):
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
            if native:
                (port / "join_test.blood").write_text("namespace baport\n" + native, encoding="utf-8")
                run = subprocess.run(
                    ["blood", "test", "--engine", "native"], cwd=port, capture_output=True, text=True
                )
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                self.assertIn("passed=1", run.stdout + run.stderr)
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
        self.assertEqual(todos["path"], None if os.name == "posix" else "join receiver")
        self.assertIn("join element", todos["bytes"])

    def test_concat_borrowed_and_owned_text(self):
        todos = self.verify(r"""
fn suffix(parts: &[&str]) -> String { parts[1..].concat() }
fn lines(s: &str) -> Vec<&str> { s.split('\n').collect() }
pub fn radio(n: u32) -> u32 {
    let line = format!("language=Ñ=={}=東京", n);
    let parts: Vec<&str> = line.split('=').collect();
    let mut joined = suffix(&parts);
    joined.push_str(parts[0]);
    hash(&joined) ^ hash(&parts.concat())
}
pub fn mods(n: u32) -> u32 {
    let mut s = format!("\n🚀\n{}\né\n", n);
    let result = lines(&s).concat();
    s.push('!');
    hash(&result) ^ hash(&s)
}
pub fn move_after(n: u32) -> u32 {
    let mut parts = vec!["".to_string(), n.to_string(), "ß\0猫".to_string()];
    let x = parts[(n % 4) as usize..].concat();
    parts.push(x);
    let moved = parts;
    hash(&moved.concat()) ^ hash(&moved[2])
}
pub fn array(n: u32) -> u32 {
    let mut i = n % 10;
    let empty: [&str; 0] = [];
    let s = [{ i += 1; i.to_string() }, { i *= 2; i.to_string() }].concat();
    hash(&s) ^ hash(&empty.concat()) ^ i
}
pub fn byte_slices(parts: &[&[u8]]) -> Vec<u8> { parts.concat() }
pub fn nested(parts: &[Vec<String>]) -> Vec<String> { parts.concat() }
""", ["radio", "mods", "move_after", "array"])
        self.assertIn("join element", todos["byte_slices"])
        self.assertIn("join element", todos["nested"])

    def test_qualified_calls_and_explicit_borrows(self):
        todos = self.verify(r"""
pub fn qualified(n: u32) -> u32 {
    let mut i = n % 5;
    let parts = vec![n.to_string(), "🌍".to_owned(), "".to_owned()];
    let x = <[String]>::join(&parts[{ i += 1; (i % 4) as usize }..], &{
        i *= 3;
        i.to_string()
    });
    let y = <[String]>::concat(&parts[..(i % 4) as usize]);
    hash(&x) ^ hash(&y) ^ hash(&parts[0]) ^ i
}
pub fn shared(n: u32) -> u32 {
    let parts = [n.to_string(), "ü".to_string(), "✨".to_string()];
    let x = (&parts[1..]).concat();
    let y = (&parts[..2]).join("月");
    let words = [x.as_str(), y.as_str()];
    hash(&<[&str]>::concat(&words)) ^ hash(&<[_]>::join(&words, "∞"))
}
pub fn bytes(parts: &[Vec<u8>]) -> Vec<u8> { <[Vec<u8>]>::concat(parts) }
pub fn path(p: &std::path::Path) -> std::path::PathBuf { std::path::Path::join(p, "x") }
""", ["qualified", "shared"])
        self.assertIn("join element", todos["bytes"])
        self.assertEqual(todos["path"], None if os.name == "posix" else "join receiver")

    def test_boxed_and_nested_views(self):
        todos = self.verify(r"""
fn boxed(parts: Box<[String]>) -> String { parts.join(":") }
pub fn box_case(n: u32) -> u32 {
    let parts = vec!["λ".to_owned(), n.to_string()].into_boxed_slice();
    let x = parts.join("尊");
    let y = parts.concat();
    hash(&x) ^ hash(&y) ^ hash(&boxed(parts))
}
pub fn vec_slice(n: u32) -> u32 {
    let mut parts = vec!["é".to_owned(), n.to_string(), "河".to_owned()];
    let x = parts.as_slice()[1..][..(n % 3) as usize].join("!");
    parts.push(x);
    hash(&parts.as_slice().concat())
}
pub fn borrowed(n: u32) -> u32 {
    let s = n.to_string();
    let parts = vec!["ß", s.as_str()].into_boxed_slice();
    hash(&parts[..1].join("!")) ^ hash(&parts.concat()) ^ hash(&s)
}
pub fn boxed_text(parts: &[Box<str>]) -> String { parts.join("!") }
pub fn boxed_bytes(parts: Box<[Vec<u8>]>) -> Vec<u8> { parts.join(&0) }
""", ["box_case", "vec_slice", "borrowed"])
        self.assertIsNone(todos["boxed_text"])
        self.assertIn("join element", todos["boxed_bytes"])

    def test_borrowed_and_owned_cow(self):
        todos = self.verify(r"""
use std::borrow::Cow;
pub fn mixed(n: u32) -> u32 {
    let mut parts = vec![Cow::Borrowed("猫"), Cow::Owned(n.to_string())];
    let s = parts.join("ß");
    parts.push(Cow::Borrowed("🌍"));
    let t = parts[(n % 4) as usize..].concat();
    let owned = match parts[1] { Cow::Borrowed(_) => 0, Cow::Owned(_) => 1 };
    hash(&s) ^ hash(&t) ^ owned
}
pub fn separator(n: u32) -> u32 {
    let sep: Cow<str> = if n % 2 == 0 { Cow::Borrowed("語") } else { Cow::Owned(n.to_string()) };
    let result = ["!", "", "ü"].join(&sep);
    hash(&result) ^ hash(&sep.into_owned())
}
pub fn bytes(parts: &[Cow<'_, [u8]>]) -> Vec<u8> { parts.concat() }
""", ["mixed", "separator"])
        self.assertIn("join element", todos["bytes"])

    def test_inclusive_ranges(self):
        todos = self.verify(r"""
pub fn bounds(n: u32) -> u32 {
    let mut i = n % 4;
    let parts = vec!["".to_string(), n.to_string(), "λ".to_owned(), "🐈".to_owned()];
    let x = ({ i += 1; Vec::as_slice })(&parts)
        [{ i *= 2; (i % 5) as usize }..={ i += 3; 3 }].join("☃");
    let y = parts[..=(i % 4) as usize].concat();
    hash(&x) ^ hash(&y) ^ i
}
pub fn borrowed(n: u32) -> u32 {
    let s = n.to_string();
    let parts = vec!["ß", s.as_str(), "猫"];
    let mut i = n % 3;
    let x = parts[({ i += 1; std::ops::RangeInclusive::new })(1, i as usize - 1)].concat();
    hash(&x) ^ hash(&Vec::as_slice(&parts).join("/")) ^ i
}
pub fn bytes(v: &[&[u8]]) -> Vec<u8> { v[0..=1].concat() }
""", ["bounds", "borrowed"])
        self.assertIn("join element", todos["bytes"])

    def test_stored_string_views(self):
        todos = self.verify(r"""
fn radio(parts: &[String]) -> String {
    let suffix = &parts[1..];
    suffix.concat()
}
pub fn reused(n: u32) -> u32 {
    let mut parts = vec![n.to_string(), "λ".to_string(), "".to_owned(), "猫".to_owned()];
    let mut i = n % 5;
    let tail: &[String] = &parts[{ i += 1; (i % 5) as usize }..];
    i *= 3;
    let a = tail.join(&{ i += 7; i.to_string() });
    let b = <[String]>::concat(tail);
    parts.push(a);
    let moved = parts;
    hash(&radio(&moved)) ^ hash(&b) ^ i
}
pub fn subrange(n: u32) -> u32 {
    let parts = [n.to_string(), "🌙".to_owned(), "ß".to_owned()];
    let view = &parts[..][..=(n % 3) as usize];
    let x = <[String]>::join(view, "河");
    let view = &parts[1..];
    hash(&x) ^ hash(&view.concat()) ^ hash(&parts[0])
}
pub fn escape(parts: &[String]) -> &[String] {
    let v = &parts[1..];
    let _x = v.join("-");
    v
}
pub fn captured(parts: &[String]) -> String {
    let v = &parts[1..];
    let f = || v.len();
    let x = v.concat();
    x + &f().to_string()
}
pub fn reassigned(parts: &[String]) -> String {
    let mut v = &parts[1..];
    let x = v.concat();
    v = parts;
    x + &v.concat()
}
""", ["reused", "subrange"])
        for name in ("escape", "captured", "reassigned"):
            self.assertIn("non-Copy slice element", todos[name])

    def test_stored_boxed_and_borrowed_views(self):
        todos = self.verify(r"""
pub fn both(parts: &[Box<str>], sep: &Box<str>) -> String {
    let tail = &parts[1..];
    let a = tail.join(sep);
    a + &tail.concat()
}
pub fn boxed(parts: Box<[Box<str>]>, sep: Box<str>) -> String {
    let head = &parts[..2];
    let a = head.join(&sep);
    a + &parts.join(&sep)
}
pub fn maps(n: u32) -> u32 {
    let names = vec![n.to_string(), "森".to_owned(), "é".to_owned()].into_boxed_slice();
    let view = &names[(n % 4) as usize..];
    let joined = view.join(";");
    let moved = names;
    hash(&joined) ^ hash(&moved.concat())
}
pub fn radio(n: u32) -> u32 {
    let line = format!("language=Ñ=={}=東京", n);
    let parts = line.split('=').collect::<Vec<&str>>().into_boxed_slice();
    let suffix = &parts[1..];
    let joined: String = suffix.concat();
    hash(&joined) ^ hash(&suffix.join("=")) ^ hash(&line)
}
pub fn bytes(parts: &[Box<[u8]>]) -> Vec<u8> { parts.concat() }
pub fn escape(parts: &[Box<str>]) -> &[Box<str>] {
    let tail = &parts[1..];
    let _s = tail.concat();
    tail
}
""", ["maps", "radio"], native="""
test "boxed elements and separator" {
    let parts: Vec<str> = ["猫", "", "λ"]
    assert both(parts, "☃") == "☃λλ"
    let sep: str = "!"
    assert boxed(move parts, move sep) == "猫!猫!!λ"
}
""")
        self.assertIn("join element", todos["bytes"])
        self.assertIn("non-Copy slice element", todos["escape"])

    def test_sized_boxed_inputs(self):
        todos = self.verify(r"""
fn consume(parts: Box<[String; 3]>) -> String { parts.concat() }
pub fn array(n: u32) -> u32 {
    let fields = Box::new([n.to_string(), "λ".to_string(), "猫".to_owned()]);
    let mut out = String::new();
    out.push_str(&fields.join(","));
    let tail = &fields[(n % 4) as usize..];
    let y = tail.concat();
    hash(&out) ^ hash(&y) ^ hash(&consume(fields))
}
fn qualified(names: &Box<Vec<String>>) -> String { <[String]>::join(names, ";") }
pub fn vector(n: u32) -> u32 {
    let parts = Box::new(vec!["".to_owned(), n.to_string(), "東京".to_string()]);
    let x = parts.concat();
    let y = parts[1..].join("λ");
    let moved = parts;
    hash(&x) ^ hash(&y) ^ hash(&qualified(&moved))
}
pub fn temporary_box(n: u32) -> u32 {
    let mut i = n % 5;
    let x = Box::new(vec![{ i += 5; i.to_string() }, "猫".to_owned()])
        .join(&{ i *= 2; i.to_string() });
    let empty: Box<[String; 0]> = Box::new([]);
    hash(&x) ^ hash(&empty.concat()) ^ i
}
pub fn bytes(parts: Box<[Vec<u8>; 2]>) -> Vec<u8> { parts.concat() }
pub struct Wrapper(pub Vec<String>);
impl std::ops::Deref for Wrapper {
    type Target = [String];
    fn deref(&self) -> &[String] { &self.0[1..] }
}
pub fn custom(parts: Box<Wrapper>) -> String { parts.join(",") }
""", ["array", "vector", "temporary_box"])
        self.assertIn("join element", todos["bytes"])
        self.assertIn("join receiver", todos["custom"])
