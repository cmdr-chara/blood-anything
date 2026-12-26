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

    def test_format_string_slices(self):
        self.translate(r"""
pub fn parts(x: f64) -> String {
    let sci = format!("{:e}", x.abs());
    let (mantissa, power) = sci.split_once('e').unwrap();
    let exp: i32 = power.parse().unwrap();
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    format!("{}.{}E{}", &digits[..1], &digits[1..], exp)
}
pub fn slices(s: &str, at: usize) -> String {
    format!("{1}|{0}|{1}", &s[..at], &s[at..])
}
pub fn probe(x: u32) -> u64 {
    let value = match x % 4 {
        0 => 1.25, 1 => 1.0e-3, 2 => 1000000000000000.25, _ => f64::from_bits(1)
    };
    let mut result = 0u64;
    for b in parts(value).bytes() {
        result = result.wrapping_mul(257).wrapping_add(b as u64);
    }
    result
}
pub fn precision(s: &str, x: f64) -> String { format!("{} {x:.3e}", &s[..1]) }
""", """
test "format two views into the same string" {
    assert parts(1000000000000000.25) == "1.0000000000000003E15"
    assert parts(-1.25) == "1.25E0"
    assert slices("雪é", 3) == "é|雪|é"
    assert slices("x", 0) == "x||x"
}
""", ["precision"])

    def test_unwrap_parse(self):
        self.translate(r"""
pub fn exponent(s: &str) -> i32 { s.parse().unwrap() }
pub fn unsigned(s: &str) -> u16 { str::parse(s).expect("digits") }
pub fn double(s: &str) -> f64 { s.parse::<f64>().unwrap() }
pub fn probe(x: u32) -> u64 {
    let text = match x % 5 { 0 => "-324", 1 => "+308", 2 => "0", 3 => "-0", _ => "0007" };
    double(text).to_bits() ^ (exponent(text) as u64) ^ (unsigned("+65535") as u64)
}
pub fn unsupported(s: &str) -> bool { s.parse::<bool>().unwrap() }
pub fn error(s: &str) -> String { s.parse::<i32>().unwrap_err().to_string() }
""", """
test "unwrap standard numeric parse" {
    assert exponent("-2147483648") == -2147483648
    assert unsigned("+65535") == 65535
    assert double("-0").to_bits() == 9223372036854775808
}
""", ["unsupported", "error"])

    def test_split_before_pattern_rebind(self):
        self.translate(r"""
pub fn rebound(mut s: &str) -> usize {
    let (a, b) = s.split_once({ s = "new"; "e" }).unwrap();
    a.len() + 10 * b.len() + 100 * s.len()
}
pub fn probe(x: u32) -> u64 {
    rebound(match x % 4 { 0 => "e", 1 => "abcet", 2 => "雪eé", _ => "ee" }) as u64
}
pub fn dynamic(s: &str, message: &str) -> usize {
    s.split_once("e").expect(message).0.len()
}
""", """
test "split reads receiver before reassigning it" {
    assert rebound("abcet") == 313
    assert rebound("雪eé") == 323
}
""", ["dynamic"])

    def test_unwrap_split(self):
        self.translate(r"""
pub fn lengths(s: &str) -> usize {
    let (first, rest) = s.split_once('é').unwrap();
    let (head, last) = s.rsplit_once('é').expect("separator");
    first.len() + 16 * rest.len() + 256 * head.len() + 4096 * last.len()
}
pub fn probe(x: u32) -> u64 {
    lengths(match x % 4 { 0 => "é", 1 => "éé", 2 => "雪é𐀀éq", _ => "xyzé" }) as u64
}
pub fn stored(p: Option<(&str, &str)>) -> usize {
    p.unwrap().0.len() + p.expect("again").1.len()
}
pub fn impure(s: &str, mut count: u32) -> usize {
    s.split_once(|ch| { count += 1; ch == 'x' }).unwrap().1.len()
}
""", """
test "split and move both UTF-8 halves" {
    assert lengths("é") == 0
    assert lengths("雪é𐀀éq") == 3 + 16 * 7 + 256 * 9 + 4096
    assert stored(.Some(("雪", "é"))) == 5
}
""", ["impure"])

    def test_shortest_exponent(self):
        self.translate(r"""
pub fn sci(x: f64) -> String { format!("{x:e}") }
pub fn upper(x: f64) -> String { format!("[{x:E}]") }
pub fn probe(bits: u64) -> u64 {
    let x = f64::from_bits(bits);
    let mut result = 0u64;
    for b in sci(x).bytes() {
        result = result.wrapping_mul(257).wrapping_add(b as u64);
    }
    result
}
pub fn precision(x: f64) -> String { format!("{x:.3e}") }
pub fn other(x: f32) -> String { format!("{x:e}") }
pub fn integer(x: u32) -> String { format!("{x:e}") }
""", """
test "nearest shortest rust exponent with halfway cases" {
    assert sci(1000000000000000.25) == "1.0000000000000003e15"
    assert sci(-1000000000000000.75) == "-1.0000000000000008e15"
    assert sci(f64.from_bits(4499096027743125504)) == "5.960464477539063e-8"
    assert sci(f64.from_bits(1)) == "5e-324"
    assert sci(f64.from_bits(9218868437227405311)) == "1.7976931348623157e308"
    assert sci(f64.from_bits(9223372036854775808)) == "-0e0" && sci(0.0) == "0e0"
    assert sci(f64.from_bits(9218868437227405312)) == "inf"
    assert sci(f64.from_bits(18442240474082181120)) == "-inf"
    assert sci(f64.from_bits(18444492273895866368)) == "NaN"
    assert upper(0.0125) == "[1.25E-2]"
}
""", ["precision", "other", "integer"])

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

    def test_parse_f64(self):
        self.translate(r"""
pub fn decimal(s: &str) -> Option<f64> { s.parse::<f64>().ok() }
pub fn fallback(s: &str) -> f64 { str::parse::<f64>(s).unwrap_or(-11.0) }
pub fn convert(s: &str) -> Result<f64, u8> { s.parse::<f64>().map_err(|_| 9) }
pub fn probe(x: u32) -> u64 {
    let s = match x % 16 {
        0 => "", 1 => "-0", 2 => "+1.e-4", 3 => "NaN", 4 => "-nAn",
        5 => "-InFiNiTy", 6 => "5e-324", 7 => "-1e999", 8 => "1e-",
        9 => "9007199254740993", 10 => "1.7976931348623157e308",
        11 => "1.00000000000000011102230246251565404236316680908203125",
        12 => "1.2\0", 13 => " 1", 14 => "١", _ => "+.25"
    };
    decimal(s).unwrap_or(-11.0).to_bits()
}
pub fn narrow(s: &str) -> Option<f32> { s.parse::<f32>().ok() }
pub fn error(s: &str) -> Result<f64, String> {
    s.parse::<f64>().map_err(|e| e.to_string())
}
""", """
test "parse errors and signed zero" {
    assert decimal("-0").unwrap_or(1.0).to_bits() == 9223372036854775808
    assert decimal("-nAn").unwrap_or(1.0).to_bits() == 18444492273895866368
    assert decimal("1_2").is_none() && decimal("0x10").is_none()
    assert fallback("-.5") == -0.5 && fallback(".") == -11.0
    assert (try convert("x")).is_err() && (try convert("1.25")).ok().unwrap_or(0.0) == 1.25
}
""", ["narrow", "error"])

    def test_split_to_owned_text(self):
        self.translate(r"""
pub fn parts(s: &str, sep: char) -> Vec<String> {
    s.split(sep).map(str::to_string).collect()
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 6 {
        0 => "", 1 => "a,,", 2 => ",a,b,,c", 3 => "é,𐀀", 4 => "𐀀𐀀", _ => "\0"
    };
    let sep = if x % 2 == 0 { '𐀀' } else { ',' };
    let v = parts(s, sep);
    let mut w: Vec<String> = s.rsplitn(3, sep).map(String::from).collect();
    while w.last().is_some_and(|p| p.is_empty()) { w.pop(); }
    (v.len() + v[0].len() * 16 + w.len() * 256) as u64
}
pub fn effect(s: &str) -> Vec<String> {
    let mut n = 0;
    s.split(',').map({ n += 1; str::to_owned }).collect()
}
pub fn transformed(s: &str) -> Vec<String> {
    s.split(',').map(|p| p.replace("a", "b")).collect()
}
""", """
test "owned split keeps empty segments" {
    let v = parts(",a,,", 44)
    assert v.len() == 4 && v[0] == "" && v[1] == "a" && v[2] == "" && v[3] == ""
    assert parts("", 44).len() == 1
    assert transformed("a,c")[0] == "b"
}
""", ["effect"])

    def test_string_empty_callback(self):
        self.translate(r"""
pub fn fields(s: &str) -> Vec<String> {
    let mut parts: Vec<String> = s.split(',').map(str::to_owned).collect();
    while parts.last().is_some_and(String::is_empty) { parts.pop(); }
    parts
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 6 {
        0 => "", 1 => ",,", 2 => ",a,", 3 => "é,\0,", 4 => " , ", _ => ",𐀀,,"
    };
    fields(s).len() as u64
}
pub fn effect(s: &str) -> bool {
    let mut n = 0;
    let parts = fields(s);
    let empty = parts.last().is_some_and({ n += 1; String::is_empty });
    empty && n == 1
}
""", """
test "trim trailing empty strings only" {
    assert fields(",a,,").len() == 2 && fields(",a,,")[0] == ""
    assert fields(",,").len() == 0 && fields(" , ").len() == 2
}
""", ["effect"])
