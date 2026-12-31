import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedBorrowTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(report["parser"], "rustc_driver")
        return report, {f["name"]: f for f in report["functions"]}

    def test_generic_field_keeps_its_owner(self):
        source = self.root / "borrow_record.rs"
        source.write_text(r'''
pub struct Pool<T> { pub items: Vec<T>, pub it: std::iter::Fuse<T> }
pub struct Holder<T> { pub pool: Pool<T> }
impl<T> Holder<T> {
    pub fn src(&self) -> &Pool<T> { &self.pool }
}
pub struct Wrapped<T>(Holder<T>);
impl<T> std::ops::Deref for Wrapped<T> {
    type Target = Holder<T>;
    fn deref(&self) -> &Holder<T> { panic!() }
}
pub fn unproven<T>(w: &Wrapped<T>) -> &Pool<T> { &w.pool }
pub fn choose<T>(holder: &Holder<T>, alternative: &Holder<T>) -> bool {
    holder.src().items.len() == alternative.src().items.len()
}
''')
        port = self.root / "port"
        report, items = self.translate(source, port)
        getter = next(f for f in report["functions"] if f["rust"].endswith("::src"))
        self.assertIsNone(getter["todo"])
        self.assertTrue(items["unproven"]["todo"])
        self.assertIsNone(items["choose"]["todo"])
        name = getter["name"]
        module = (port / "port.blood").read_text()
        self.assertIn("-> view Pool<T> from { this }", module)
        probe = port / "borrow_test.blood"
        probe.write_text(f'''namespace baport

test "view reads through the original holder" {{
    let holder = Holder<u8> {{ pool: Pool<u8> {{ items: [7u8, 8u8], it: Ext_std__iter__Fuse<u8> {{ iter: .None }} }} }}
    let other = Holder<u8> {{ pool: Pool<u8> {{ items: [7u8], it: Ext_std__iter__Fuse<u8> {{ iter: .None }} }} }}
    let view1 = {name}<u8>(holder)
    assert view1.items[1] == 8u8
    assert !choose<u8>(holder, other)
    holder.pool.items.push(9u8)
    assert {name}<u8>(holder).items[2] == 9u8
}}
''')
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
        probe.write_text(probe.read_text().replace(
            "assert view1.items[1]", "holder.pool.items.push(0u8)\n    assert view1.items[1]"
        ))
        rejected = subprocess.run(["blood", "check", "--json"], cwd=port, capture_output=True, text=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("rejected live_view:", rejected.stdout)

    def test_static_text_fields_copy_by_value(self):
        source = self.root / "static_text.rs"
        source.write_text(r'''
#[derive(Clone, Copy)]
pub struct Key(pub &'static str);
pub struct Entry<T> { pub key: Key, pub rank: T }
impl<T> Entry<T> {
    pub const fn new(name: &'static str, rank: T) -> Self {
        Entry { key: Key(name), rank }
    }
    pub fn key(&self) -> Key { self.key }
}
#[derive(Clone, Copy)]
pub struct Labels { pub names: [&'static str; 2] }
#[derive(Clone, Copy)]
pub struct Catalog { pub labels: Labels, pub metadata: (Key, u8) }
#[derive(Clone, Copy)]
pub struct Codes { pub values: [u8; 2] }

pub fn maybe(s: &str) -> Option<&str> {
    if s.is_empty() { None } else { Some(s) }
}

pub fn make(names: [&'static str; 2]) -> Labels { Labels { names } }
pub fn pair(k: Key, labels: Labels) -> Catalog { Catalog { labels, metadata: (k, 5) } }
pub fn rename(labels: &mut Labels, name: &'static str) { labels.names[0] = name; }
pub fn twice(labels: Labels) -> [Labels; 2] { [labels; 2] }
pub fn accept(labels: Labels) -> Result<Labels, u8> { Ok(labels) }
fn pick(n: &mut u8) -> &'static str { *n += 1; if *n == 1 { "é" } else { "" } }
pub fn probe(rank: u8) -> u64 {
    let mut n = 0;
    let item = Entry::new(pick(&mut n), rank);
    let labels = make([item.key().0, pick(&mut n)]);
    let table = pair(item.key(), labels);
    let mut copy = table.labels;
    rename(&mut copy, "abc");
    (copy.names[0].len() + labels.names[0].len() + table.labels.names[0].len()
        + table.labels.names[1].len() + table.metadata.0.0.len()) as u64
        + item.rank as u64 + n as u64
}
''')
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 40)
        module = port / "module.blood"
        blood = module.read_text()
        self.assertIn("@derive(Copy)\npub struct Codes", blood)
        (port / "behavior.blood").write_text('''namespace baport

test "empty text returns a fresh None" {
    assert maybe("").is_none()
    assert maybe("ok").is_some()
}

test "generic constructor and borrowed getter own the text" {
    let item = Entry_T__new<u8>("雪", 4)
    assert Entry_T__key<u8>(item).field0 == "雪"
    assert item.key.field0 == "雪" && item.rank == 4
}

test "copies have independent array storage" {
    let table = make(["red", "blue"])
    let copies = twice(table)
    rename(mut copies[0], "")
    assert copies[0].names[0] == "" && copies[1].names[0] == "red"
    let accepted = match (try accept(table)) {
        .Ok(got) => got.names[1] == "blue",
        .Err(_) => false,
    }
    assert accepted
    assert table.names[0] == "red"
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

        # Restore the two original errors and require both diagnostics.
        broken = blood.replace("field0: (name).clone()", "field0: name")
        module.write_text(broken.replace("pub struct Labels", "@derive(Copy)\npub struct Labels"))
        for command in ("check", "test"):
            result = subprocess.run(["blood", command], cwd=port, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            for error in ("moved_read_param", "invalid_copy"):
                self.assertIn(error, result.stdout + result.stderr)

    def test_match_string_and_bytes_views(self):
        source = self.root / "match_views.rs"
        source.write_text(r'''
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct MatchStr<'h> {
    haystack: &'h str,
    start: usize,
    end: usize,
}

