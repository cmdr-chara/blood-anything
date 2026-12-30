import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


class VecEditTest(unittest.TestCase):
    def translate(self, source, *symbols):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        rust = Path(tmp.name) / "edits.rs"
        rust.write_text(source)
        port = rust.parent / "port"
        flags = ["--verify", "--edges", "--count", "40"] if symbols else []
        subprocess.run([*CLI, rust, port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        report = json.loads((port / "translation.json").read_text())
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 40 * len(symbols))
        if symbols:
            self.assertEqual(report["blocked"], 0)
        return port, {f["rust"]: f["todo"] for f in report["functions"]}

    def test_field_and_index_order(self):
        port, _ = self.translate("""
pub struct Row { pub data: Vec<u32> }
pub fn edit(row: &mut Row, i: usize) -> u32 {
    let value = row.data.remove(i);
    row.data.insert(0, value);
    value
}
pub fn fields(seed: u32) -> u32 {
    let mut row = Row { data: vec![1, 2, 3] };
    let old = edit(&mut row, (seed % 3) as usize);
    row.data.insert(row.data.len(), row.data[1]);
    old * 10000 + row.data[0] * 1000 + row.data[1] * 100
        + row.data[2] * 10 + row.data[3]
}
pub fn indexed(seed: u32) -> u32 {
    let mut rows = vec![Row { data: vec![1, 2] }, Row { data: vec![3, 4] }];
    let mut order = 0u32;
    let mut which = (seed % 2) as usize;
    rows[{ order += 1; which }].data.insert(
        { order *= 3; which = 1 - which; 1 },
        { order += 2; order }
    );
    let old = rows[{ order *= 2; which }].data.remove({ order += 1; 0 });
    order * 10000 + old * 1000 + rows[0].data[0] * 100
        + rows[1].data[0] * 10 + rows[1 - which].data[1]
}
pub fn insert_at(row: &mut Row, at: usize) { row.data.insert(at, 7); }
""", "fields", "indexed")
        (port / "bounds.blood").write_text("""namespace baport
test "append at length" {
    let row = Row { data: [1, 2] }
    insert_at(mut row, 2)
    assert edit(mut row, 2) == 7 && row.data[0] == 7
}
test "remove at length" {
    let row = Row { data: [1, 2] }
    let ignored = edit(mut row, 2)
}
test "insert past length" {
    let row = Row { data: [1, 2] }
    insert_at(mut row, 3)
}
""")
        self.check_bounds(port)

    def check_bounds(self, port):
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=2", output, output)
        self.assertIn("assertion_failed", output, output)

    def test_owned_elements(self):
        port, _ = self.translate("""
pub struct Entry { pub tag: String, pub values: Vec<u32> }
pub struct Store { pub entries: Vec<Entry> }
pub fn take_text(v: &mut Vec<String>, n: usize) -> String { v.remove(n) }
pub fn put_text(v: &mut Vec<String>, n: usize, s: String) { v.insert(n, s); }
pub fn transfer(a: &mut Store, b: &mut Store, n: usize) {
    let mut owned = a.entries.remove(n);
    owned.values.push(8);
    b.entries.insert(b.entries.len(), owned);
}
pub fn owned(seed: u32) -> u32 {
    let mut a = Store { entries: vec![
        Entry { tag: "ab".to_string(), values: vec![3] },
        Entry { tag: "xyz".to_string(), values: vec![5] }] };
    let mut b = Store { entries: Vec::new() };
    transfer(&mut a, &mut b, (seed % 2) as usize);
    let mut strings = vec!["alpha".to_string(), "beta".to_string()];
    let mut text = take_text(&mut strings, (seed % 2) as usize);
    text.push('x');
    put_text(&mut strings, 1, text);
    a.entries[0].values[0] * 100000 + b.entries[0].values[0] * 10000
        + b.entries[0].values[1] * 1000 + b.entries[0].tag.len() as u32 * 100
        + strings[0].len() as u32 * 10 + strings[1].len() as u32
}
""", "owned")
        (port / "owned.blood").write_text("""namespace baport
test "removed text moves back into a different position" {
    let names: Vec<str> = ["one", "two", "three"]
    let name = take_text(mut names, 1)
    put_text(mut names, 0, name)
    assert names.len() == 3
    assert names[0] == "two" && names[1] == "one" && names[2] == "three"
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_append_fields(self):
        self.translate("""
pub struct Packet { pub text: String, pub data: Vec<u32> }
pub struct Batch { pub pending: Vec<Packet>, pub ready: Vec<Packet> }
pub fn transfer(b: &mut Batch) {
    b.ready.append(&mut b.pending);
}
pub fn grouped(n: u32) -> u32 {
    let mut b = Batch {
        pending: vec![Packet { text: "xyz".to_string(), data: vec![n] },
            Packet { text: "a".to_string(), data: vec![3] }],
        ready: vec![Packet { text: "tu".to_string(), data: vec![7] }],
    };
    transfer(&mut b);
    transfer(&mut b);
    b.pending.push(Packet { text: "new".to_string(), data: vec![9] });
    let mut hash = b.pending.len() as u32;
    for p in &b.ready {
        hash = hash.wrapping_mul(31).wrapping_add(p.data[0]);
        hash = hash.wrapping_add(p.text.len() as u32);
    }
    hash
}
pub fn append_rows(n: u32) -> u32 {
    let mut from = vec![vec![1u32], vec![2,3]];
    let mut to = vec![vec![4u32], vec![5]];
    let mut order = 0u32;
    let i = (n % 2) as usize;
    to[{ order += 2; i }].append(&mut from[{ order *= 3; 1 - i }]);
    let mut out = Vec::new();
    out.append(&mut to[i]);
    order * 10000 + from[1-i].len() as u32 * 1000 + to[i].len() as u32 * 100
        + out[0] * 10 + out[1]
}
pub struct Queue { pub items: Vec<u32> }
pub fn collect_items(q: &mut Queue) -> Vec<u32> {
    let mut out = vec![5];
    out.append(&mut q.items);
    out
}
pub fn collected(n: u32) -> u32 {
    let mut q = Queue { items: vec![n, 8] };
    let out = collect_items(&mut q);
    (q.items.len() as u32).wrapping_mul(10).wrapping_add(out[1])
}
""", "grouped", "append_rows", "collected")

    def test_swap_remove(self):
        port, _ = self.translate("""
pub struct Bag { pub items: Vec<String> }
pub fn take_at<T>(list: &mut Vec<T>, k: usize) -> T { Vec::swap_remove(list, k) }
pub fn swapped(seed: u32) -> u32 {
    let mut bags = vec![Bag { items: vec!["ab".to_string(), "c".to_string(), "def".to_string()] }];
    let mut order = 0u32;
    let mut removed = Vec::swap_remove(&mut bags[{ order += 1; 0 }].items,
        { order *= 2; (seed % 3) as usize });
    removed.push('!');
    let next = take_at(&mut bags[0].items, 0);
    let last = vec![removed, next].swap_remove({ order += 3; (seed % 2) as usize });
    order * 100 + last.len() as u32 * 10 + bags[0].items[0].len() as u32
}
""", "swapped")
        (port / "swap.blood").write_text("""namespace baport
test "move last into hole" {
    let v: Vec<str> = ["red", "green", "blue"]
    let old = take_at<str>(mut v, 0)
    assert old == "red" && v.len() == 2 && v[0] == "blue"
}
test "empty" {
    let v: Vec<str> = []
    let ignored = take_at<str>(mut v, 0)
}
test "at length" {
    let v: Vec<str> = ["red"]
    let ignored = take_at<str>(mut v, 1)
}
""")
        self.check_bounds(port)

    def test_truncate(self):
        port, _ = self.translate("""
pub struct Row { pub names: Vec<String> }
pub fn cut<T>(v: &mut Vec<T>, n: usize) { Vec::truncate(v, n); }
pub fn truncated(seed: u32) -> u32 {
    let mut rows = vec![Row { names: vec!["ab".to_string(), "c".to_string(), "def".to_string()] }];
    let mut order = 0u32;
    Vec::truncate(&mut rows[{ order += 2; 0 }].names, {
        order *= 3;
        (seed % 5) as usize
    });
    vec![{ order += 1; "x".to_string() }].truncate({ order *= 2; 0 });
    cut(&mut rows[0].names, usize::MAX);
    let mut score = order;
    for name in &rows[0].names { score = score * 10 + name.len() as u32; }
    score
}
""", "truncated")
        (port / "truncate.blood").write_text("""namespace baport
test "a larger length never grows the vector" {
    let v: Vec<str> = ["alpha", "beta"]
    cut<str>(mut v, 3)
    assert v.len() == 2 && v[1] == "beta"
    cut<str>(mut v, 0)
    cut<str>(mut v, 1)
    assert v.is_empty()
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_split_off(self):
        port, _ = self.translate("""
pub struct CellData { pub bytes: Vec<u32> }
pub struct Page { pub cells: Vec<CellData> }
pub fn split<T>(v: &mut Vec<T>, n: usize) -> Vec<T> { Vec::split_off(v, n) }
pub fn pages(seed: u32) -> u32 {
    let mut pages = vec![Page { cells: vec![
        CellData { bytes: vec![3] }, CellData { bytes: vec![4] },
        CellData { bytes: vec![5] }, CellData { bytes: vec![6] }] }];
    let mut order = 0u32;
    let mut tail = pages[{ order += 2; 0 }].cells.split_off({
        order *= 3;
        (seed % 5) as usize
    });
    let mut score = order * 10 + pages[0].cells.len() as u32;
    for p in &pages[0].cells { score = score * 10 + p.bytes[0]; }
    score = score * 10 + tail.len() as u32;
    for p in &tail { score = score * 10 + p.bytes[0]; }
    tail.push(CellData { bytes: vec![9] });
    score * 10 + tail.len() as u32
}
pub fn halves(n: u32) -> u32 {
    let mut values = vec![n, 2, 3, 4, 5];
    let mut rest = values.split_off(values.len() / 2);
    let last = split(&mut rest, 1);
    values[0].wrapping_add(rest[0] * 100 + last[0] * 10 + last[1])
}
""", "pages", "halves")
        (port / "split.blood").write_text("""namespace baport
test "move text without reversing the tail" {
    let v: Vec<str> = ["a", "b", "c"]
    let tail = split<str>(mut v, 1)
    assert v.len() == 1 && v[0] == "a"
    assert tail.len() == 2 && tail[0] == "b" && tail[1] == "c"
    let empty = split<str>(mut v, 1)
    assert empty.is_empty() && v.len() == 1
}
test "past the end" {
    let v: Vec<str> = ["a"]
    let ignored = split<str>(mut v, 2)
}
test "empty vector past the end" {
    let v: Vec<str> = []
    let ignored = split<str>(mut v, 1)
}
""")
        self.check_bounds(port)

    def test_recursive_split_and_indexed_reborrow(self):
        port, todos = self.translate("""
struct Page<A> { data: Vec<A>, links: Vec<Page<A>> }
fn build<A>(data: Vec<A>, links: Vec<Page<A>>) -> Page<A> {
    Page { data, links }
}
fn empty<A>(n: usize) -> Page<A> {
    build(Vec::new(), Vec::with_capacity(n))
}
fn take<A>(mut p: Page<A>) -> Vec<Page<A>> { p.links.split_off(0) }
fn promote<A: Copy>(p: &mut Page<A>, pos: usize, mid: usize, stop: bool) {
    let row = &mut p.links[{ p.data.push(p.data[0]); pos }];
    let pivot = row.data[mid];
    let rest = match row.data.split_off(mid).split_first() {
        Some((_, tail)) => tail.to_vec(),
        None => Vec::new(),
    };
    if stop { return; }
    let suffix = row.links.split_off(mid + 1);
    p.data.insert(pos, pivot);
    p.links.insert(pos + 1, build(rest, suffix));
}
pub fn observe(x: u32) -> u32 {
    let row = build(vec![1, x, 3], vec![empty(0), empty(0), empty(0)]);
    let mut p = build(vec![9], vec![row]);
    promote(&mut p, 0, 1, false);
    let result = p.data[0] + p.data[1] + p.data[2];
    let rows = take(p);
    result + rows[1].data[0]
}
fn alias<A>(p: &mut Page<A>, i: usize) -> &mut Page<A> { &mut p.links[i] }
fn inspect<A>(p: &Page<A>) -> usize { p.data.len() }
fn overlap<A>(p: &mut Page<A>, i: usize) -> usize { p.links[i].data.len() + inspect(p) }
fn read<A>(p: &Page<A>, i: usize) -> usize { p.links[i].data.len() }
fn destruct<A>(p: Page<A>) -> usize { let Page { links, .. } = p; links.len() }
pub struct Exposed<A> { data: Vec<A>, links: Vec<Exposed<A>> }
pub fn exposed<A>(n: usize) -> Vec<Exposed<A>> { Vec::with_capacity(n) }
struct Guarded<A> { data: Vec<A>, links: Vec<Guarded<A>> }
impl<A> Drop for Guarded<A> { fn drop(&mut self) {} }
fn guarded<A>() -> Guarded<A> { Guarded { data: Vec::new(), links: Vec::new() } }
""")
        for name in ("build", "empty", "take", "promote", "observe"):
            self.assertIsNone(todos[name])
        for name in ("alias", "overlap", "read", "destruct", "exposed", "guarded"):
            self.assertTrue(todos[name])
        with (port / "port.blood").open("a") as f:
            f.write("""
test "caller" { assert observe(9) == 30 }
test "generic nested edit" {
    let first = build<i32>(move [15], move [])
    let left = build<i32>(move [5], move [first])
    let right = build<i32>(move [8], move [])
    let row = build<i32>(move [1, 2, 3], move [left, empty<i32>(0), right])
    let root = build<i32>(move [9], move [row])
    promote<i32>(mut root, 0, 1, false)
    assert root.data[0] == 2 && root.data.len() == 3
    let rows = take<i32>(move root)
    assert rows.len() == 2 && rows[0].data[0] == 1 && rows[1].data[0] == 3
    let a = match (try rows.pop()) { .Ok(v) => v, .Err(_) => { assert false } }
    let b = match (try rows.pop()) { .Ok(v) => v, .Err(_) => { assert false } }
    let after = take<i32>(move a)
    let before = take<i32>(move b)
    assert after.len() == 1 && after[0].data[0] == 8
    assert before.len() == 2 && before[0].data[0] == 5
    let nested = match (try before.remove(0)) { .Ok(v) => v, .Err(_) => { assert false } }
    let firsts = take<i32>(move nested)
    assert firsts[0].data[0] == 15
}
test "specialized early return" {
    let row = build__u32(move [1, 2, 3], move [])
    let root = build__u32(move [9], move [row])
    promote__u32(mut root, 0, 1, true)
    assert root.data.len() == 2
    let rows = take__u32(move root)
    assert rows.len() == 1 && rows[0].data.len() == 1
}
test "generic bad child index" {
    let root = build<i32>(move [9], move [])
    promote<i32>(mut root, 0, 1, false)
}
test "specialized bad suffix" {
    let row = build__u32(move [1, 2, 3], move [empty__u32(0)])
    let root = build__u32(move [9], move [row])
    promote__u32(mut root, 0, 1, false)
}
""")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", port.parent / "check"],
                       cwd=port, check=True)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port.parent / "native"],
            cwd=port, capture_output=True, text=True,
        )
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("listed=0 picked=5 executed=5 passed=3 failed=2 skipped=0 refused=0", output, output)
        self.assertIn("generic bad child index", output)
        self.assertIn("specialized bad suffix", output)
        self.assertEqual(output.count("blood trap: assertion_failed"), 2, output)

    def test_reverse_owned_vec(self):
        port, _ = self.translate("""
pub struct Point { pub x: u32, pub values: Vec<u32> }
pub struct Path { pub points: Vec<Point> }
pub fn reverse_slice(s: &mut [Point]) { s.reverse(); }
pub fn flip<T>(v: &mut Vec<T>) { v.reverse(); }
pub fn reverse_field(seed: u32) -> u32 {
    let mut paths = vec![Path { points: vec![
        Point { x: seed, values: vec![1] },
        Point { x: 4, values: vec![2] },
        Point { x: 9, values: vec![3] }] }];
    let mut times = 0u32;
    paths[{ times += 1; 0 }].points.reverse();
    let mut score = times;
    for p in &paths[0].points {
        score = score.wrapping_mul(13).wrapping_add(p.x);
        score = score.wrapping_add(p.values[0]);
    }
    let mut tags = vec!["ab".to_string(), "c".to_string()];
    flip(&mut tags);
    score.wrapping_add(tags[0].len() as u32)
}
""", "reverse_field")
        (port / "reverse.blood").write_text("""namespace baport
test "generic in-place reversal" {
    let points: Vec<Point> = [Point { x: 4, values: [1u32] }, Point { x: 7, values: [2u32] }]
    reverse_slice(mut points)
    assert points[0].x == 7 && points[0].values[0] == 2
    assert points[1].x == 4 && points[1].values[0] == 1
    let names: Vec<str> = ["a", "bc", "d"]
    flip<str>(mut names)
    assert names[0] == "d" && names[1] == "bc" && names[2] == "a"
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_owned_temporary(self):
        port, _ = self.translate("""
pub struct Block { pub children: Vec<Block>, pub title: String }
pub fn parse(i: u32) -> Block {
    let mut children = vec![Block { children: vec![], title: "one".to_string() }];
    if i > 0 { children.push(Block { children: vec![], title: "twice".to_string() }); }
    Block { children, title: "root".to_string() }
}
pub fn child(i: u32) -> u32 {
    let mut order = 0u32;
    let mut b = parse({ order += 1; i }).children.remove({ order *= 2; (i % 2) as usize });
    b.children.push(parse(0));
    b.title.len() as u32 + b.children.len() as u32 + order * 10
}
pub fn removed(i: usize) -> Block { parse(0).children.remove(i) }
pub fn inserted(i: usize) { vec![parse(0)].insert(i, parse(1)); }
""", "child")
        (port / "temporary.blood").write_text("""namespace baport
test "owned result" {
    let b = removed(0)
    assert b.title == "one"
    inserted(1)
}
test "outside the field" {
    let b = removed(1)
}
test "outside the temporary" {
    inserted(2)
}
""")
        self.check_bounds(port)

    def test_discarded_drain(self):
        port, _ = self.translate("""
pub struct Row { pub names: Vec<String> }
pub fn discard(v: &mut Vec<String>, start: usize, end: usize) { v.drain(start..end); }
pub fn trim<T: Copy>(v: &mut Vec<T>, n: usize) { v.drain(..n); }
pub fn compact(seed: u32) -> u32 {
    let mut rows = vec![Row { names: vec!["a".to_string(), "bc".to_string(),
        "def".to_string(), "ghij".to_string(), "klmno".to_string()] }];
    let start = (seed % 6) as usize;
    let end = start + ((seed / 6) as usize % (6 - start));
    let mut order = 0u32;
    rows[{ order += 2; 0 }].names.drain({ order *= 3; start }..{ order += 1; end });
    let mut score = order;
    for name in &rows[0].names { score = score * 10 + name.len() as u32; }
    score
}
pub fn open_ranges(seed: u32) -> u32 {
    let mut rows = vec![vec![1u32, 2, 3, 4, 5]];
    rows[0].drain(..(seed % 3) as usize);
    rows[0].drain(3..);
    trim(&mut rows[0], 1);
    let score = rows[0][0] * 10 + rows[0][1];
    rows[0].drain(..);
    score + rows[0].len() as u32
}
""", "compact", "open_ranges")
        (port / "drain.blood").write_text("""namespace baport
test "remove only the selected interval" {
    let v: Vec<str> = ["a", "b", "c", "d"]
    discard(mut v, 2, 2)
    assert v.len() == 4 && v[2] == "c"
    discard(mut v, 1, 3)
    assert v.len() == 2 && v[0] == "a" && v[1] == "d"
    let ids: Vec<u32> = [1, 2, 3]
    trim<u32>(mut ids, 1)
    assert ids.len() == 2 && ids[0] == 2 && ids[1] == 3
}
test "reversed range" {
    let v: Vec<str> = ["a", "b"]
    discard(mut v, 2, 1)
}
test "end past length" {
    let v: Vec<str> = ["a", "b"]
    discard(mut v, 0, 3)
}
""")
        self.check_bounds(port)

    def test_for_drain(self):
        port, _ = self.translate("""
pub struct Packet { pub tag: String, pub data: Vec<u32> }
pub struct Queue { pub pending: Vec<Packet>, pub done: Vec<Packet> }
pub fn process(q: &mut Queue, stop: u32) -> u32 {
    let mut order = 0u32;
    for mut p in q.pending.drain(..) {
        order = order * 10 + p.data[0];
        if p.data[0] == stop { break; }
        if p.data[0] == 2 { continue; }
        p.data.push(order);
        q.done.push(p);
    }
    order
}
pub fn moved(seed: u32) -> u32 {
    let mut q = Queue { pending: vec![
        Packet { tag: "a".to_string(), data: vec![1] },
        Packet { tag: "bc".to_string(), data: vec![2] },
        Packet { tag: "def".to_string(), data: vec![3] }], done: Vec::new() };
    let mut score = process(&mut q, seed % 4) * 10 + q.pending.len() as u32;
    for p in &q.done { score = score * 1000 + p.data[1] + p.tag.len() as u32; }
    score
}
pub fn take_first<T: Copy>(v: &mut Vec<T>) -> Option<T> {
    for x in v.drain(..) { return Some(x); }
    None
}
pub fn early(seed: u32) -> u32 {
    let mut lists = vec![vec![seed, 1, 2], vec![9, 3]];
    let mut count = 0u32;
    let mut score = 0u32;
    for x in lists[{ count += 1; 0 }].drain(..) { score = score.wrapping_mul(17).wrapping_add(x); }
    let v = take_first(&mut lists[1]).unwrap_or(0);
    score.wrapping_add(count + v + lists[0].len() as u32 + lists[1].len() as u32)
}
""", "moved", "early")
        (port / "drain_for.blood").write_text("""namespace baport
test "returning the first item also drops the remaining items" {
    let v: Vec<u32> = [8, 9, 10]
    assert take_first<u32>(mut v).unwrap_or(0) == 8
    assert v.is_empty()
    assert take_first<u32>(mut v).is_none()
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_collect_drain(self):
        port, _ = self.translate("""
pub struct Packet { pub title: String, pub id: u32 }
pub struct Batch { pub free: Vec<Packet>, pub current: Vec<Packet> }
pub fn reset(b: &mut Batch) -> Vec<Packet> {
    let mut retired: Vec<_> = b.free.drain(..).collect();
    retired.append(&mut b.current);
    retired
}
pub fn retire(seed: u32) -> u32 {
    let mut b = Batch { free: vec![
        Packet { title: "a".to_string(), id: seed },
        Packet { title: "bc".to_string(), id: 2 }],
        current: vec![Packet { title: "def".to_string(), id: 3 }] };
    let retired = reset(&mut b);
    let mut score = (b.free.len() * 10 + b.current.len()) as u32;
    b.free.push(Packet { title: "z".to_string(), id: 4 });
    for packet in &retired {
        score = score.wrapping_mul(17).wrapping_add(packet.id);
        score = score.wrapping_add(packet.title.len() as u32);
    }
    score.wrapping_add(b.free[0].id)
}
pub fn collect_ids<T: Copy>(v: &mut Vec<T>) -> Vec<T> { v.drain(..).collect() }
pub fn indexed(seed: u32) -> u32 {
    let mut rows = vec![vec![seed, 9u32], vec![7, 8]];
    let mut visits = 0u32;
    let values: Vec<_> = rows[{ visits += 1; (seed % 2) as usize }].drain(..).collect();
    let left = collect_ids(&mut rows[0]);
    values[0].wrapping_add(visits * 100 + left.len() as u32 * 10 + rows[1].len() as u32)
}
""", "retire", "indexed")
        (port / "collect.blood").write_text("""namespace baport
test "draining a vector twice" {
    let v: Vec<u32> = [5, 2, 9]
    let first = collect_ids<u32>(mut v)
    assert first.len() == 3 && first[0] == 5 && first[1] == 2 && first[2] == 9
    let second = collect_ids<u32>(mut v)
    assert v.is_empty() && second.is_empty()
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_collect_partial_drain(self):
        port, _ = self.translate("""
pub struct Row { pub cells: Vec<u32> }
pub fn extract(v: &mut Vec<u32>, a: usize, b: usize) -> Vec<u32> {
    v.drain(a..b).collect()
}
pub fn ranged(seed: u32) -> u32 {
    let mut rows = vec![Row { cells: vec![1, 2, 3, 4, 5, 6] }];
    let mut order = 0u32;
    let a = (seed % 7) as usize;
    let b = a + ((seed / 7) as usize % (7 - a));
    let removed: Vec<_> = rows[{ order += 1; 0 }].cells
        .drain({ order *= 2; a }..{ order += 3; b }).collect();
    let mut score = order * 10 + removed.len() as u32;
    for x in &removed { score = score * 10 + *x; }
    for x in &rows[0].cells { score = score * 10 + *x; }
    score
}
pub fn ends(seed: u32) -> u32 {
    let mut v = vec![1u32, 2, 3, 4, 5];
    let head: Vec<_> = v.drain(..(seed % 3) as usize).collect();
    let tail: Vec<_> = v.drain(2..).collect();
    let mut score = v[0] * 10 + v[1];
    for x in &tail { score = score * 10 + *x; }
    for x in &head { score = score * 10 + *x; }
    score
}
""", "ranged", "ends")
        (port / "partial.blood").write_text("""namespace baport
test "empty and interior drain" {
    let v: Vec<u32> = [1, 2, 3, 4]
    let empty = extract(mut v, 4, 4)
    assert empty.is_empty() && v.len() == 4
    let out = extract(mut v, 1, 3)
    assert out.len() == 2 && out[0] == 2 && out[1] == 3
    assert v.len() == 2 && v[0] == 1 && v[1] == 4
}
test "reversed range" {
    let v: Vec<u32> = [1, 2]
    let ignored = extract(mut v, 2, 1)
}
test "end past length" {
    let v: Vec<u32> = [1, 2]
    let ignored = extract(mut v, 0, 3)
}
""")
        self.check_bounds(port)

    def test_owned_map_some_and_indexed_take(self):
        port, _ = self.translate("""
pub fn wrap<T: Copy>(v: Vec<T>) -> Vec<Option<T>> {
    v.into_iter().map(Some).collect()
}
pub fn take<T: Copy>(v: &mut [Option<T>], at: usize) -> Option<T> {
    v[at].take()
}
pub fn reorder(v: &mut Vec<String>, order: &[usize]) {
    let mut slots: Vec<_> = std::mem::take(v).into_iter().map(Option::Some).collect();
    *v = order.iter().map(|&i| slots[i].take().unwrap()).collect();
}
pub fn indexed(seed: u32) -> u32 {
    let mut count = 0;
    let mut slots = wrap(vec![4, 5, 6]);
    let i = (seed % 3) as usize;
    let first = slots[{count += 1; i}].take().unwrap();
    let mut more: Vec<_> = { count *= 2; vec![7] }.into_iter().map(Some).collect();
    first + 100 * count + 10 * take(&mut slots, i).unwrap_or(0) + more[0].take().unwrap()
}
""", "indexed")
        (port / "slots.blood").write_text("""namespace baport
test "move each owned payload from its original slot" {
    let rows: Vec<str> = ["one", "two", "three"]
    let order: [u64; 3] = [2, 0, 1]
    reorder(mut rows, order)
    assert rows.len() == 3 && rows[0] == "three" && rows[1] == "one" && rows[2] == "two"
}
test "generic take leaves the selected slot empty" {
    let values: Vec<u32> = [5, 6]
    let slots = wrap<u32>(move values)
    assert take<u32>(mut slots, 1) == Option<u32>.Some(6)
    assert take<u32>(mut slots, 1).is_none()
    assert take<u32>(mut slots, 0) == Option<u32>.Some(5)
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_drain_map_some(self):
        port, _ = self.translate("""
pub struct Pool { pub slots: Vec<u32> }
pub fn wrap(pool: &mut Pool) -> Vec<Option<u32>> {
    pool.slots.drain(..).map(Some).collect()
}
pub fn mapped(seed: u32) -> u32 {
    let mut pool = Pool { slots: vec![seed, 20, 30] };
    let values = wrap(&mut pool);
    let empty = wrap(&mut pool);
    let mut score = (empty.len() + pool.slots.len()) as u32;
    for value in &values {
        score = score.wrapping_mul(29).wrapping_add(value.unwrap_or(99));
    }
    score
}
pub fn ranged_bool(seed: u32) -> u32 {
    let mut v = vec![true, false, true, false];
    let start = (seed % 4) as usize;
    let mut order = 0u32;
    let out: Vec<_> = v.drain({ order += 2; start }..{ order *= 3; 3 })
        .map(Option::Some).collect();
    let mut score = order * 10 + v.len() as u32;
    for value in &out { score = score * 10 + value.unwrap_or(false) as u32; }
    for value in &v { score = score * 10 + *value as u32; }
    score
}
""", "mapped", "ranged_bool")
        (port / "mapped.blood").write_text("""namespace baport
test "Some wraps every scalar including zero" {
    let pool = Pool { slots: [0, 3] }
    let values = wrap(mut pool)
    assert pool.slots.is_empty() && values.len() == 2
    assert values[0].unwrap_or(9) == 0 && values[1].unwrap_or(9) == 3
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unsupported_places_and_elements(self):
        _, todos = self.translate("""
pub struct Row { pub data: Vec<u32>, pub slots: Vec<Option<u32>> }
pub fn computed(r: &mut Row) -> u32 { std::hint::black_box(r).data.remove(0) }
pub struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { panic!() } }
pub fn drop_truncate(v: &mut Vec<Guard>) { Vec::truncate(v, 0); }
pub fn cell(v: &mut Vec<std::cell::Cell<u32>>) { v.remove(0); }
pub fn append_views<'a>(dst: &mut Vec<&'a u32>, src: &mut Vec<&'a u32>) {
    dst.append(src);
}
pub fn mapped_text(v: &mut Vec<String>) -> Vec<Option<String>> {
    v.drain(..).map(Some).collect()
}
pub fn mapped_drop(v: &mut Vec<Guard>) { let _: Vec<_> = v.drain(..).map(Some).collect(); }
pub fn mapped_effect(v: &mut Vec<u32>, n: &mut u32) -> Vec<Option<u32>> {
    v.drain(..).map({ *n += 1; Some }).collect()
}
pub fn owned_effect(v: Vec<u32>, n: &mut u32) -> Vec<Option<u32>> {
    v.into_iter().map({ *n += 1; Some }).collect()
}
pub fn by_ref(v: &Vec<u32>) -> Vec<Option<&u32>> {
    v.into_iter().map(Some).collect()
}
pub fn take_view<'a>(v: &mut Vec<Option<&'a u32>>) -> Option<&'a u32> {
    v[0].take()
}
pub fn partial_owned(v: &mut Vec<String>) -> Vec<String> { v.drain(1..).collect() }
pub fn partial_drop(v: &mut Vec<Guard>) { let _: Vec<_> = v.drain(1..).collect(); }
pub fn drain_text(v: &mut Vec<char>) -> String { v.drain(..).collect() }
pub fn collect_borrowed<'a>(v: &mut Vec<&'a u32>) -> Vec<&'a u32> { v.drain(..).collect() }
pub fn alias_drain(v: &mut Vec<u32>) {
    for ref mut item in v.drain(..) { *item = 0; }
}
pub fn borrowed_items(v: &mut Vec<&u32>) {
    for _ in v.drain(..) {}
}
pub fn held(v: &mut Vec<u32>) { let _drain = v.drain(..); }
pub fn inclusive(v: &mut Vec<u32>) { v.drain(..=1); }
pub fn borrowed_drain(v: &mut Vec<&u32>) { v.drain(..); }
pub fn split_views(v: &mut Vec<&u32>) { let _ = v.split_off(0); }
pub struct Wrapped { pub inner: Row }
impl std::ops::Deref for Wrapped {
    type Target = Row;
    fn deref(&self) -> &Row { &self.inner }
}
impl std::ops::DerefMut for Wrapped {
    fn deref_mut(&mut self) -> &mut Row { &mut self.inner }
}
pub fn split_deref(w: &mut Wrapped) { let _ = w.data.split_off(0); }
pub fn flip_deref(w: &mut Wrapped) { w.data.reverse(); }
pub fn take_deref(w: &mut Wrapped) { Vec::swap_remove(&mut w.data, 0); }
pub fn slot_deref(w: &mut Wrapped) -> Option<u32> { w.slots[0].take() }
pub fn borrowed(v: &mut Vec<&u32>) { v.remove(0); }
pub fn deque(v: &mut std::collections::VecDeque<u32>) -> Option<u32> { v.remove(0) }
""")
        self.assertIn("scalar elements", todos["mapped_text"])
        self.assertIn("scalar elements", todos["mapped_drop"])
        self.assertIn("iterator source", todos["mapped_effect"])
        for name in ("owned_effect", "by_ref", "take_view"):
            self.assertIsNotNone(todos[name], name)
        self.assertIn("scalar elements", todos["partial_owned"])
        self.assertIn("scalar elements", todos["partial_drop"])
        self.assertIn("iterator source", todos["drain_text"])
        self.assertIn("Vec::drain requires owned data", todos["collect_borrowed"])
        self.assertIn("by-value binding", todos["alias_drain"])
        self.assertIn("Vec::drain requires owned data", todos["borrowed_items"])
        self.assertIn("Vec::drain iterator escapes", todos["held"])
        self.assertIn("unsupported Vec::drain bounds", todos["inclusive"])
        self.assertIn("Vec::drain requires owned data", todos["borrowed_drain"])
        self.assertIn("vector edit receiver", todos["computed"])
        self.assertIn("Guard", todos["drop_truncate"])
        self.assertIn("append requires owned data", todos["append_views"])
        self.assertIn("vector edit", todos["borrowed"])
        self.assertIn("split_off of borrowed elements", todos["split_views"])
        for name in ("split_deref", "flip_deref", "take_deref", "slot_deref"):
            self.assertIn("overloaded dereference", todos[name])
        self.assertIn("vector edit", todos["cell"])
        self.assertIn("VecDeque", todos["deque"])



class VecDedup(unittest.TestCase):
    def test_primitive_dedup_matches_rust(self):
        app = r'''
pub fn dedup_u8(mut values: Vec<u8>) -> Vec<u8> {
    values.dedup();
    values
}
pub fn dedup_f64(mut values: Vec<f64>) -> Vec<f64> {
    values.dedup();
    values
}
pub fn dedup_bool(mut values: Vec<bool>) -> Vec<bool> {
    values.dedup();
    values
}
pub fn dedup_reused(mut values: Vec<u8>) -> (Vec<u8>, usize) {
    values.dedup();
    let len = values.len();
    (values, len)
}
pub struct EqEffect(pub u8);
impl PartialEq for EqEffect {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
pub fn dedup_effect(mut values: Vec<EqEffect>) -> Vec<EqEffect> {
    values.dedup();
    values
}
pub fn dedup_wide(mut values: Vec<u128>) -> Vec<u128> {
    values.dedup();
    values
}
pub fn dedup_tuple(mut values: Vec<(u8, u8)>) -> Vec<(u8, u8)> {
    values.dedup();
    values
}
'''
        oracle = r'''
fn main() {
    assert_eq!(app::dedup_u8(vec![]), Vec::<u8>::new());
    assert_eq!(app::dedup_u8(vec![1, 1, 2, 2, 2, 1, 1, 3]), vec![1, 2, 1, 3]);
    assert_eq!(app::dedup_u8(vec![4, 5, 6]), vec![4, 5, 6]);
    assert_eq!(app::dedup_u8(vec![9]), vec![9]);
    assert_eq!(app::dedup_bool(vec![true, true, false, false, true]), vec![true, false, true]);
    let nan = f64::NAN;
    let floats = app::dedup_f64(vec![nan, nan, 1.0, 1.0, 2.0, 1.0]);
    assert_eq!(floats.len(), 5);
    assert!(floats[0].is_nan());
    assert!(floats[1].is_nan());
    assert_eq!(floats[2..], [1.0, 2.0, 1.0]);
    let neg_zero = f64::from_bits(1u64 << 63);
    let pos_zero = f64::from_bits(0);
    let neg_first = app::dedup_f64(vec![neg_zero, pos_zero]);
    assert_eq!(neg_first.len(), 1);
    assert_eq!(neg_first[0].to_bits(), 1u64 << 63);
    let pos_first = app::dedup_f64(vec![pos_zero, neg_zero]);
    assert_eq!(pos_first.len(), 1);
    assert_eq!(pos_first[0].to_bits(), 0);
    let nan1 = f64::from_bits(0x7ff8000000000001);
    let nan2 = f64::from_bits(0x7ff8000000000002);
    let nans = app::dedup_f64(vec![nan1, nan1, nan2, nan1]);
    assert_eq!(nans.len(), 4);
    assert_eq!(
        nans.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        vec![nan1.to_bits(), nan1.to_bits(), nan2.to_bits(), nan1.to_bits()]
    );
    let (reused, len) = app::dedup_reused(vec![7, 7, 8]);
    assert_eq!(len, 2);
    assert_eq!(reused, vec![7, 8]);
}
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(app)
            (package / "src/main.rs").write_text(oracle)
            cargo = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(cargo.returncode, 0, cargo.stdout + cargo.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["dedup_u8", "dedup_f64", "dedup_bool", "dedup_reused"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertEqual(functions["dedup_effect"]["todo"], "Vec::dedup element")
            self.assertEqual(functions["dedup_wide"]["todo"], "Vec::dedup element")
            self.assertEqual(functions["dedup_tuple"]["todo"], "Vec::dedup element")

            (port / "dedup_test.blood").write_text(r'''namespace baport
test "primitive vec dedup" {
    let empty: Vec<u8> = []
    assert dedup_u8(empty) == []
    assert dedup_u8([1u8, 1u8, 2u8, 2u8, 2u8, 1u8, 1u8, 3u8]) == [1u8, 2u8, 1u8, 3u8]
    assert dedup_u8([4u8, 5u8, 6u8]) == [4u8, 5u8, 6u8]
    assert dedup_u8([9u8]) == [9u8]
    assert dedup_bool([true, true, false, false, true]) == [true, false, true]
    let floats = dedup_f64([0.0f64/0.0f64, 0.0f64/0.0f64, 1.0f64, 1.0f64, 2.0f64, 1.0f64])
    assert floats.len() == 5u64
    assert floats[0].is_nan()
    assert floats[1].is_nan()
    assert floats[2] == 1.0f64
    assert floats[3] == 2.0f64
    assert floats[4] == 1.0f64
    let neg_first = dedup_f64([f64.from_bits(9223372036854775808u64), f64.from_bits(0u64)])
    assert neg_first.len() == 1u64
    assert neg_first[0].to_bits() == 9223372036854775808u64
    let pos_first = dedup_f64([f64.from_bits(0u64), f64.from_bits(9223372036854775808u64)])
    assert pos_first.len() == 1u64
    assert pos_first[0].to_bits() == 0u64
    let nan1 = f64.from_bits(9221120237041090561u64)
    let nan2 = f64.from_bits(9221120237041090562u64)
    let nans = dedup_f64([nan1, nan1, nan2, nan1])
    assert nans.len() == 4u64
    assert nans[0].to_bits() == 9221120237041090561u64
    assert nans[1].to_bits() == 9221120237041090561u64
    assert nans[2].to_bits() == 9221120237041090562u64
    assert nans[3].to_bits() == 9221120237041090561u64
    let (reused, len) = dedup_reused([7u8, 7u8, 8u8])
    assert len == 2u64
    assert reused == [7u8, 8u8]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "dedup_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
