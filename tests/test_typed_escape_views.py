import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EscapeViews(unittest.TestCase):
    def translate(self, source, *flags, native=None):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "views.rs"
        path.write_text(source)
        out = path.parent / "port"
        subprocess.run([*CLI, path, out, *flags], check=True, stdout=subprocess.PIPE)
        subprocess.run(["blood", "check"], cwd=out, check=True)
        if native:
            (out / "views_test.blood").write_text(native)
            subprocess.run(["blood", "test"], cwd=out, check=True)
        return json.loads((out / "translation.json").read_text())

    def differential(self, source, native=None):
        report = self.translate(source, "--verify", "--edges", "--count", "64", native=native)
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertIn("probe", report["verified_symbols"])
        self.assertGreaterEqual(report["verified_samples"], 64)

    def test_conditional_text(self):
        self.differential(r"""
fn sound(lit: bool, running: Option<&str>) -> Option<&str> {
    lit.then(|| running.unwrap_or("FireplaceRunning"))
}
fn prefix(name: &str, end: usize, index: i32) -> Option<(&str, i32)> {
    (index != -1).then(|| (&name[..end], index))
}
pub fn probe(x: u32) -> u32 {
    let keep = x % 2 == 0;
    let sound_name = if x % 3 == 0 { None } else { Some("é!") };
    let selected = sound(keep, sound_name).unwrap_or("");
    let end = if keep { 2 } else { 100 };
    let n = match prefix("é_7", end, if keep { 7 } else { -1 }) {
        Some((s, i)) if s == "é" => i as u32,
        _ => 0,
    };
    let mut hits = 0u32;
    let lazy = keep.then(|| { hits += 1; &"hello"[1..] });
    let eager = keep.then_some({ hits += 10; ("hi", 5u32) });
    selected.len() as u32 + n * 100 + hits * 1000
        + lazy.unwrap_or("").len() as u32 + if eager.is_some() { 1 } else { 0 }
}
""")

    def test_conditional_owned_string(self):
        self.differential(r"""
fn prefix(keep: bool, s: &str, end: usize, hits: &mut u32) -> Option<String> {
    keep.then(|| {
        *hits += 1;
        s[..end].to_string()
    })
}
pub fn probe(x: u32) -> u32 {
    let keep = x % 2 == 0;
    let mut hits = 0;
    let end = if keep { 2 } else { 1 };
    let text = prefix(keep, "éABC", end, &mut hits);
    match text {
        Some(t) if t == "é" => hits * 10 + 1,
        None => hits,
        _ => 99,
    }
}
""")

    def test_conditional_aliases(self):
        report = self.translate(r"""
use std::cell::Cell;
pub fn cell(s: &Cell<u16>, b: bool) -> Option<&Cell<u16>> { b.then(|| s) }
pub fn cells(s: &[Cell<u16>], b: bool) -> Option<&[Cell<u16>]> { b.then_some(s) }
pub fn view(s: &[u16], b: bool) -> bool { b.then(|| s).is_some() }
""")
        self.assertEqual(report["blocked"], 3)
        self.assertEqual({f["todo"] for f in report["functions"]}, {"escaping borrow", "then payload"})

    def test_unwrap_shared_text(self):
        self.differential(r"""
struct Model { shader: Option<String> }
fn blank(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|s| s.trim().is_empty())
}
impl Model {
    fn shader_name(&self) -> &str {
        if blank(&self.shader) { "basicEffect" } else { self.shader.as_deref().unwrap() }
    }
}
fn twice(name: Option<&str>) -> usize {
    let text = name.expect("name");
    text.len() + name.unwrap().len()
}
pub fn probe(x: u32) -> u32 {
    let shader = match x % 3 {
        0 => Some(String::from("écran")),
        1 => Some(String::from("  ")),
        _ => None,
    };
    let model = Model { shader };
    let name = model.shader_name();
    twice(Some(name)) as u32 + if name == "écran" { 100 } else { 0 }
}
""")

    def test_unwrap_unproven_text(self):
        report = self.translate(r"""
pub fn computed(name: Option<&str>) -> &str {
    name.expect({ assert!(name.is_some()); "name" })
}
pub fn mutable(name: Option<&mut str>) -> &mut str { name.unwrap() }
""")
        self.assertEqual(report["blocked"], 2)

    def test_find_map_text(self):
        self.differential(r"""
struct Entry { key: String, value: String }
impl Entry {
    fn lookup(&self, key: &str) -> Option<&str> {
        (self.key == key).then_some(self.value.as_str())
    }
}
fn first<'a>(entries: &'a [Entry], key: &str) -> Option<&'a str> {
    entries.iter().find_map(|entry| entry.lookup(key))
}
fn trimmed(entries: &[Entry]) -> Option<&str> {
    entries.iter().find_map(|entry| {
        let text = entry.value.trim();
        (!text.is_empty()).then_some(text)
    })
}
pub fn probe(x: u32) -> u32 {
    let entries = vec![
        Entry { key: String::from("a"), value: String::from(" ") },
        Entry { key: String::from("b"), value: String::from(" é ") },
        Entry { key: String::from("b"), value: String::from("late") },
    ];
    let key = match x % 3 { 0 => "a", 1 => "b", _ => "c" };
    let name = first(&entries, key).unwrap_or("missing");
    let mut calls = 0u32;
    let part = entries.iter().find_map(|entry| {
        calls += 1;
        entry.lookup(key)
    });
    name.len() as u32 + calls * 100 + part.unwrap_or("").len() as u32 * 1000
        + if trimmed(&entries) == Some("é") { 50000 } else { 0 }
}
""")

    def test_find_map_unproven_views(self):
        report = self.translate(r"""
pub fn pieces(rows: &[Vec<u8>]) -> Option<&[u8]> {
    rows.iter().find_map(|row| Some(row.as_slice()))
}
pub fn cells(values: &[std::cell::Cell<u32>]) -> Option<&std::cell::Cell<u32>> {
    values.iter().find_map(|item| Some(item))
}
pub fn unordered(values: &std::collections::HashSet<String>) -> Option<&str> {
    values.iter().find_map(|item| Some(item.as_str()))
}
""")
        self.assertEqual(report["blocked"], 3)

    def test_checked_slice_ranges(self):
        self.differential(r"""
pub fn tail<T: Copy>(s: &[T], at: usize) -> Option<&[T]> { s.get(at..) }
fn take(s: &[u8], lo: usize, hi: usize) -> Result<&[u8], u32> {
    let part = s.get(lo..hi).ok_or(9u32)?;
    Ok(part)
}
fn word(s: &[u8], at: usize) -> Result<u16, u32> {
    s.get(at..at + 2).map(|p| u16::from_le_bytes([p[0], p[1]])).ok_or(20)
}
fn score(x: Option<&[u8]>) -> u64 {
    match x {
        None => 0,
        Some(s) if s.is_empty() => 1,
        Some(s) => s.len() as u64 * 10 + s[0] as u64,
    }
}
pub fn probe(x: u32) -> u64 {
    let a = [2u8, 4, 6, 8];
    let lo = x as usize % 6;
    let hi = if x == 0 { usize::MAX } else { x as usize / 6 % 6 };
    let mut seq = 0u64;
    let range = a.get({ seq = seq * 10 + 1; lo }..{ seq = seq * 10 + 2; hi });
    let n = match take(&a, lo, hi) { Ok(s) => s.len() as u64, Err(e) => e as u64 };
    let w = match word(&a, lo) { Ok(w) => w as u64, Err(e) => e as u64 };
    score(range) + 100 * score(a.get(lo..=hi)) + 10000 * score(tail(&a, lo))
        + 1000000 * score(a.get(..hi)) + 100000000 * score(a.get(..=hi))
        + 10000000000 * n + 100000000000 * w + 1000000000000000 * seq
        + score(a.get(..))
}
""", r"""namespace baport
test "generic tail" {
    let a: [u8; 3] = [7, 8, 9]
    let n = match tail<u8>(a, 1) { .Some(xs) => xs[0], .None => 0u8 }
    assert n == 8
}
""")

    def test_reject_untracked_ranges(self):
        report = self.translate(r"""
pub fn cells(a: &[std::cell::Cell<u8>]) -> bool { a.get(1..2).is_some() }
""")
        self.assertEqual(report["blocked"], 1)
        self.differential(r"""
pub fn stored(a: &[u8], r: std::ops::RangeInclusive<usize>) -> Option<&[u8]> {
    a.get(r)
}
pub fn probe(x: u32) -> u32 {
    let data = [3u8, 5, 7, 11];
    let start = (x % 6) as usize;
    let end = ((x / 6) % 6) as usize;
    match stored(&data, start..=end) {
        Some(slice) if !slice.is_empty() => slice.len() as u32 * 100 + slice[0] as u32,
        Some(_) => 1,
        None => 0,
    }
}
""")

    def test_stored_slice_bounds(self):
        self.differential(r"""
use std::ops::Range;
struct Sample { chunks: Vec<(u8, Range<usize>)> }
impl Sample {
    fn chunk<'a>(&self, data: &'a [u8], kind: u8) -> Option<&'a [u8]> {
        self.chunks.iter().find(|(t, _)| *t == kind).map(|(_, r)| &data[r.clone()])
    }
}
fn slice(data: &[u8], range: Range<usize>) -> &[u8] { &data[range] }
pub fn probe(x: u32) -> u64 {
    let sample = Sample { chunks: vec![(0, 1..3), (1, 4..4), (0, 0..5)] };
    let data = [1u8, 3, 5, 7];
    let n = match sample.chunk(&data, (x % 3) as u8) {
        Some(s) if !s.is_empty() => s[0] + s[1],
        Some(_) => 10,
        None => 20,
    };
    let range = (x % 4) as usize..4;
    let mut calls = 0u64;
    let source = slice(&data, 0..4);
    let result = &({ calls = calls * 10 + 1; source })[{ calls = calls * 10 + 2; range }];
    n as u64 + result[0] as u64 * 100 + calls * 10000
}
""")

    def test_stored_bounds_require_shared_slice(self):
        report = self.translate(r"""
pub fn partial(data: &[u8], r: std::ops::RangeFrom<usize>) -> &[u8] { &data[r] }
pub fn cell(data: &[std::cell::Cell<u8>], r: std::ops::Range<usize>) -> bool {
    data[r].is_empty()
}
""")
        self.assertEqual(report["blocked"], 2)

    def test_fail_channel_text_snapshots(self):
        self.differential(r"""
fn parts(token: &str) -> Result<Vec<&str>, u32> {
    if token.is_empty() { return Err(42); }
    let mut out = Vec::new();
    out.push(&token[..2]);
    out.push(&token[2..]);
    Ok(out)
}
fn forward(token: &str) -> Result<Vec<&str>, u32> {
    let result = parts(token)?;
    Ok(result)
}
fn head(token: &str) -> Result<(&str, usize), u32> {
    if token.is_empty() { Err(3) } else { Ok((&token[..2], token.len())) }
}
pub fn probe(x: u32) -> u64 {
    let s = match x % 3 { 0 => "", 1 => "é", _ => "abé🦀" };
    let a = match forward(s) {
        Ok(v) => v[1].len() + if v[0] == "é" { 20 } else { 40 },
        Err(e) => e as usize,
    };
    let b = match head(s) {
        Ok((prefix, n)) => if prefix == "ab" { n } else { n + 10 },
        Err(e) => e as usize,
    };
    (a * 100 + b) as u64
}
""")

    def test_fail_channel_rejects_aliased_data(self):
        report = self.translate(r"""
use std::cell::Cell;
pub fn cells(a: &Cell<u32>) -> Result<Vec<&Cell<u32>>, u32> { Ok(vec![a]) }
pub fn mixed<'a>(s: &'a str, c: &'a Cell<u32>) -> Result<(&'a str, &'a Cell<u32>), u32> {
    Ok((s, c))
}
""")
        self.assertEqual(report["blocked"], 2)
        self.assertEqual({f["todo"] for f in report["functions"]}, {"escaping borrow"})

    def test_aggregate_with_text_function_pointer(self):
        self.differential(r"""
struct Table<V> {
    buckets: Vec<Vec<usize>>,
    entries: Vec<Option<(i32, String, V)>>,
    hash: fn(&str) -> i32,
}
struct Store { values: Table<i32> }
impl Store {
    fn values(&self) -> &Table<i32> { &self.values }
}
fn count(s: &str) -> i32 { s.len() as i32 }
fn negative(s: &str) -> i32 { -count(s) }
fn make(x: i32, hash: fn(&str) -> i32) -> Store {
    Store { values: Table {
        buckets: vec![vec![0]], entries: vec![Some((0, "é".to_string(), x))], hash,
    } }
}
pub fn probe(x: u32) -> i32 {
    let store = if x % 2 == 0 { make(1, count) } else { make(2, negative) };
    let table = store.values();
    let text = "é".to_string();
    let h = (table.hash)(&text);
    h + table.entries.len() as i32 + store.values().buckets.len() as i32
}
""")

    def test_reject_borrowed_callback_results_and_interior_mutation(self):
        report = self.translate(r"""
pub struct WithView { f: fn(&str) -> &str }
pub struct WithCell { f: fn(&str) -> i32, state: std::cell::Cell<u32> }
pub fn view(x: &WithView) -> &WithView { x }
pub fn state(x: &WithCell) -> &WithCell { x }
""")
        self.assertEqual(report["blocked"], 2)
        self.assertEqual({f["todo"] for f in report["functions"]}, {"escaping borrow"})

    def test_indexed_vector_views(self):
        self.differential(r"""
struct Node { contacts: Vec<usize> }
struct Graph { nodes: Vec<Node> }
impl Graph {
    fn contacts(&self, i: usize) -> Option<&[usize]> {
        self.nodes.get(i).map(|n| n.contacts.as_slice())
    }
}
fn row(rows: &[Vec<u8>], i: usize) -> Option<&[u8]> {
    rows.get(i).map(Vec::as_slice)
}
pub fn probe(x: u32) -> u64 {
    let graph = Graph { nodes: vec![Node { contacts: vec![8, 7] }, Node { contacts: vec![] }] };
    let i = x as usize % 3;
    let n = match graph.contacts(i) {
        Some(s) if !s.is_empty() => s[1] as u64,
        Some(_) => 10,
        None => 20,
    };
    let rows = vec![vec![1u8], vec![2, 3]];
    let size = match row(&rows, i) { Some(s) => s.len(), None => 0 };
    n + size as u64 * 1000
}
""")

    def test_indexed_views_reject_unproven_owner(self):
        report = self.translate(r"""
pub fn capture<'a>(a: &'a [Vec<u8>], b: &'a Vec<u8>) -> Option<&'a [u8]> {
    a.get(0).map(|_| b.as_slice())
}
pub fn effects(a: &[Vec<u8>]) -> Option<&[u8]> {
    a.get(0).map(|v| { assert!(!v.is_empty()); v.as_slice() })
}
""")
        self.assertEqual(report["blocked"], 2)