impl<'h> MatchStr<'h> {
    pub fn start(&self) -> usize { self.start }
    pub fn end(&self) -> usize { self.end }
    pub fn is_empty(&self) -> bool { self.start == self.end }
    pub fn len(&self) -> usize { self.end - self.start }
    pub fn range(&self) -> core::ops::Range<usize> { self.start..self.end }
    pub fn as_str(&self) -> &'h str { &self.haystack[self.range()] }
    fn new(haystack: &'h str, start: usize, end: usize) -> MatchStr<'h> {
        MatchStr { haystack, start, end }
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
pub struct MatchBytes<'h> {
    haystack: &'h [u8],
    start: usize,
    end: usize,
}

impl<'h> MatchBytes<'h> {
    pub fn start(&self) -> usize { self.start }
    pub fn end(&self) -> usize { self.end }
    pub fn is_empty(&self) -> bool { self.start == self.end }
    pub fn len(&self) -> usize { self.end - self.start }
    pub fn range(&self) -> core::ops::Range<usize> { self.start..self.end }
    pub fn as_bytes(&self) -> &'h [u8] { &self.haystack[self.range()] }
    fn new(haystack: &'h [u8], start: usize, end: usize) -> MatchBytes<'h> {
        MatchBytes { haystack, start, end }
    }
}

pub fn string_match_len(n: i32) -> i32 {
    let text = "Greek: αβγδ";
    let m = MatchStr::new(text, 7, 15);
    m.len() as i32 + n * 0
}

pub fn string_match_start(n: i32) -> i32 {
    let text = "Greek: αβγδ";
    let m = MatchStr::new(text, 7, 15);
    m.start() as i32 + n * 0
}

pub fn string_slice_len(n: i32) -> i32 {
    let text = "Greek: αβγδ";
    let m = MatchStr::new(text, 7, 15);
    m.as_str().len() as i32 + n * 0
}

pub fn bytes_slice_len(n: i32) -> i32 {
    let text = "Greek: αβγδ".as_bytes();
    let m = MatchBytes::new(text, 7, 15);
    m.as_bytes().len() as i32 + n * 0
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "16"
        )
        port = self.root / "port"
        self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["string_match_len", "string_match_start", "string_slice_len", "bytes_slice_len"],
        )
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["MatchStr__h__as_str"]["todo"])
        self.assertIsNone(items["MatchBytes__h__as_bytes"]["todo"])
        blood = (port / "port.blood").read_text()
        self.assertIn("pub struct MatchStr { haystack: str", blood)
        self.assertIn("pub struct MatchBytes { haystack: [u8]", blood)
        self.assertIn("this.haystack[this.start..this.end]", blood)
        (port / "behavior.blood").write_text('''namespace baport

test "UTF-8 string and byte views match" {
    let text = "Greek: αβγδ"
    let bytes = std.bytes.of_str(text)
    let s = MatchStr__h__new(text, 7, 15)
    let b = MatchBytes__h__new(bytes, 7, 15)
    assert MatchStr__h__as_str(s) == "αβγδ"
    assert MatchStr__h__len(s) == 8
    assert MatchBytes__h__len(b) == 8
    assert MatchStr__h__range(s) == (7, 15) && MatchBytes__h__range(b) == (7, 15)
    assert std.bytes.cmp(MatchBytes__h__as_bytes(b), std.bytes.of_str("αβγδ")) == .Equal
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unrepresentable_borrowed_fields_and_returns_stay_todo(self):
        source = self.root / "unsupported_borrows.rs"
        source.write_text(r'''
pub struct MutableBytes<'h> {
    haystack: &'h mut [u8],
}

pub struct NestedText<'h> {
    pair: (&'h str, i32),
}

pub struct Wrapper(i32);
impl Wrapper {
    pub fn deref(&self) -> &i32 { &self.0 }
}
pub fn free(n: i32) -> i32 { n }
''')
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["symbols"], ["Wrapper_deref", "free"])
        self.assertIsNone(items["Wrapper_deref"]["todo"])
        diagnostics = "\n".join(report["diagnostics"])
        self.assertIn("struct MutableBytes { haystack: [u8] }", (self.root / "port/port.blood").read_text())
        self.assertNotIn("borrowed field NestedText.pair", diagnostics)

    def test_inlining_requires_exact_start_end_range_method(self):
        source = self.root / "range_shape.rs"
        source.write_text(r'''
pub struct Span<'h> {
    haystack: &'h str,
    start: usize,
    end: usize,
}
impl<'h> Span<'h> {
    fn new(haystack: &'h str) -> Span<'h> {
        Span { haystack, start: 1, end: 4 }
    }
    pub fn wrong_range(&self) -> core::ops::Range<usize> { self.end..self.start }
    pub fn slice_wrong(&self) -> &'h str { &self.haystack[self.wrong_range()] }
    pub fn range(&self) -> core::ops::Range<usize> { self.start..self.end }
    pub fn slice_right(&self) -> &'h str { &self.haystack[self.range()] }
}
pub fn right(n: i32) -> i32 {
    let span = Span::new("abcdef");
    span.slice_right().len() as i32 + n * 0
}
pub fn wrong(n: i32) -> i32 {
    let span = Span::new("abcdef");
    span.slice_wrong().len() as i32 + n * 0
}
''')
        _, items = self.translate(source, self.root / "port")
        self.assertIsNone(items["Span__h__slice_right"]["todo"])
        self.assertIsNone(items["right"]["todo"])
        self.assertTrue(items["Span__h__slice_wrong"]["todo"])
        self.assertTrue(items["wrong"]["todo"])

    def test_copy_snapshots_and_shared_slice_views(self):
        source = self.root / "copy_snapshots.rs"
        source.write_text(r'''
pub struct Pair([i32; 2]);
impl Pair {
    fn new() -> Pair { Pair([7, 11]) }
    pub fn at(&self, index: usize) -> &i32 { &self.0[index] }
}
pub fn copy_cell(n: i32) -> i32 {
    let pair = Pair::new();
    *pair.at(n as usize % 2)
}
pub fn tail_len(n: i32) -> i32 {
    let row = [3, 5, 8, 13];
    tail(&row).len() as i32 + n * 0
}
fn tail<'a>(xs: &'a [i32]) -> &'a [i32] { &xs[1..] }
pub fn byte_sum(text: &str) -> u64 {
    let mut sum = 0;
    for byte in text.as_bytes() { sum += *byte as u64; }
    sum
}
pub fn byte_at(text: &str, index: usize) -> u8 { text.as_bytes()[index] }
fn tail_mut<'a>(xs: &'a mut [i32]) -> &'a mut [i32] { &mut xs[1..] }
pub fn tail_mut_probe(n: i32) -> i32 {
    let mut row = [3, 5, 8, 13];
    tail_mut(&mut row)[0] += n % 2;
    row.iter().sum()
}
struct Reader<'a> { slice: &'a [u8], index: usize }
impl<'a> Reader<'a> {
    fn truncate(&mut self) { self.slice = &self.slice[..self.index]; }
}
''')
        report, items = self.translate(source, self.root / "port", "--verify", "--count", "8")
        self.assertEqual(report["verified_samples"], 24)
        self.assertIsNone(items["Pair_at"]["todo"])
        self.assertIsNone(items["tail"]["todo"])
        self.assertIsNone(items["byte_sum"]["todo"])
        self.assertIsNone(items["byte_at"]["todo"])
        self.assertIsNone(items["tail_mut"]["todo"])
        self.assertIsNone(items["Reader__a__truncate"]["todo"])

    def test_copy_text_struct_snapshots(self):
        source = self.root / "copy_text.rs"
        source.write_text(r'''
