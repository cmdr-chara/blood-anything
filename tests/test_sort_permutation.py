import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


class SortPermutationTest(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        rust = Path(tmp.name) / "sorts.rs"
        rust.write_text(source)
        port = rust.parent / "port"
        subprocess.run([*CLI, rust, port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_ordered_iterator_items(self):
        source = """
pub fn stable<I: Iterator>(it: I) -> std::vec::IntoIter<I::Item> where I::Item: Ord {
    let mut values = Vec::from_iter(it);
    values.sort();
    values.into_iter()
}
pub fn unstable<I: Iterator>(it: I) -> std::vec::IntoIter<I::Item> where I::Item: Ord {
    let mut values = Vec::from_iter(it);
    values.sort_unstable();
    values.into_iter()
}
#[derive(Clone, Copy)]
pub struct Feed { pub at: u32, pub end: u32 }
impl Iterator for Feed {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.at >= self.end { return None; }
        self.at += 1;
        Some(((self.at * 13) % 9) as i32 - 5)
    }
}
pub fn direct(it: Feed) -> std::vec::IntoIter<i32> { stable(it) }
pub fn indirect(it: Feed) -> std::vec::IntoIter<i32> { direct(it) }
pub fn fast(it: Feed) -> std::vec::IntoIter<i32> { unstable(it) }
pub fn fast_outer(it: Feed) -> std::vec::IntoIter<i32> { fast(it) }
pub struct Owned { pub feed: Feed }
impl Iterator for Owned {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.feed.next() }
}
pub fn once(it: Owned) -> std::vec::IntoIter<i32> { stable(it) }
pub fn outer(it: Owned) -> std::vec::IntoIter<i32> { once(it) }
pub struct Poison { pub at: u32 }
impl Iterator for Poison {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        self.at += 1;
        if self.at <= 4 { Some(1) } else { None }
    }
    fn size_hint(&self) -> (usize, Option<usize>) { panic!("observable hint") }
}
pub fn relay<I: Iterator>(it: I) -> std::vec::IntoIter<I::Item> where I::Item: Ord { stable(it) }
pub fn poison(it: Poison) -> std::vec::IntoIter<i32> { relay(it) }
pub fn indirect_poison(it: Poison) -> std::vec::IntoIter<i32> { poison(it) }
pub fn reborrow<I: Iterator<Item=i32>>(it: &mut I) -> std::vec::IntoIter<i32> { stable(it) }
pub fn wrapped<I: Iterator<Item=i32>>(it: I) -> std::vec::IntoIter<i32> { stable(it.fuse()) }
pub fn indexed<I: Iterator>(it: I) -> std::vec::IntoIter<(usize, I::Item)>
where I::Item: Ord { stable(it.enumerate()) }
"""
        port, report = self.translate(source)
        blocked = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ["poison", "reborrow", "wrapped"]:
            self.assertEqual(blocked[name], "concrete trait witness")
        self.assertIn("poison", blocked["indirect_poison"])
        self.assertTrue(blocked["indexed"])
        for name in ["stable", "unstable", "direct", "indirect", "fast", "fast_outer", "relay", "once", "outer"]:
            self.assertIsNone(blocked[name], name)
        self.assertEqual(
            {f["name"] for f in report["instances"] if f["todo"] is None},
            {"stable__Feed", "unstable__Feed"},
        )
        oracle = port.parent / "reference.rs"
        oracle.write_text(source + r'''
fn main() {
    assert!(std::panic::catch_unwind(|| indirect_poison(Poison { at: 0 })).is_err());
    for at in [0, 1, 5, 20] {
        for end in [0, 1, 2, 9, 17, 32, 65] {
            let it = Feed { at, end };
            let expected = indirect(it).collect::<Vec<_>>();
            assert_eq!(fast_outer(it).collect::<Vec<_>>(), expected);
            assert_eq!(outer(Owned { feed: it }).collect::<Vec<_>>(), expected);
            println!("test \"remaining items {at} {end}\" {{");
            println!("    let want: Vec<i32> = {expected:?}");
            println!("    let input = Feed {{ at: {at}, end: {end} }}");
            for f in ["stable", "unstable", "relay"] {
                println!("    assert {f}<i32, Feed>(move Feed {{ at: {at}, end: {end} }}) == want");
            }
            for f in ["stable__Feed", "unstable__Feed", "direct", "indirect", "fast", "fast_outer"] {
                println!("    assert {f}(input) == want");
            }
            for f in ["stable<i32, Owned>", "unstable<i32, Owned>", "once", "outer"] {
                println!("    assert {f}(move Owned {{ feed: input }}) == want");
            }
            println!("}}");
        }
    }
}
''')
        exe = port.parent / "reference"
        subprocess.run(["rustc", "--edition=2021", oracle, "-o", exe], check=True)
        reference = subprocess.run([exe], check=True, capture_output=True, text=True)
        self.assertIn("observable hint", reference.stderr)
        (port / "iterator_test.blood").write_text("namespace baport\n" + reference.stdout)
        subprocess.run(["blood", "check", "--db", port.parent / "check"], cwd=port, check=True)
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", port.parent / "native"],
            cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn("listed=0 picked=28 executed=28 passed=28 failed=0 skipped=0 refused=0", native)

    def test_owned_collection_preserves_distinct_equal_items(self):
        source = """
pub struct Token { pub key: u32, pub serial: u32 }
impl PartialEq for Token {
    fn eq(&self, other: &Self) -> bool { self.key == other.key }
}
impl Eq for Token {}
impl PartialOrd for Token {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for Token {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.key.cmp(&other.key) }
}
pub struct Stream { pub at: u32, pub end: u32 }
impl Iterator for Stream {
    type Item = Token;
    fn next(&mut self) -> Option<Token> {
        if self.at >= self.end { return None; }
        self.at += 1;
        Some(Token { key: self.at % 3, serial: self.at })
    }
}
pub fn gather<I: Iterator>(it: I) -> Vec<I::Item> { Vec::from_iter(it) }
pub fn local(it: Stream) -> Vec<Token> { gather(it) }
pub fn outer(it: Stream) -> Vec<Token> { local(it) }
pub fn ordered<I: Iterator>(it: I) -> Vec<I::Item> where I::Item: Ord {
    let mut items = Vec::from_iter(it);
    items.sort_unstable();
    items
}
pub fn distinct_ties(it: Stream) -> Vec<Token> { ordered(it) }
"""
        port, report = self.translate(source)
        blocked = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ["gather", "local", "outer"]:
            self.assertIsNone(blocked[name], name)
        self.assertIn("trait requirement", blocked["distinct_ties"])
        oracle = port.parent / "tokens.rs"
        oracle.write_text(source + r'''
fn main() {
    for (at, end) in [(0, 0), (3, 3), (1, 2), (0, 9), (7, 83)] {
        let expected = outer(Stream { at, end });
        println!("test \"owned records {at} {end}\" {{");
        for (i, f) in ["gather<Token, Stream>", "local", "outer"].iter().enumerate() {
            println!("    let actual{i} = {f}(move Stream {{ at: {at}, end: {end} }})");
            println!("    assert actual{i}.len() == {}", expected.len());
            for (j, token) in expected.iter().enumerate() {
                println!("    assert actual{i}[{j}].key == {}", token.key);
                println!("    assert actual{i}[{j}].serial == {}", token.serial);
            }
        }
        println!("}}");
    }
}
''')
        exe = port.parent / "tokens"
        subprocess.run(["rustc", "--edition=2021", oracle, "-o", exe], check=True)
        reference = subprocess.check_output([exe], text=True)
        (port / "tokens_test.blood").write_text("namespace baport\n" + reference)
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", port.parent / "native"],
            cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn("listed=0 picked=5 executed=5 passed=5 failed=0 skipped=0 refused=0", native)

    def test_generic_order_and_mutable_ranges(self):
        port, report = self.translate("""
pub fn stable<T: Ord>(a: &mut [T]) { a.sort(); }
pub fn caller<T: Ord>(a: &mut [T]) { stable(a); }
pub fn bytes(a: &mut [u8]) { caller(a); }
pub fn array<T: Ord>(a: &mut [T; 4]) { a.sort_unstable(); }
pub fn part<T: Ord>(a: &mut Vec<T>, log: &mut usize) {
    a[{ *log = *log * 10 + 1; 1 }..{ *log = *log * 10 + 2; 4 }].sort();
}
pub fn wide(a: &mut [i128]) { caller(a); }
pub fn reversed(a: &mut [std::cmp::Reverse<u8>]) { stable(a); }
""")
        todos = {f["rust"]: f["todo"] for f in report["functions"]}
        for name in ("stable", "caller", "bytes", "array", "part"):
            self.assertIsNone(todos[name], name)
        self.assertEqual(todos["wide"], "blocked by caller__i128")
        instances = {f["name"]: f["todo"] for f in report["instances"]}
        self.assertEqual(instances["caller__i128"], "blocked by stable__i128")
        self.assertIn("sort of a non-scalar element", instances["stable__i128"])
        self.assertIn("unsupported ordering", todos["reversed"])
        test = port / "ordered_test.blood"
        test.write_text("""namespace baport
test "generic slice and specialized callers" {
    let data: Vec<u8> = [5, 2, 2, 0, 255]
    stable<u8>(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    caller<u8>(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    stable__u8(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    caller__u8(mut data)
    assert data == [0u8, 2, 2, 5, 255]
    data.reverse()
    bytes(mut data)
    assert data == [0u8, 2, 2, 5, 255]
}
test "mutable range and fixed array" {
    let v: Vec<i32> = [8, 4, -3, 2, 0]
    let log = 0u64
    part<i32>(mut v, mut log)
    assert log == 12u64
    assert v == [8i32, -3, 2, 4, 0]
    let a: [i32; 4] = [3, 0, -1, 0]
    array<i32>(mut a)
    assert a[0] == -1 && a[1] == 0 && a[2] == 0 && a[3] == 3
}
""")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port.parent / "check.db"],
            cwd=port, env=env, text=True,
        )
        self.assertEqual(json.loads(check)["diagnostics"], [])
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", port.parent / "test.db", test.name],
            cwd=port, env=env, text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn("picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native)

    def test_stable_order(self):
        port, report = self.translate("""
pub fn buckets<T>(v: &mut [T], hash: impl Fn(&T) -> i32) {
    let mut cap = 16u32;
    while v.len() as f64 > cap as f64 * 0.75 { cap *= 2; }
    v.sort_by_key(|x| {
        let h = hash(x) as u32;
        (h ^ (h >> 16)) & (cap - 1)
    });
}
pub fn equal<T>(v: &mut [T]) {
    v.sort_by(|_, _| std::cmp::Ordering::Equal);
}
pub fn spread(seed: i32, count: u32) -> i32 {
    let mut v = vec![];
    for i in 0..(count % 40) {
        v.push(seed.wrapping_add((i as i32).wrapping_mul(17)));
    }
    buckets(&mut v, |x| *x);
    let mut out = 0i32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn ties(seed: u32) -> u32 {
    let mut v = [seed, 1, 6, 3, 2, 7, 9, 0];
    v.sort_by_key(|x| if *x == 0 { None } else { Some(*x % 3) });
    v.sort_by(|a, b| (a % 2).cmp(&(b % 2)));
    let mut out = 0u32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn by_length(v: &mut Vec<String>) {
    v.sort_by(|a, b| a.len().cmp(&b.len()));
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["spread", "ties"])
        self.assertEqual(report["verified_samples"], 256)
        (port / "sort_test.blood").write_text("""namespace baport
test "stable collisions and generic equal comparison" {
    let v: Vec<i32> = [20, 3, 17, 1]
    buckets<i32>(mut v, { (x: i32) -> i32 => x })
    equal<i32>(mut v)
    assert v == [17, 1, 3, 20]
}
test "no key evaluation on empty or singleton slices" {
    let v: Vec<i32> = []
    buckets<i32>(mut v, { (x: i32) -> i32 => 1 / x })
    v.push(0)
    buckets<i32>(mut v, { (x: i32) -> i32 => 1 / x })
    assert v == [0]
}
test "stable non-Copy elements" {
    let words: Vec<str> = ["ccc", "b", "a", "", "dd"]
    by_length(mut words)
    assert words == ["", "b", "a", "dd", "ccc"]
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unstable_scalar_comparators(self):
        _, report = self.translate("""
pub fn sort_probe(seed: i32, count: u32) -> i32 {
    let mut v = Vec::new();
    for i in 0..count % 64 {
        v.push(seed.wrapping_add(i as i32) % 7);
    }
    if seed < 0 {
        v.sort_unstable_by(|a, b| b.cmp(a));
    } else {
        v.sort_unstable_by(|a, b| a.cmp(b));
    }
    let mut out = 0i32;
    for x in v { out = out.wrapping_mul(31).wrapping_add(x); }
    out
}
pub fn ties(v: &mut [(u32, u32)]) { v.sort_unstable_by(|a, b| a.0.cmp(&b.0)); }
pub fn same(v: &mut [u32]) { v.sort_unstable_by(|a, _b| a.cmp(a)); }
pub fn effects(v: &mut [u32], n: &mut u32) {
    v.sort_unstable_by(|a, b| { *n += 1; a.cmp(b) });
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["verified_symbols"], ["sort_probe"])
        self.assertEqual(report["verified_samples"], 128)
        self.assertEqual(
            {f["rust"]: f["todo"] for f in report["functions"] if f["todo"]},
            dict.fromkeys(["ties", "same", "effects"], "unstable sort comparator"),
        )

    def test_rejected_callbacks(self):
        _, report = self.translate("""
pub fn stateful_key(v: &mut [u32], n: &mut u32) {
    v.sort_by_key(|x| { *n += 1; *x });
}
pub fn stateful_cmp(v: &mut [u32], n: &mut u32) {
    v.sort_by(|a, b| { *n += 1; a.cmp(b) });
}
pub fn cell_key(v: &mut [u32], n: &std::cell::Cell<u32>) {
    v.sort_by_key(|x| { n.set(n.get() + 1); *x });
}
pub fn cell_cmp(v: &mut [u32], n: &std::cell::Cell<u32>) {
    v.sort_by(|a, b| { n.set(n.get() + 1); a.cmp(b) });
}
pub fn local_cell_key(v: &mut [u32]) -> u32 {
    let n = std::cell::Cell::new(0);
    v.sort_by_key(|x| { n.set(n.get() + 1); *x });
    n.get()
}
pub fn forwarded_key(v: &mut [u32], n: &std::cell::Cell<u32>) {
    let key = |x: &u32| { n.set(n.get() + 1); *x };
    v.sort_by_key(|x| key(x));
}
pub fn forwarded_cmp(v: &mut [u32], n: &std::cell::Cell<u32>) {
    let cmp = |a: &u32, b: &u32| { n.set(n.get() + 1); a.cmp(b) };
    v.sort_by(|a, b| cmp(a, b));
}
""")
        self.assertEqual({f["rust"]: f["todo"] for f in report["functions"]}, {
            "stateful_key": "sort key",
            "stateful_cmp": "sort comparator captures",
            "cell_key": "sort key",
            "cell_cmp": "sort comparator captures",
            "local_cell_key": "sort key",
            "forwarded_key": "sort key",
            "forwarded_cmp": "sort comparator captures",
        })
