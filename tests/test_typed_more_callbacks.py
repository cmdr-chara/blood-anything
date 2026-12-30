import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class TypedNamedCallbacks(unittest.TestCase):
    def translate(self, code, *args, direct=None):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "callbacks.rs"
            source.write_text(code)
            port = root / "port"
            result = subprocess.run([*CLI, source, port, *args], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            if direct:
                (port / "direct_test.blood").write_text(direct)
                subprocess.run(["blood", "test"], cwd=port, check=True)
            return json.loads((port / "translation.json").read_text())

    def test_character_functions(self):
        report = self.translate(r"""
pub fn blank(n: u32) -> u32 {
    let mut calls = 0;
    let s = match n % 4 {
        0 => "",
        1 => " \u{85}\u{a0}\u{2003}\u{3000}",
        2 => " \u{1c}",
        _ => "\u{200b}猫",
    };
    let blank = { calls += 1; s }.chars().all(char::is_whitespace);
    let width = s.chars().map(char::len_utf8).sum::<usize>();
    calls + 2 * blank as u32 + 4 * width as u32
}
pub fn ascii(n: u32) -> u32 {
    let s = if n % 2 == 0 { "éA9\u{130}F" } else { "\t\u{b}\u{c} " };
    let hex = s.chars().filter(char::is_ascii_hexdigit).count();
    let spaces = s.bytes().filter(u8::is_ascii_whitespace).count();
    let digits = s.as_bytes().iter().any(u8::is_ascii_digit);
    hex as u32 + 16 * spaces as u32 + 256 * digits as u32
}
pub fn numeric(n: u32) -> u32 {
    let s = if n % 2 == 0 { "猫é" } else { "a௧" };
    s.chars().any(char::is_numeric) as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertCountEqual(report["verified_symbols"], ["blank", "ascii", "numeric"])
        self.assertEqual(report["verified_samples"], 120)

    def test_constructor_arguments(self):
        report = self.translate(r"""
#[derive(Clone, Copy)]
pub struct Flag(pub u8);
#[derive(Clone, Copy)]
enum Entry { Code(u8), Empty }
pub fn make<T: Copy>(x: u8, mk: impl Fn(u8) -> T) -> T { mk(x) }
pub fn flags(n: u32) -> u32 {
    let mut calls = 0;
    let flag = make({ calls += 1; n as u8 }, Flag);
    let code = match make(7, Entry::Code) { Entry::Code(v) => v, Entry::Empty => 0 };
    calls + 3 * flag.0 as u32 + 5 * code as u32
}
""", "--verify", "--edges", "--count", "40", direct="""
namespace baport
test "generic constructor" {
    let flag = make<Flag>(37, { (v: u8) -> Flag => Flag { field0: v } })
    assert flag.field0 == 37
}
""")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 40)

    def test_reject_constructor_argument_effects(self):
        report = self.translate(r"""
struct Flag(u8);
fn make(mk: impl Fn(u8) -> Flag) -> Flag { mk(7) }
pub fn effect() -> u32 {
    let mut calls = 0;
    let flag = make({ calls += 1; Flag });
    calls + flag.0 as u32
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["effect"]["todo"], "effectful function item argument")

    def test_local_constructors(self):
        report = self.translate(r"""
#[derive(Clone, Copy)]
struct Flag(u8);
enum Entry { Code(u32), Empty }
fn keep(f: &Flag) -> bool { f.0 % 2 == 1 }
pub fn flags(n: u32) -> u32 {
    let mut calls = 0;
    let xs: Vec<Flag> = (0..{ calls += 1; (n % 12) as u8 }).map(Flag).filter(keep).collect();
    let mut sum = calls;
    for x in xs { sum += x.0 as u32; }
    sum
}
pub fn entries(n: u32) -> u32 {
    let entries: Vec<Entry> = [n, 3].into_iter().map(Entry::Code).collect();
    let mut sum = 0u32;
    for e in entries {
        match e { Entry::Code(x) => sum ^= x, Entry::Empty => sum += 1 }
    }
    sum
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 80)

    def test_reject_non_scalar_constructors(self):
        report = self.translate(r"""
struct Owner(String);
pub fn names(xs: Vec<String>) -> usize { xs.into_iter().map(Owner).count() }
struct Borrowed<'a>(&'a u32);
pub fn borrowed(xs: &[u32]) -> usize { xs.iter().map(Borrowed).count() }
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["names"]["todo"], "unsupported constructor callback")
        self.assertTrue(items["borrowed"]["todo"])

    def test_integer_strings(self):
        report = self.translate(r"""
pub fn digits(n: i32, m: u64) -> u32 {
    let mut calls = 0;
    let signed: Vec<String> = { calls += 1; [n, 0, -1] }.iter().map(i32::to_string).collect();
    let unsigned: Vec<String> = [m, 0].iter().map(ToString::to_string).collect();
    let mut hash = calls as u32;
    for s in signed {
        for b in s.bytes() { hash = hash.wrapping_mul(31) ^ b as u32; }
    }
    for s in unsigned {
        for b in s.bytes() { hash = hash.wrapping_mul(31) ^ b as u32; }
    }
    hash
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 40)

    def test_custom_to_string(self):
        report = self.translate(r"""
pub struct Other(pub u32);
impl ToString for Other {
    fn to_string(&self) -> String {
        if self.0 == 0 { "zero".to_owned() } else { "other".to_owned() }
    }
}
pub fn custom(xs: &[Other]) -> usize { xs.iter().map(ToString::to_string).count() }
pub fn observed(n: u32) -> u32 {
    let xs = [Other(n), Other(0)];
    let size: usize = xs.iter().map(ToString::to_string).map(|s| s.len()).sum();
    (100 * custom(&xs) + size) as u32
}
""", "--verify", "--edges", "--count", "40")
        items = {f["name"]: f for f in report["functions"]}
        self.assertIsNone(items["custom"]["todo"])
        self.assertIsNone(items["observed"]["todo"])
        self.assertEqual(report["verified_samples"], 40)

    def test_chunk_copy(self):
        report = self.translate(r"""
#[derive(Clone, Copy)]
struct Range { min: u32, max: u32 }
pub fn ranges(n: u32) -> u32 {
    let mut calls = 0;
    let mut xs = [Range { min: 0, max: n }, Range { min: 1, max: 4 }, Range { min: 8, max: 9 }];
    let parts: Vec<Vec<Range>> = xs.chunks({ calls += 1; (n % 4 + 1) as usize })
        .map(<[Range]>::to_vec).collect();
    xs[0].max = 7;
    let mut hash = calls + xs[0].max;
    for part in parts {
        hash = hash.wrapping_mul(17) ^ part.len() as u32;
        for r in part { hash = hash.wrapping_mul(31) ^ r.min ^ r.max; }
    }
    hash
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 40)

    def test_reject_custom_slice_clone(self):
        report = self.translate(r"""
struct Special(u32);
impl Clone for Special {
    fn clone(&self) -> Self { Special(self.0.wrapping_add(1)) }
}
pub fn custom(xs: &[Special]) -> usize { xs.chunks(1).map(<[Special]>::to_vec).count() }
pub fn refs(xs: &[&u32]) -> usize { xs.chunks(1).map(<[&u32]>::to_vec).count() }
""")
        items = {f["name"]: f for f in report["functions"]}
        for name in ["custom", "refs"]:
            self.assertEqual(items[name]["todo"], "unsupported slice clone callback", name)

    def test_named_positions(self):
        report = self.translate(r"""
fn odd(x: &u32) -> bool { x % 2 == 1 }
pub fn offsets(n: u32) -> u32 {
    let mut seen = 0;
    let xs = [n, 2, 3, 8, n % 5];
    let first = xs.iter().take((n % 6) as usize)
        .map(|v| { seen += 1; v }).position(odd).unwrap_or(9);
    let last = { seen += 10; xs }.iter().rposition(odd).unwrap_or(9);
    seen + 100 * first as u32 + 1000 * last as u32
}
pub fn whitespace(n: u32) -> u32 {
    let s = if n % 2 == 0 { "猫a\u{2003}x" } else { "猫a" };
    s.chars().position(char::is_whitespace).unwrap_or(7) as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 80)

    def test_reject_positions(self):
        report = self.translate(r"""
fn odd(x: &u32) -> bool { x % 2 == 1 }
pub fn effect(xs: &[u32]) -> usize {
    let mut calls = 0;
    let index = xs.iter().position({ calls += 1; odd });
    index.unwrap_or(0) + calls
}
pub fn reversed(xs: &[u32]) -> usize {
    let mut calls = 0;
    let index = xs.iter().map(|x| { calls += 1; x }).rposition(odd);
    index.unwrap_or(0) + calls
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["effect"]["todo"], "iterator callback is not a closure")
        self.assertEqual(items["reversed"]["todo"], "position predicate")

    def test_find_map(self):
        report = self.translate(r"""
fn first_odd(x: &u32) -> Option<u32> {
    if x % 2 == 1 { Some(*x) } else { None }
}
pub fn first(n: u32) -> u32 {
    let mut seen = 0;
    let xs = [0, n % 8, 3, 9];
    let value = xs.iter().take((n % 5) as usize)
        .map(|x| { seen += 1; x }).find_map(first_odd);
    seen * 17 + value.unwrap_or(15)
}
pub fn anchor(n: u32) -> u32 {
    let mut calls = 0;
    let xs = [None, Some(4), Some(9)];
    let value = (0..(n % 4) as usize).find_map(|i| { calls += 1; xs[i] });
    calls * 17 + value.unwrap_or(15)
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 80)

    def test_find_map_copy_and_shared_text(self):
        report = self.translate(r"""
fn nonzero(x: &u32) -> Option<u32> { if *x != 0 { Some(*x) } else { None } }
fn first_text(rows: &[String]) -> Option<&str> {
    rows.iter().find_map(|row| {
        let text = row.trim();
        if text.is_empty() { None } else { Some(text) }
    })
}
pub fn both(n: u32) -> u32 {
    let limit = (n % 4) as usize;
    let numbers = [0u32, 9, 2];
    let found = numbers.iter().take(limit).find_map(nonzero);
    let rows = vec![String::from(" "), String::from(" é "), String::from("late")];
    let mut calls = 0u32;
    let name = rows.iter().take(limit).find_map(|row| {
        calls += 1;
        let text = row.trim();
        if text.is_empty() { None } else { Some(text) }
    });
    let score = match name { Some("é") => 100, Some(_) => 200, None => 300 };
    found.unwrap_or(7) + 10 * calls + score
        + if first_text(&rows) == Some("é") { 1000 } else { 0 }
}
""", "--verify", "--edges", "--count", "64")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 64)

    def test_reject_find_map(self):
        report = self.translate(r"""
fn alias(x: &u32) -> Option<&u32> { Some(x) }
pub fn escape(xs: &[u32]) -> Option<&u32> { xs.iter().find_map(alias) }
fn value(x: &u32) -> Option<u32> { Some(*x) }
pub fn effect(xs: &[u32]) -> u32 {
    let mut calls = 0;
    let x = xs.iter().find_map({ calls += 1; value });
    x.unwrap_or(0) + calls
}
fn text(_: u32) -> Option<&'static str> { Some("x") }
pub fn text_effect() -> Option<&'static str> {
    (0..3).find_map({ assert!(false); text })
}
pub fn slices(xs: &[Vec<u8>]) -> Option<&[u8]> {
    xs.iter().find_map(|row| Some(row.as_slice()))
}
pub fn unordered(xs: &std::collections::HashSet<String>) -> Option<&str> {
    xs.iter().find_map(|s| Some(s.as_str()))
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["escape"]["todo"], "find_map item")
        self.assertEqual(items["effect"]["todo"], "iterator callback is not a closure")
        self.assertEqual(items["text_effect"]["todo"], "iterator callback is not a closure")
        self.assertEqual(items["slices"]["todo"], "find_map item")
        self.assertTrue(items["unordered"]["todo"])

    def test_named_filter_map(self):
        report = self.translate(r"""
struct Category { value: u32 }
impl Category {
    fn saved(&self) -> Option<u32> {
        if self.value % 2 == 0 { Some(self.value) } else { None }
    }
}
fn checked(n: u32) -> Option<u32> {
    if n == 0 { None } else { Some(n.wrapping_add(7)) }
}
pub fn saved(n: u32) -> u32 {
    let xs = [Category { value: n }, Category { value: 1 }, Category { value: 4 }];
    let mut calls = 0;
    let ys: Vec<u32> = xs.iter().map(|v| { calls += 1; v })
        .filter_map(Category::saved).filter_map(checked).take(1).collect();
    ys.iter().fold(calls, |a, &b| a ^ b)
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 40)

    def test_filter_map_rejects_borrows_and_effects(self):
        report = self.translate(r"""
fn borrowed(x: &u32) -> Option<&u32> { Some(x) }
pub fn escaping(xs: &[u32]) -> usize { xs.iter().filter_map(borrowed).count() }
fn copied(x: &u32) -> Option<u32> { Some(*x) }
pub fn effect(xs: &[u32]) -> usize {
    let mut calls = 0;
    let count = xs.iter().filter_map({ calls += 1; copied }).count();
    calls + count
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["escaping"]["todo"], "filter_map item")
        self.assertEqual(items["effect"]["todo"], "filter_map callback")

    def test_write_into_string_and_qualified_try_into(self):
        report = self.translate(r"""
use std::fmt::Write;
pub fn append(x: u32) -> String {
    let mut out = String::from("a");
    let n: u8 = TryInto::try_into(x).unwrap();
    write!(out, "{n:02X}/{n:04b}").unwrap();
    write!(out, "|{}", "xy".repeat(2)).unwrap();
    out
}
pub struct Failing;
impl core::fmt::Display for Failing {
    fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { Err(core::fmt::Error) }
}
pub fn failing_display() {
    let mut out = String::new();
    write!(out, "{}", Failing).unwrap();
}
pub struct Reject;
impl Write for Reject {
    fn write_str(&mut self, _: &str) -> std::fmt::Result { Err(std::fmt::Error) }
}
pub fn rejected(x: u32) {
    let mut out = Reject;
    write!(out, "{x}").unwrap();
}
""", direct="""namespace baport
test "format an integer twice into a nonempty string" {
    assert append(10) == "a0A/1010|xyxy"
    assert append(255) == "aFF/11111111|xyxy"
}
""")
        functions = {f["name"]: f for f in report["functions"]}
        self.assertIsNone(functions["append"]["todo"])
        self.assertIsNotNone(functions["rejected"]["todo"])
        self.assertIsNotNone(functions["failing_display"]["todo"])

    def test_foreign_math_uses_symbol_and_signature(self):
        report = self.translate(r"""
unsafe extern "C" {
    #[link_name = "fmod"]
    fn remainder(a: f64, b: f64) -> f64;
    fn powf(a: f32, b: f32) -> f32;
    #[link_name = "other_sin"]
    fn sin(x: f64) -> f64;
    fn atan2(x: f64) -> f64;
    fn cosf(x: f64) -> f64;
    fn exp(x: f64, ...) -> f64;
}
unsafe extern "C-unwind" { fn tan(x: f64) -> f64; }
pub fn modulo(a: f64, b: f64) -> f64 { unsafe { remainder(a, b) } }
pub fn power(a: f32, b: f32) -> f32 { unsafe { powf(a, b) } }
pub fn wrong_symbol(x: f64) -> f64 { unsafe { sin(x) } }
pub fn wrong_arity(x: f64) -> f64 { unsafe { atan2(x) } }
pub fn wrong_type(x: f64) -> f64 { unsafe { cosf(x) } }
pub fn variadic(x: f64) -> f64 { unsafe { exp(x) } }
pub fn unwind(x: f64) -> f64 { unsafe { tan(x) } }
pub fn cos(x: f64) -> f64 { x + 7.0 }
pub fn ordinary(x: f64) -> f64 { cos(x) }
""", direct="""namespace baport
test "linker symbol and local function" {
    provide { BaFfi } {
        assert modulo(-5.25, 2.0) == -1.25
        assert power(2.0f32, 3.0f32) == 8.0f32
    }
    assert ordinary(1.0) == 8.0
}
""")
        functions = {f["name"]: f for f in report["functions"]}
        for name in ["modulo", "power"]:
            self.assertEqual(functions[name]["needs"], ["BaFfi"])
        self.assertEqual(functions["ordinary"]["needs"], [])
        self.assertEqual(
            {name for name, f in functions.items() if f["todo"]},
            {"wrong_symbol", "wrong_arity", "wrong_type", "variadic", "unwind"},
        )

    def test_numeric_functions(self):
        report = self.translate(r"""
pub fn levels(n: i32, limit: u32) -> i32 {
    let xs = [n, -7, 12];
    let mut calls = 0;
    let lo = xs.iter().take((limit % 4) as usize).map(|&v| v)
        .fold({ calls += 1; 100 }, i32::min);
    let hi = xs.into_iter().take((limit % 4) as usize).fold(-100, i32::max);
    lo ^ hi ^ calls
}
pub fn span(a: f32, b: f32) -> u32 {
    let xs = [a, b];
    let lo = xs.iter().map(|&v| v).fold(f32::INFINITY, f32::min);
    let hi = xs.into_iter().fold(f32::NEG_INFINITY, f32::max);
    lo.to_bits().wrapping_mul(37) ^ hi.to_bits()
}
pub fn floor(a: f32) -> u32 {
    let mut calls = 0;
    let points = { calls += 1; [a, -0.0, -1.5] }.map(f32::floor).map(f32::to_bits);
    calls ^ points[0] ^ points[1] ^ points[2]
}
pub fn wide(x: f64) -> u64 {
    let xs = [x, -1.5, 1.0];
    xs.into_iter().map(f64::floor).fold(f64::NEG_INFINITY, f64::max).to_bits()
}
pub fn edge(n: u32) -> u32 {
    let a = if n % 2 == 0 { -0.0f32 } else { 0.0f32 };
    let b = if n % 3 == 0 { f32::NAN } else { -a };
    let lo = [b].into_iter().fold(a, f32::min);
    let hi = [a].into_iter().fold(b, f32::max);
    if n % 5 == 0 { lo.to_bits() } else { hi.to_bits() }
}
""", "--verify", "--edges", "--count", "80")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 400)

    def test_reject_numeric_lookalikes(self):
        report = self.translate(r"""
#[derive(PartialEq, Eq, PartialOrd)]
struct Other(u32);
impl Ord for Other {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
    fn max(self, _: Self) -> Self { self }
}
pub fn custom(n: u32) -> u32 {
    [Other(n)].into_iter().fold(Other(7), Other::max).0
}
pub fn effects(n: f32) -> u32 {
    let mut count = 0;
    let xs: [f32; 0] = [];
    let _values = xs.map({ count += 1; f32::floor });
    count
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["custom"]["todo"], "unsupported function callback")
        self.assertEqual(items["effects"]["todo"], "effectful array callback")

    def test_lengths_and_emptiness(self):
        report = self.translate(r"""
pub fn code_units(n: u32) -> u32 {
    let mut calls = 0;
    let units: usize = { calls += 1; "\u{0}\u{ffff}\u{10000}\u{10ffff}猫" }
        .chars().take((n % 6) as usize).map(char::len_utf16).sum();
    calls + units as u32
}
pub fn rows(n: u32) -> u32 {
    let rows = vec![vec![], vec![n, 2], vec![3]];
    let mut seen = 0;
    let empty = rows.iter().take((n % 4) as usize)
        .map(|x| { seen += 1; x }).all(Vec::is_empty);
    let len = rows.iter().map(Vec::len).sum::<usize>();
    let chunks = rows[1].chunks(1).map(<[u32]>::len).sum::<usize>();
    seen + 4 * empty as u32 + 8 * len as u32 + 64 * chunks as u32
}
pub fn text(n: u32) -> u32 {
    let words = vec!["".to_string(), "猫".to_string()];
    let len = words.iter().map(String::len).sum::<usize>();
    let empty = words.iter().skip((n % 2) as usize).any(String::is_empty);
    len as u32 + 8 * empty as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 120)

    def test_effectful_length_callback(self):
        report = self.translate(r"""
pub fn effect(xs: &[Vec<u32>]) -> usize {
    let mut count = 0;
    let n = xs.iter().map({ count += 1; Vec::len }).sum::<usize>();
    count + n
}
""")
        self.assertEqual(report["functions"][0]["todo"], "iterator callback is not a closure")

    def test_named_read_only_callbacks(self):
        report = self.translate(r"""
struct Part { n: u32 }
struct CopyOfPart { text: String, n: u32 }
impl Part {
    fn has_injury(&self) -> bool { self.n == 7 }
    fn make_copy(&self) -> CopyOfPart {
        CopyOfPart { text: "雪".to_owned(), n: self.n.wrapping_add(3) }
    }
}
fn score(p: &CopyOfPart) -> u32 { p.n ^ p.text.len() as u32 }
fn add(acc: u32, p: &Part) -> u32 { acc.wrapping_mul(31).wrapping_add(p.n) }
pub fn inspect(n: u32) -> u32 {
    let xs = vec![Part { n }, Part { n: 7 }, Part { n: 3 }];
    let mut seen = 0;
    let hit = xs.iter().take((n % 4) as usize).map(|x| { seen += 1; x }).any(Part::has_injury);
    let ys: Vec<CopyOfPart> = xs.iter().map(Part::make_copy).collect();
    let hash = ys.iter().map(score).fold(0u32, |a, v| a.wrapping_mul(11) ^ v);
    hash ^ xs.iter().fold(5, add) ^ seen ^ ((hit as u32) << 8)
}
fn nonzero(n: &u32) -> bool { *n != 0 }
pub fn selected(n: u32) -> u32 {
    let mut calls = 0;
    let n = { calls += 1; [n, 0, 1] }.into_iter().filter(nonzero).count();
    calls + n as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 80)

    def test_reject_mutable_and_escaping_items(self):
        report = self.translate(r"""
use std::cell::Cell;
fn bump(x: &Cell<u32>) -> u32 { x.replace(7) }
pub fn cells(xs: &[Cell<u32>]) -> usize { xs.iter().map(bump).count() }
fn update(x: &mut u32) { *x = 1; }
pub fn write(xs: &mut [u32]) { xs.iter_mut().for_each(update); }
fn borrow(x: &u32) -> &u32 { x }
pub fn escape(xs: &[u32]) -> usize { xs.iter().map(borrow).count() }
fn fail(x: &u32) -> Result<u32, u32> { Err(*x) }
pub fn errors(xs: &[u32]) -> usize { xs.iter().map(fail).count() }
""")
        items = {f["name"]: f for f in report["functions"]}
        for name in ["cells", "write", "escape", "errors"]:
            self.assertEqual(items[name]["todo"], "unsupported function callback", name)

    def test_variant_predicates(self):
        report = self.translate(r"""
pub fn slots(n: u32) -> u32 {
    let xs = [Some(n), None, Some(9), None];
    let mut seen = 0;
    let gap = xs.iter().map(|v| { seen += 1; v }).position(Option::is_none).unwrap_or(9);
    let last = xs.iter().rposition(Option::is_some).unwrap_or(9);
    let mask: Vec<bool> = xs.iter().take((n % 5) as usize).map(Option::is_some).collect();
    let mut out = seen + gap as u32 * 11 + last as u32 * 17;
    for b in mask { out = out * 2 + b as u32; }
    out + xs.into_iter().filter(Option::is_some).count() as u32
}
pub fn outcomes(n: u32) -> u32 {
    let xs: [Result<u32, u32>; 3] = [Ok(n), Err(9), Ok(4)];
    let mut calls = 0;
    let ok = xs.iter().map(|x| { calls += 1; x }).all(Result::is_ok);
    let failed = xs.iter().take((n % 4) as usize).any(Result::is_err);
    let kept = xs.into_iter().filter(Result::is_ok).count();
    calls + 10 * ok as u32 + 20 * failed as u32 + 100 * kept as u32
}
struct Custom { n: u32 }
impl Custom {
    fn is_ok(&self) -> bool { self.n == 3 }
}
pub fn retained(n: u32) -> u32 {
    let xs = vec![Some("猫".to_owned()), None, Some("x".to_owned())];
    let count = xs.iter().take((n % 4) as usize).any(Option::is_none);
    let index = xs.iter().position(Option::is_some).unwrap_or(8);
    let scores = [Custom { n }, Custom { n: 5 }];
    let hit = scores.iter().any(Custom::is_ok);
    count as u32 + index as u32 + 4 * hit as u32 + xs.len() as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 120)

    def test_variant_predicate_effects(self):
        report = self.translate(r"""
pub fn effect(xs: &[Option<u32>]) -> bool {
    let mut calls = 0;
    let ok = xs.iter().all({ calls += 1; Option::is_some });
    ok && calls == 1
}
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["effect"]["todo"], "iterator callback is not a closure")

    def test_function_pointer_predicates(self):
        report = self.translate(r"""
pub fn any_value(xs: &[Result<u32, u32>], f: fn(&Result<u32, u32>) -> bool) -> bool {
    xs.iter().any(f)
}
pub fn all_chars(s: &str, f: fn(char) -> bool) -> bool { s.chars().all(f) }
fn is_seven(x: &Result<u32, u32>) -> bool { *x == Ok(7) }
fn is_x(c: char) -> bool { c == 'x' }
pub fn check(n: u32) -> u32 {
    let xs = [Err(7), Ok(n % 10), Ok(7)];
    let s = match n % 3 { 0 => "", 1 => "xxx", _ => "x猫x" };
    let a = any_value(&xs[..(n % 4) as usize], is_seven);
    let b = all_chars(s, is_x);
    a as u32 + 2 * b as u32
}
""", "--verify", "--edges", "--count", "50")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertIn("check", report["verified_symbols"])

    def test_sibling_function_items(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "Cargo.toml"
            manifest.write_text('[workspace]\nmembers = ["text", "app"]\nresolver = "2"\n')
            for name, dep in [("text", ""), ("app", 'util = { path = "../text", package = "text" }')]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                    f'[dependencies]\n{dep}\n'
                )
            (root / "text/src/lib.rs").write_text(r"""
pub fn trim(s: &str) -> &str { s.trim_matches(|c: char| c <= ' ') }
pub fn is_space(c: char) -> bool { c == ' ' || c == '\t' }
pub fn mark(c: char) -> Option<u32> { if c == ';' { Some(5) } else { None } }
pub fn bad(s: &str) -> bool { std::env::var(s).is_ok() }
pub fn bump(n: &mut u32) { *n += 1; }
""")
            (root / "app/src/lib.rs").write_text(r"""
pub use util::trim as strip;
pub fn run(n: u32) -> u32 {
    let mut calls = 0;
    let s = if n == 0 { "a ; \t;猫" } else { "\u{1c}b; \u{a0};" };
    let xs: Vec<&str> = { calls += 1; s }.split(';').map(strip).collect();
    let mut out = calls + 2 * s.chars().take(n as usize).any(util::is_space) as u32;
    out += s.chars().take(n as usize).find_map(util::mark).unwrap_or(0);
    for x in xs { out = out * 13 + x.len() as u32; }
    out
}
pub fn unavailable(s: &str) -> bool { s.split(';').any(util::bad) }
pub fn mutable(xs: &mut [u32]) { xs.iter_mut().for_each(util::bump); }
""")
            (root / "app/src/main.rs").write_text(r'''
fn main() {
    println!("namespace baport\ntest \"named imports\" {{");
    for n in 0..10 {
        println!("    assert ba_app.run({n}) == {}", app::run(n));
    }
    println!("}}");
}
''')
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "-p", "app"], cwd=root, text=True
            )
            port = root / "out"
            result = subprocess.run([*CLI, "--workspace", manifest, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(items["ba_app.run"]["todo"])
            self.assertIn("ba_text.trim", items["ba_app.run"]["calls"])
            self.assertIn("ba_text.is_space", items["ba_app.run"]["calls"])
            self.assertIn("ba_text.mark", items["ba_app.run"]["calls"])
            for name in ["ba_app.mutable", "ba_app.unavailable"]:
                self.assertTrue(items[name]["todo"], name)
            (port / "linked_test.blood").write_text(oracle)
            subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_reject_effectful_items(self):
        report = self.translate(r"""
fn is_whitespace(c: char) -> bool { c == 'x' }
pub fn effects(s: &str) -> usize {
    let mut calls = 0;
    let ok = s.chars().all({ calls += 1; is_whitespace });
    calls + ok as usize
}
pub fn effects_std(s: &str) -> usize {
    let mut calls = 0;
    let n = s.chars().filter({ calls += 1; char::is_ascii_digit }).count();
    calls + n
}
""")
        items = {f["name"]: f for f in report["functions"]}
        for name in ["effects", "effects_std"]:
            self.assertEqual(items[name]["todo"], "iterator callback is not a closure", name)


if __name__ == "__main__":
    unittest.main()