#[derive(Clone, Copy)]
pub struct CopyLabel<'a> { text: &'a str }
impl<'a> CopyLabel<'a> {
    fn new(text: &'a str) -> CopyLabel<'a> { CopyLabel { text } }
    pub fn read(&self) -> &'a str { self.text }
}
pub fn label_len(n: i32) -> i32 {
    CopyLabel::new("αβγδ").read().len() as i32 + n * 0
}
''')
        report, items = self.translate(source, self.root / "port", "--verify", "--count", "8")
        self.assertEqual(report["verified_samples"], 8)
        self.assertIsNone(items["CopyLabel__a__read"]["todo"])
        plain = self.root / "plain-port"
        self.translate(source, plain)
        blood = (plain / "port.blood").read_text()
        self.assertIn("pub struct CopyLabel { text: str }", blood)
        self.assertIn("text: (text).clone()", blood)

    def test_option_deref_and_defaults(self):
        source = self.root / "options.rs"
        source.write_text("""
use std::collections::{BTreeMap, HashMap, HashSet};

fn borrowed<T>(src: &Option<Vec<T>>) -> Option<&[T]> { src.as_deref() }
fn count<T>(src: &Option<Vec<T>>) -> usize { src.as_deref().unwrap_or_default().len() }
fn text(src: &Option<String>) -> Option<&str> { Option::as_deref(src) }
fn text_or_empty(src: &Option<String>) -> &str { src.as_deref().unwrap_or_default() }
fn values<T>(src: Option<Vec<T>>) -> Vec<T> { src.unwrap_or_default() }
fn inner<T>(src: Option<Option<T>>) -> Option<T> { src.unwrap_or_default() }

pub fn strings(n: u32) -> u32 {
    let owner = if n & 1 == 0 { Some(String::from("éñ")) } else { None };
    let seen = text(&owner);
    let size = text_or_empty(&owner).len();
    let tag = if seen.unwrap_or_default() == "éñ" { 1 } else { 2 };
    let mut moved = owner.unwrap_or_default();
    moved.push_str("xyz");
    size as u32 * 100 + moved.len() as u32 * 10 + tag
}

pub fn slices(n: u32) -> u32 {
    let owner: Option<Vec<u16>> = if n & 1 == 0 { Some(vec![3, 900]) } else { None };
    let part = borrowed(&owner);
    let first = match part { Some(s) => s[0], None => 0 };
    let data = owner.as_deref().unwrap_or_default();
    let last = if data.is_empty() { 7 } else { data[1] };
    let len = count(&owner);
    let mut moved = owner.unwrap_or_default();
    moved.push(11);
    first as u32 * 1000 + last as u32 * 10 + moved.len() as u32 + len as u32
}

fn names(s: &Option<Vec<String>>) -> Option<&[String]> { s.as_deref() }
pub fn words(n: u32) -> u32 {
    let mut owner = if n & 1 == 0 { Some(vec![String::from("abc"), String::from("é")]) } else { None };
    let size = match names(&owner) { Some(x) => x[1].len(), None => 9 };
    let length = owner.as_deref().unwrap_or_default().len();
    let moved = owner.take().unwrap_or_default();
    size as u32 + length as u32 * 10 + moved.len() as u32 * 100
}

fn next(calls: &mut usize) -> usize { *calls += 1; 0 }
fn choose(calls: &mut usize, n: u32) -> Option<u16> {
    *calls += 1;
    if n & 1 == 0 { Some(301) } else { None }
}
pub fn effects(n: u32) -> u32 {
    let mut calls = 0;
    let fields = [Some(String::from("é"))];
    let size = fields[next(&mut calls)].as_deref().unwrap_or_default().len();
    let got = choose(&mut calls, n).unwrap_or_default();
    let literal = Some(vec![1, 2, 3]).as_deref().unwrap_or_default().len();
    calls as u32 * 1000 + size as u32 * 10 + got as u32 + literal as u32
}
pub fn ordered(n: u32) -> u32 {
    let mut order = 0;
    let source = Some(vec![11, 900]);
    let items = ({ order += 1; Option::as_deref })({ order *= 3; &source });
    let fallback = ({ order += 1; Option::unwrap_or_default })({ order *= 2; Some(70000) });
    order + fallback + items.unwrap_or_default()[1] + (n & 3)
}

#[derive(Default)]
struct Params { scale: u16, flag: bool }
pub fn defaults(n: u32) -> u32 {
    let item = if n & 1 == 0 { Some(Params { scale: 19, flag: true }) } else { None };
    let got = item.unwrap_or_default();
    let pair = Option::<(u16, bool)>::None.unwrap_or_default();
    let array = Option::<[u32; 2]>::None.unwrap_or_default();
    let nested = Option::unwrap_or_default(Some(Some(37)));
    got.scale as u32 + got.flag as u32 + pair.0 as u32 + pair.1 as u32
        + array[0] + nested.unwrap_or_default()
}

pub fn containers(n: u32) -> u32 {
    let mut map = HashMap::new();
    map.insert(9u32, n);
    let mut set = HashSet::new();
    set.insert(9u32);
    let got = (if n & 1 == 0 { Some(map) } else { None }).unwrap_or_default();
    let seen = (if n & 2 == 0 { Some(set) } else { None }).unwrap_or_default();
    let keys = Option::<BTreeMap<u32, u32>>::None.unwrap_or_default();
    (got.len() + seen.len() * 2 + keys.len() * 4) as u32
}

fn boxed(s: &Option<Box<[u32]>>) -> Option<&[u32]> { s.as_deref() }
fn number(s: &Option<Box<u32>>) -> Option<&u32> { s.as_deref() }
fn reference(s: Option<&str>) -> usize { s.as_deref().unwrap_or_default().len() }
pub fn extras(n: u32) -> u32 {
    let vector = if n & 1 == 0 { Some(vec![7, 9].into_boxed_slice()) } else { None };
    let size = boxed(&vector).unwrap_or_default().len();
    let v = Some(Box::new(3));
    let first = match number(&v) { Some(x) => *x, None => 9 };
    size as u32 + first + reference(Some("é")) as u32
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        symbols = [
            "strings", "slices", "words", "effects", "ordered", "defaults", "containers", "extras",
        ]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 32)
        for path in port.glob("?*.blood"):
            self.assertNotIn("assert false", path.read_text())
        # Exercise the generic declarations even when the Rust caller uses a specialization.
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic option methods" {
    let xs: Option<Vec<u16>> = .Some([3, 900])
    let missing: Option<Vec<u16>> = .None
    let empty: Option<Vec<u16>> = .Some([])
    assert match borrowed(xs) { .Some(items) => items[1] == 900, .None => false }
    assert borrowed(missing).is_none()
    assert borrowed(empty).is_some()
    assert count(xs) == 2
    assert count(missing) == 0
    assert values(move xs).len() == 2
    assert values(move missing).len() == 0
    let texts: Option<Vec<str>> = .Some(["a", "b"])
    let words = values(move texts)
    assert words[1] == "b"
    let nested: Option<Option<str>> = .Some(.Some("hello"))
    let absent: Option<Option<str>> = .None
    assert inner(move nested).unwrap_or("no") == "hello"
    assert inner(move absent).is_none()
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_option_deref_and_default_reject_unproven_behavior(self):
        source = self.root / "unsafe_options.rs"
        source.write_text("""
#![feature(default_field_values)]
use std::cell::Cell;
struct Custom(String);
impl std::ops::Deref for Custom {
    type Target = str;
    fn deref(&self) -> &str { "other" }
}
impl Default for Custom { fn default() -> Self { Custom(String::from("handwritten")) } }
#[derive(Default)]
struct Nested { item: Custom }
#[derive(Default)]
struct Explicit { data: u32 = 19 }
struct Fake { data: u32 }
#[automatically_derived]
impl Default for Fake { fn default() -> Self { Fake { data: 77 } } }

fn manual(x: Option<Custom>) -> Custom { x.unwrap_or_default() }
fn nested(x: Option<Nested>) -> Nested { x.unwrap_or_default() }
fn fake(x: Option<Fake>) -> u32 { x.unwrap_or_default().data }
fn explicit(x: Option<Explicit>) -> u32 { x.unwrap_or_default().data }
fn generic_default<T: Default>(x: Option<T>) -> T { x.unwrap_or_default() }
fn manual_deref(x: &Option<Custom>) -> usize { x.as_deref().unwrap_or_default().len() }
fn manual_static(x: &Option<Custom>) -> usize { Option::as_deref(x).unwrap_or_default().len() }
fn interior(x: &Option<Vec<Cell<u32>>>) -> bool { x.as_deref().is_some() }
fn mutable(x: Option<&mut [u32]>) -> usize { x.unwrap_or_default().len() }
fn escaping(x: Option<&[u32]>) -> &[u32] { x.unwrap_or_default() }
fn store<'a>(slot: &mut Option<&'a [u32]>, x: Option<&'a [u32]>) {
    *slot = Some(x.unwrap_or_default());
}
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 10)
        self.assertIsNone(items["manual"]["todo"])
        port = self.root / "port"
        (port / "default_test.blood").write_text("""
namespace baport
test "custom Default is used only for None" {
    assert manual(move Option<Custom>.None).field0 == "handwritten"
    assert manual(move Option<Custom>.Some(Custom { field0: "given" })).field0 == "given"
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
        for name in ["nested", "fake", "explicit"]:
            self.assertIn("::default", items[name]["todo"], name)
        for name in ["generic_default", "mutable", "escaping", "store"]:
            self.assertIn("Option::unwrap_or_default", items[name]["todo"], name)
        for name in ["manual_deref", "manual_static", "interior"]:
            self.assertIn("Option::as_deref", items[name]["todo"], name)

    def test_option_snapshots_and_slice_accessors(self):
        source = self.root / "option_snapshots.rs"
        source.write_text(r'''
use std::ops::Range;
pub struct Word {
    pub start: u32,
    pub end: u32,
    pub kind: Option<u32>,
    pub bytes: Range<usize>,
}
pub struct Lexer { words: Vec<Word> }
impl Lexer {
    pub fn new() -> Lexer {
        Lexer { words: vec![
            Word { start: 0, end: 10, kind: Some(1), bytes: 0..4 },
            Word { start: 10, end: 20, kind: None, bytes: 4..8 },
        ] }
    }
    pub fn word_at(&self, ms: u32) -> Option<&Word> {
        self.words.iter().find(|w| ms >= w.start && ms < w.end)
    }
    pub fn first_word(&self) -> Option<&Word> { self.words.first() }
    pub fn last_word(&self) -> Option<&Word> { self.words.last() }
    pub fn get_word(&self, index: usize) -> Option<&Word> { self.words.get(index) }
}
pub fn probe(ms: u32) -> u32 {
    let lexer = Lexer::new();
    let a = lexer.word_at(ms).map(|w| w.start + w.end).unwrap_or(0);
    let b = lexer.first_word().map(|w| w.kind.unwrap_or(9)).unwrap_or(0);
    let c = lexer.last_word().map(|w| w.bytes.start as u32).unwrap_or(0);
    let d = lexer.get_word((ms % 3) as usize).map(|w| w.end).unwrap_or(0);
    a + b + c + d
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "32"
        )
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        for name in [
            "Lexer_word_at",
            "Lexer_first_word",
            "Lexer_last_word",
            "Lexer_get_word",
        ]:
            self.assertIsNone(items[name]["todo"])

    def test_option_snapshots_reject_interior_mutation_and_pointer_identity(self):
        source = self.root / "snapshot_rejections.rs"
        source.write_text(r'''
use std::cell::Cell;
pub struct CellWord { value: Cell<u32> }
pub struct Store { words: Vec<CellWord> }
impl Store {
    pub fn word_at(&self, index: usize) -> Option<&CellWord> { self.words.get(index) }
}
pub struct Word { start: u32 }
pub fn same_word(a: &Word, b: &Word) -> bool { std::ptr::eq(a, b) }
pub fn mutable<'a>(x: &'a mut u32) -> Option<&'a mut u32> { Some(x) }
''')
        _, items = self.translate(source, self.root / "port")
        self.assertEqual(items["Store_word_at"]["todo"], "escaping borrow")
        self.assertEqual(items["mutable"]["todo"], "escaping borrow")
        self.assertIsNotNone(items["same_word"]["todo"])

    def test_phantom_data_does_not_block_immutable_snapshots(self):
        source = self.root / "phantom_snapshot.rs"
        source.write_text(r'''
use std::marker::PhantomData;
pub struct Marker;
pub struct Image {
    data: Vec<u32>,
    phantom: PhantomData<Marker>,
}
pub enum Dynamic { Image(Image), Empty }
impl Dynamic {
    pub fn as_image(&self) -> Option<&Image> {
        match self { Dynamic::Image(image) => Some(image), Dynamic::Empty => None }
    }
}
pub fn probe(x: u32) -> u32 {
    let dynamic = Dynamic::Image(Image {
        data: vec![x, x.wrapping_add(1)],
        phantom: PhantomData,
    });
    dynamic.as_image().map(|image| image.data[0] + image.data.len() as u32).unwrap_or(0)
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "32"
        )
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["Dynamic_as_image"]["todo"])

    def test_recursive_immutable_snapshots_and_interior_mutation_cutoff(self):
        source = self.root / "recursive_snapshot.rs"
        source.write_text(r'''
use std::cell::Cell;
pub enum Value { Array(Vec<Value>), Number(u64), Empty }
impl Value {
    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self { Value::Array(array) => Some(array), _ => None }
    }
}
pub fn probe(x: u64) -> u64 {
    let value = Value::Array(vec![Value::Number(x), Value::Empty]);
    value.as_array().map(|array| array.len() as u64).unwrap_or(0)
}
pub enum Bad { Row(Vec<Bad>), Mutable(Cell<u64>) }
impl Bad {
    pub fn as_row(&self) -> Option<&Vec<Bad>> {
        match self { Bad::Row(row) => Some(row), _ => None }
    }
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "32"
        )
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["Value_as_array"]["todo"])
        self.assertEqual(items["Bad_as_row"]["todo"], "escaping borrow")

    def test_tree_map_text_key_snapshots_and_removal(self):
        source = self.root / "tree_map_text_keys.rs"
        source.write_text(r'''
use std::collections::BTreeMap;
pub fn probe(x: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("z".to_string(), x + 10);
    map.insert("a".to_string(), x);
    let found = *map.get("a").unwrap_or(&0);
    let pair = match map.get_key_value("z") { Some(pair) => pair.0.len() as u32 + *pair.1, None => 0 };
    let missing = map.contains_key("missing") as u32;
    let removed = map.remove("a").unwrap_or(0);
    let entry = match map.remove_entry("z") { Some((key, value)) => key.len() as u32 + value, None => 0 };
    let absent_entry = map.remove_entry("missing").is_none() as u32;
    let absent = map.remove("missing").is_none() as u32;
    found + pair * 10 + missing * 100 + removed * 1000 + absent * 10000 + entry * 100000 + absent_entry * 1000000 + map.len() as u32
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "32"
        )
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["probe"]["todo"])

    def test_static_slice_returns_with_elided_receiver_lifetime(self):
        source = self.root / "static_slices.rs"
        source.write_text(r'''
pub struct Item;
pub trait Catalog {
    fn labels(&self) -> &[&'static str] { &[] }
    fn titles(&self, x: u32) -> &[&'static str] {
        if x == 0 { return &[]; }
        match x % 2 { 0 => &["red"], _ => &["blue", "green"] }
    }
}
impl Catalog for Item {}
static TABLE: [u8; 2] = [5, 9];
pub fn lookup(_item: &Item) -> &[u8] { &TABLE }
pub fn bytes(flag: bool) -> &'static [u8] { if flag { b"ab" } else { &[7; 3] } }
pub fn fixed() -> &'static [&'static str] { &["fixed"] }
pub fn borrowed<'a>(xs: &'a [&'static str]) -> &'a [&'static str] { xs }
pub fn cells() -> &'static [std::cell::Cell<u8>] { &[] }
pub fn mutable_elements() -> &'static [&'static mut u32] { &[] }
pub fn measure(x: u32) -> u32 {
    let item = Item;
    let titles = item.titles(x);
    let len = if titles.is_empty() { 0 } else { titles[0].len() };
    (item.labels().len() + titles.len() * 10 + len + fixed()[0].len()) as u32
        + bytes(x % 2 == 0)[1] as u32 + lookup(&item)[(x % 2) as usize] as u32
}
''')
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges", "--count", "40")
        self.assertEqual(report["verified_symbols"], ["measure"])
        self.assertEqual(report["verified_samples"], 40)
        self.assertEqual(report["blocked"], 2)
        for name in ["cells", "mutable_elements"]:
            self.assertEqual(items[name]["todo"], "escaping borrow")
        self.assertIn("fn borrowed(xs: [str]) -> [str]", (port / "module.blood").read_text())
        (port / "static_test.blood").write_text('''namespace baport
test "static slice storage" {
    let item = Item {}
    let empty: Vec<str> = labels<Item>(item)
    assert empty.len() == 0
    assert titles<Item>(item, 0).len() == 0
    assert titles<Item>(item, 2)[0] == "red"
    let many: Vec<str> = titles<Item>(item, 1)
    assert many.len() == 2 && many[0] == "blue" && many[1] == "green"
    assert fixed()[0] == "fixed"
    assert bytes(true)[1] == 98 && bytes(false)[2] == 7
    assert lookup(item)[0] == 5
    let input: [str; 2] = ["caller", "input"]
    assert borrowed(input)[1] == "input"
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_forwarded_input_slices_and_temporary_negative(self):
        source = self.root / "forwarded_slices.rs"
        source.write_text(r'''
use std::cell::Cell;
pub fn forward_pairs<'a>(xs: &'a [(&'a str, &'a str)]) -> Option<&'a [(&'a str, &'a str)]> { Some(xs) }
pub fn echo_pairs<'a>(xs: &'a [(&'a str, &'a str)]) -> &'a [(&'a str, &'a str)] { xs }
pub fn choose_pairs<'a>(xs: &'a [(&'a str, &'a str)], empty: bool) -> Option<&'a [(&'a str, &'a str)]> { if empty { None } else { Some(xs) } }
pub fn no_pairs<'a>(_unit: ()) -> Option<&'a [(&'a str, &'a str)]> { None }
pub fn temporary_pairs() -> &'static [(&'static str, &'static str)] { &[("a", "b")] }
pub fn forward_mutable<'a>(xs: &'a [&'a mut u32]) -> Option<&'a [&'a mut u32]> { Some(xs) }
pub fn forward_cells<'a>(xs: &'a [Cell<u32>]) -> Option<&'a [Cell<u32>]> { Some(xs) }
pub fn forwarded_len(x: u32) -> u32 {
    let pairs = [("alpha", "a"), ("beta", "b")];
    match forward_pairs(&pairs) { Some(xs) => xs.len() as u32 + x % 2, None => 0 }
}
''')
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["forwarded_len"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["forward_pairs"]["todo"])
        self.assertIsNone(items["echo_pairs"]["todo"])
        self.assertIsNone(items["choose_pairs"]["todo"])
        self.assertIsNone(items["no_pairs"]["todo"])
        self.assertIsNone(items["temporary_pairs"]["todo"])
        self.assertEqual(items["forward_mutable"]["todo"], "escaping borrow")
        self.assertEqual(items["forward_cells"]["todo"], "escaping borrow")
        (port / "forward_test.blood").write_text('''namespace baport
test "forwarded slices" {
    let pairs: [(str, str); 2] = [("alpha", "a"), ("beta", "b")]
    let got = forward_pairs(pairs)
    assert got == .Some(pairs)
    assert echo_pairs(pairs) == pairs
    assert choose_pairs(pairs, false) == .Some(pairs)
    assert choose_pairs(pairs, true) == .None
    assert no_pairs(()) == .None
    let temp = temporary_pairs()
    assert temp.len() == 1 && temp[0].0 == "a" && temp[0].1 == "b"
    assert forwarded_len(0) == 2 && forwarded_len(1) == 3
}
''')
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_composite_immutable_snapshots_leave_match_bindings(self):
        source = self.root / "composite_snapshots.rs"
        source.write_text(r'''
pub enum ImageData {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

pub struct Flat<B> {
    pub samples: B,
    pub stride: u32,
}

impl ImageData {
    fn new_u8() -> ImageData { ImageData::U8(vec![3, 5, 8, 13]) }
    fn new_u16() -> ImageData { ImageData::U16(vec![300]) }
    pub fn flat_u8(&self) -> Option<Flat<&[u8]>> {
        match *self {
            ImageData::U8(ref pixels) => Some(Flat { samples: pixels.as_ref(), stride: 2 }),
            _ => None,
        }
    }
}

pub fn flat_sum(n: i32) -> i32 {
    let image = ImageData::new_u8();
    match image.flat_u8() {
        Some(flat) => (flat.samples[0] + flat.samples[1] + flat.samples[2] + flat.samples[3]) as i32 + n * 0,
        None => -1,
    }
}

pub fn wrong_variant_is_none(n: i32) -> i32 {
    let image = ImageData::new_u16();
    (image.flat_u8().is_none() as i32) + n * 0
}

pub fn literal_expect(n: i32) -> i32 { Some(7i32).expect("missing") + n * 0 }

pub fn dynamic_expect(message: &str) -> i32 { Some(7i32).expect(message) }

pub fn cell_direct(x: &core::cell::Cell<u32>) -> &core::cell::Cell<u32> { x }

pub enum MutableData {
    Bytes(Vec<u8>),
}
impl MutableData {
    pub fn mut_slice(&mut self) -> &mut [u8] { match self { MutableData::Bytes(xs) => xs.as_mut_slice() } }
}
''')
        report, items = self.translate(
            source,
            self.root / "port",
            "--verify",
            "--edges",
            "--count",
            "4",
        )
        self.assertEqual(report["verified_samples"], 12)
        self.assertCountEqual(
            report["verified_symbols"], ["flat_sum", "wrong_variant_is_none", "literal_expect"]
        )
        flat = items["ImageData_flat_u8"]
        self.assertIsNone(flat["todo"])
        self.assertEqual(items["cell_direct"]["todo"], "escaping borrow")
        self.assertEqual(items["MutableData_mut_slice"]["todo"], "mutable pattern alias")
        self.assertIsNotNone(items["dynamic_expect"]["todo"])
        blood = (self.root / "port/port.blood").read_text()
        blood += (self.root / "port/module.blood").read_text()
        self.assertIn(
            "pub fn ImageData_flat_u8(this: ImageData) -> Option<Flat<Vec<u8>>>",
            blood,
        )
        self.assertIn("samples: ((pixels)[..]).to_vec()", blood)

    def test_composite_snapshots_copy_received_references(self):
        source = self.root / "received_references.rs"
        source.write_text(r"""
pub struct W { a: Vec<i32>, t: (i32, i32) }
fn mixed(a: &W) -> (&W, i32) { (a, 1) }
fn optional(a: &W) -> Option<(&W, i32)> { Some((a, 2)) }
fn chosen<'a>(a: &'a W, b: &'a W, f: bool) -> (&'a W, &'a W) { let c = if f { a } else { b }; (c, b) }
fn twice(a: &W) -> (&W, &W) { (a, a) }
fn make(x: i32) -> W { W { a: vec![x, 2], t: (x, 1) } }
fn mix(w: &W) -> i32 { w.a[0] ^ w.t.1 }
pub fn run_mixed(x: i32) -> i32 { let w = make(x); mix(mixed(&w).0) }
pub fn run_optional(x: i32) -> i32 { let w = make(x); match optional(&w) { Some((q, n)) => mix(q) ^ n, None => 0 } }
pub fn run_chosen(x: i32) -> i32 { let w = make(x); let v = make(9); let p = chosen(&w, &v, x > 0); mix(p.0) ^ mix(p.1) }
pub fn run_twice(x: i32) -> i32 { let w = make(x); let p = twice(&w); mix(p.0) ^ p.1.t.0 }
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges", "--count", "20")
        self.assertEqual([name for name, item in items.items() if item["todo"]], [])
        self.assertEqual(report["verified_samples"], 80)

    def test_generic_snapshot_consumers(self):
        source = self.root / "generic_snapshot_consumers.rs"
        source.write_text(r'''
use core::cell::Cell;
pub struct Flat<B> { pub b: B, pub n: u32 }
pub struct Mix<'a, B> { pub b: B, pub extra: &'a [i32] }
fn make<'a>(xs: &'a [i32]) -> Flat<&'a [i32]> { Flat { b: xs, n: 1 } }
fn makev<'a>(v: &'a Vec<i32>) -> Flat<&'a [i32]> { Flat { b: v, n: 1 } }
fn maker<'a>(xs: &'a &'a [i32]) -> Flat<&'a &'a [i32]> { Flat { b: xs, n: 1 } }
fn mix_use<'a>(xs: &'a [i32], ys: &'a [i32]) -> Mix<'a, &'a [i32]> { Mix { b: xs, extra: ys } }
fn ident<'a>(f: Flat<&'a [i32]>) -> Flat<&'a [i32]> { f }
fn rewrap(f: Flat<&[i32]>) -> Flat<&[i32]> { Flat { b: f.b, n: 2 } }
fn use_f(f: Flat<&[i32]>) -> usize { f.b.len() }
fn use_static(f: Flat<&'static [i32]>) -> usize { f.b.len() }
fn use_r(f: &Flat<&[i32]>) -> usize { f.b.len() }
fn slice_use(f: Flat<&[i32]>) -> i32 { f.b[1] }
fn local_use(xs: &[i32]) -> usize { let f: Flat<&[i32]> = Flat { b: xs, n: 1 }; f.b.len() }
fn use_mut(f: Flat<&mut [i32]>) -> usize { f.b.len() }
fn use_cell(f: Flat<&Cell<u32>>) -> u32 { f.b.get() }
fn use_nested(f: Flat<(&[i32], u32)>) -> usize { f.b.0.len() }
pub fn run_f(n: i32) -> i32 { use_f(make(&[n, 2, 3])) as i32 ^ (n * 0) }
pub fn run_r(n: i32) -> i32 { use_r(&make(&[n, 4, 5])) as i32 ^ (n * 0) }
pub fn run_slice(n: i32) -> i32 { slice_use(make(&[n, 6, 7])) ^ (n * 0) }
pub fn run_local(n: i32) -> i32 { local_use(&[n, 8, 9]) as i32 ^ (n * 0) }
pub fn run_identity(n: i32) -> i32 { ident(make(&[n, 10, 11])).b[1] ^ (n * 0) }
pub fn run_vector(n: i32) -> i32 { let v = vec![n, 12, 13]; makev(&v).b[1] ^ (n * 0) }
pub fn run_mixed(n: i32) -> i32 { mix_use(&[n, 14], &[15, 16]).extra[1] ^ (n * 0) }
pub fn run_static(n: i32) -> i32 { use_static(Flat { b: &[1, 2], n: 1 }) as i32 ^ (n * 0) }
pub fn run_reborrow(n: i32) -> i32 { let xs = [n, 17, 18]; let sl: &[i32] = &xs; maker(&sl).b[1] ^ (n * 0) }
pub fn run_rewrap(n: i32) -> i32 { rewrap(make(&[n, 19, 20])).b[1] ^ (n * 0) }
''')
        report, items = self.translate(
            source,
            self.root / "port",
            "--verify",
            "--edges",
            "--count",
            "4",
        )
        self.assertEqual(report["verified_samples"], 40)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "run_f",
                "run_r",
                "run_slice",
                "run_local",
                "run_identity",
                "run_vector",
                "run_mixed",
                "run_static",
                "run_reborrow",
                "run_rewrap",
            ],
        )
        for name in [
            "make",
            "makev",
            "maker",
            "mix_use",
            "ident",
            "rewrap",
            "use_f",
            "use_static",
            "use_r",
            "slice_use",
            "local_use",
        ]:
            self.assertIsNone(items[name]["todo"])
        self.assertEqual(items["use_mut"]["todo"], "borrowed generic argument &mut [i32]")
        self.assertEqual(
            items["use_cell"]["todo"],
            "borrowed generic argument &std::cell::Cell<u32>",
        )
        self.assertEqual(
            items["use_nested"]["todo"],
            "borrowed generic argument (&[i32], u32)",
        )
        blood = (self.root / "port/port.blood").read_text()
        blood += (self.root / "port/module.blood").read_text()
        self.assertIn("priv fn use_f(move f: Flat<Vec<i32>>) -> u64", blood)
        self.assertIn("priv fn use_r(f: Flat<Vec<i32>>) -> u64", blood)
        self.assertIn("b: ((xs)[..]).to_vec()", blood)
        self.assertIn("b: ((v)[..]).to_vec()", blood)
        self.assertIn("b: ((xs)[..]).to_vec()", blood)
        self.assertIn("extra: (ys).clone()", blood)
        self.assertIn("b: ((f.b)[..]).to_vec()", blood)


    def test_direct_error_snapshot_clone(self):
        source = self.root / "direct_error_snapshot.rs"
        source.write_text(r'''
pub struct SnapError;

pub fn direct_err_snapshot(seed: u64) -> Result<&'static str, SnapError> {
    if seed % 2 == 0 {
        return Err(SnapError);
    }
    Ok(if seed % 3 == 0 { "abc" } else { "abcdef" })
}

pub fn direct_err_probe(seed: u64) -> u64 {
    match direct_err_snapshot(seed) {
        Ok(values) => values.len() as u64,
        Err(_) => 900,
    }
}
''')
        report, items = self.translate(
            source, self.root / "verify-port", "--verify", "--count", "16"
        )
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["direct_err_probe"])
        self.assertEqual(report["verified_samples"], 16)
        self.assertIsNone(items["direct_err_snapshot"]["todo"])
        port = self.root / "port"
        self.translate(source, port)
        blood = (port / "port.blood").read_text()
        self.assertIn(").clone()", blood)

    def test_plain_struct_reference_snapshots(self):
        source = self.root / "plain_struct_reference_snapshots.rs"
        source.write_text(r'''
use core::cell::Cell;
pub struct W { pub x: Vec<i32> }
pub struct Q<'a> { pub w: &'a W }
pub struct QM<'a> { pub w: &'a mut W }
pub struct QC<'a> { pub w: &'a Cell<u32> }
#[derive(Copy, Clone)]
pub struct CopyQ<'a> { pub w: &'a W }
fn makeq<'a>(w: &'a W) -> Q<'a> { Q { w } }
fn idq<'a>(q: Q<'a>) -> Q<'a> { q }
fn useq(q: Q<'_>) -> i32 { q.w.x[0] }
fn useqr(q: &Q<'_>) -> i32 { q.w.x[0] }
fn localq(w: &W) -> i32 { let q: Q<'_> = Q { w }; q.w.x[0] }
fn mutq<'a>(w: &'a mut W) -> QM<'a> { QM { w } }
fn cellq<'a>(w: &'a Cell<u32>) -> QC<'a> { QC { w } }
fn copyq<'a>(w: &'a W) -> CopyQ<'a> { CopyQ { w } }
pub fn run_q(n: i32) -> i32 { let w = W { x: vec![n, 2] }; useq(idq(makeq(&w))) ^ useqr(&makeq(&w)) ^ localq(&w) }
pub fn read_copy(n: i32) -> i32 {
    let w = W { x: vec![n, 2] };
    let q = copyq(&w);
    let other = q;
    if other.w.x[1] == 2 { q.w.x[0] } else { 0 }
}
''')
        report, items = self.translate(
            source,
            self.root / "port",
            "--verify",
            "--edges",
            "--count",
            "4",
        )
        self.assertEqual(report["verified_samples"], 8)
        self.assertEqual(report["verified_symbols"], ["run_q", "read_copy"])
        for name in ["makeq", "idq", "useq", "useqr", "localq", "copyq", "read_copy"]:
            self.assertIsNone(items[name]["todo"])
        self.assertEqual(items["mutq"]["todo"], "loan wrapper return")
        self.assertEqual(items["cellq"]["todo"], "unsupported item QC")
        blood = (self.root / "port/port.blood").read_text()
        blood += (self.root / "port/module.blood").read_text()
        self.assertIn("pub struct Q { w: W }", blood)
        self.assertIn("pub struct CopyQView { w: W }", blood)
        self.assertIn("w: (w).clone()", blood)
