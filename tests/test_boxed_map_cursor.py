"""Compare boxed map contents and replay each observed Rust traversal in order."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_quicksort3_rand_range import blood_test
from test_recursive_branch_argument import CHECKOUT
from test_typed import ROOT, installed


def source():
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
    return subprocess.check_output(
        ["git", "show", f"{pin}:src/string/autocomplete_using_trie.rs"], cwd=CHECKOUT, text=True,
    )


WRAPPERS = """
pub fn store(a: &mut Autocomplete, words: &[&str]) { a.insert_words(words) }
pub fn owned(a: &mut Autocomplete, words: &[String]) { a.insert_words(words) }
pub fn one(a: &mut Autocomplete, word: &str) { a.trie.insert(word) }
"""
WORDS = [[], [""], ["a", "ab", "ac", "a"], ["apple", "orange", "oregano"],
         ["ì", "ìa", "中", "中山", ""], ["x#y", "x", "x#"], ["a", "a#b", "a"],
         ["🦀", "🦀é", "🦀éû", "🦀e", "🦀é", "🦀中"]]
READ_REJECTIONS = """
struct Marker;
impl FromIterator<Marker> for () {
    fn from_iter<I: IntoIterator<Item = Marker>>(_items: I) {}
}
fn custom_collect(values: &[String]) {
    values.iter().map(|_| Marker).collect::<()>()
}
fn escaped<'a>(root: &'a Trie, prefix: &str) -> &'a Trie {
    let mut cursor = root;
    for key in prefix.chars() {
        let entry = cursor.0.get(&key);
        if let Some(value) = entry { cursor = value; } else { return root; }
    }
    cursor
}
fn wrong_root(root: &Trie, prefix: &str) -> Vec<String> {
    let mut cursor = root;
    for key in prefix.chars() {
        let entry = root.0.get(&key);
        if let Some(value) = entry { cursor = value; } else { return vec![]; }
    }
    Trie::_elements(cursor)
}
fn side_effect(root: &Trie, prefix: &str, hits: &mut usize) -> Vec<String> {
    let mut cursor = root;
    for key in prefix.chars() {
        let entry = cursor.0.get(&key);
        if let Some(value) = entry {
            *hits += 1;
            cursor = value;
        } else { return vec![]; }
    }
    Trie::_elements(cursor)
}
fn borrowed(root: &Trie) -> Vec<&char> {
    let mut out = vec![];
    for (key, _child) in root.0.iter() { out.push(key); }
    out
}
fn mutable(root: &mut Trie) -> Vec<String> {
    let mut out = vec![];
    for (key, _child) in root.0.iter() { out.push(key.to_string()); }
    out
}
fn aliased(root: &Trie) -> Vec<String> {
    let alias = root;
    let mut out = vec![];
    for (key, _child) in alias.0.iter() { out.push(key.to_string()); }
    out
}
"""
QUERIES = ["", "a", "ab", "app", "or", "orange", "ì", "中", "🦀", "🦀é", "x#", "a#", "missing"]
DRIVER = """
fn edges(node: &Trie) {
    print!("{} ", node.0.len());
    for (key, value) in &node.0 {
        print!("{} ", *key as u32);
        edges(value);
    }
}
fn trace(node: &Trie, orders: &mut Vec<Vec<u32>>) {
    orders.push(node.0.keys().map(|&k| k as u32).collect());
    for (&key, child) in &node.0 {
        if key != END { trace(child, orders); }
    }
}
fn main() {
    for words in [%s] {
        let mut a = Autocomplete::default();
        store(&mut a, words);
        edges(&a.trie);
        println!();
        for prefix in %s {
            let mut visits = Vec::new();
            if let Some(node) = prefix.chars().try_fold(&a.trie, |p, c| p.0.get(&c).map(Box::as_ref)) {
                trace(node, &mut visits);
            }
            println!("[{visits:?},{:?}]", a.find_words(prefix));
        }
    }
}
""" % (", ".join("&" + json.dumps(words, ensure_ascii=False) + " as &[&str]" for words in WORDS),
       json.dumps(QUERIES, ensure_ascii=False))
WITNESS = """
impl BaTrait_std_convert_AsRef for str {
    fn as_ref_str(arg0: Self) -> str { arg0.clone() }
}
"""


def assertions(row, root):
    # Consume each Rust key exactly once in the corresponding Blood map.
    # Missing keys, extra keys and distinct intermediate nodes all matter.
    values = iter(map(int, row.split()))
    checks = []

    def walk(place):
        arity = next(values)
        checks.append(f"assert {place}.len() == {arity}u64")
        for _ in range(arity):
            key = next(values)
            name = f"child{len(checks)}"
            checks.append(f"let {name} = match move {place}.remove({key}u32) {{ "
                          ".Some(boxed) => boxed.take(), .None => { assert false } }")
            walk(name + ".field0")

    walk(root)
    assert next(values, None) is None
    return "\n".join(checks)


def cases(rows, prefix=""):
    for index, (words, row) in enumerate(zip(WORDS, rows, strict=True)):
        text = json.dumps(words, ensure_ascii=False)
        calls = [
            "\n".join(f"{prefix}Trie_insert(mut auto.trie, {json.dumps(w, ensure_ascii=False)})"
                      for w in words),
            f"{prefix}Autocomplete_insert_words<str>(mut auto, {text})",
        ]
        if not prefix:
            calls += [f"{name}(mut auto, {text})" for name in
                      ("Autocomplete_insert_words___str", "Autocomplete_insert_words__std__string__String",
                       "store", "owned")]
            calls.append("\n".join(f"one(mut auto, {json.dumps(w, ensure_ascii=False)})" for w in words))
        for variant, call in enumerate(calls):
            yield f"""test "insert {index} {variant}" {{
    let auto = {prefix}Autocomplete_default()
    {call}
    {assertions(row, 'auto.trie.field0')}
}}"""


def searches(rows):
    for i, words in enumerate(WORDS):
        visits, checks = [], []
        for j, prefix in enumerate(QUERIES):
            order, strings = json.loads(next(rows))
            visits.extend(order)
            expected = json.dumps(strings, ensure_ascii=False)
            query = json.dumps(prefix, ensure_ascii=False)
            checks.append(f"""
        let expected{j}: Vec<str> = {expected}
        assert Autocomplete_find_words(auto, {query}) == expected{j}
        assert VisitCount.calls() == {len(visits)}u64""")
        yield f"""
layer Order{i}: BaMapOrder_u32, VisitCount {{
    let cursor: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{
        assert parameter == 0u64
        let rows: Vec<Vec<u32>> = {visits}
        let at = cursor.fetch_add(1u64, .AcqRel)
        rows[at].clone()
    }}
    fn calls() -> u64 {{ cursor.load(.Acquire) }}
}}
test "query {i}" {{
    let auto = Autocomplete_default()
    store(mut auto, {json.dumps(words, ensure_ascii=False)})
    provide {{ Order{i} }} {{{"".join(checks)}
    }}
}}"""


EFFECTS = """
#![allow(dead_code, unused_assignments)]
use std::collections::HashMap;
struct Directory { entries: HashMap<u32, Box<Directory>> }
fn empty() -> Directory { Directory { entries: HashMap::new() } }
fn record(trace: &mut u32, x: u32) -> u32 {
    *trace = *trace * 10 + x;
    x
}
fn write(root: &mut Directory, trace: &mut u32, early: bool) {
    let mut cursor = root;
    cursor = cursor.entries.entry(record(trace, 1)).or_insert_with(|| {
        record(trace, 2);
        Box::new(empty())
    });
    if early { return; }
    cursor.entries.insert(record(trace, 3), {
        record(trace, 4);
        Box::new(empty())
    });
}
"""
RUN = """
fn main() {
    for early in [true, false] {
        let mut root = empty();
        let mut trace = 0;
        write(&mut root, &mut trace, early);
        write(&mut root, &mut trace, early);
        println!("{} {}", trace, root.entries[&1].entries.len());
    }
}
"""
NEGATIVE = """
fn escape(root: &mut Directory) -> &mut Directory {
    let mut cursor = root;
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
    cursor
}
fn alias(root: &mut Directory) {
    let mut cursor = root;
    let other = &mut cursor.entries;
    other.clear();
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
}
fn computed(root: &mut Directory) {
    let mut cursor = identity(root);
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
}
fn identity(root: &mut Directory) -> &mut Directory { root }
fn captured(root: &mut Directory) {
    let mut cursor = root;
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
    (|| cursor.entries.clear())();
}
fn overlap(root: &mut Directory) {
    let mut cursor = root;
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
    cursor.entries.insert(cursor.entries.len() as u32, Box::new(empty()));
}
fn moved(root: &mut Directory, make: Box<Directory>) {
    let mut cursor = root;
    cursor = cursor.entries.entry(1).or_insert_with(move || make);
}
fn reuse(root: &mut Directory) {
    let mut cursor = &mut *root;
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
    root.entries.clear();
}
fn escaping_value(root: &mut Directory) -> Option<Box<Directory>> {
    let mut cursor = root;
    cursor = cursor.entries.entry(1).or_insert_with(|| Box::new(empty()));
    cursor.entries.insert(1, Box::new(empty()))
}
"""


@unittest.skipUnless(installed(), "requires installed tools")
class BoxedMapCursor(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = "#![allow(dead_code)]\n" + source() + WRAPPERS + READ_REJECTIONS
            port, rows = translate_and_run(root, fixture, DRIVER)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            for name in ("Trie_find", "Trie__elements", "Autocomplete_find_words"):
                self.assertIsNone(todos[name], todos)
                row = next(r for r in report["functions"] if r["name"] == name)
                self.assertEqual(row["needs"], ["BaMapOrder_u32"])
            for name in ("escaped", "wrong_root", "side_effect", "borrowed", "mutable", "aliased",
                         "custom_collect"):
                self.assertIsNotNone(todos[name], name)
            with (port / "port.blood").open("a") as module:
                module.write(WITNESS + "service VisitCount { fn calls() -> u64; }\n")
            stride = len(QUERIES) + 1
            query_rows = iter(row for i, row in enumerate(rows) if i % stride)
            native(root, port, [*cases(rows[::stride]), *searches(query_rows)])
            self.assertIsNone(next(query_rows, None))

            # A node with children 'a' and 'b' must reject a short trace,
            # a duplicate and a foreign key before recursing.
            invalid = ["namespace baport"]
            for i, order in enumerate(([97], [97, 97], [97, 99])):
                invalid.append(f"""
layer Bad{i}: BaMapOrder_u32 {{
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{
        if members.len() == 2u64 {{ {order} }} else {{ [35] }}
    }}
}}
test "invalid order {i}" {{
    let auto = Autocomplete_default()
    store(mut auto, ["a", "b"])
    provide {{ Bad{i} }} {{ let ignored = Autocomplete_find_words(auto, "") }}
}}
""")
            (port / "bad_test.blood").write_text("\n".join(invalid))
            run = blood_test(port, root / "bad", "bad_test.blood")
            text = run.stdout + run.stderr
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0", text)
            self.assertIn("blood trap:", text)

    def test_writeback(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, EFFECTS + NEGATIVE, RUN)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            for name in ("escape", "alias", "computed", "captured", "overlap", "moved", "reuse", "escaping_value"):
                self.assertIsNotNone(todos[name], name)
            tests = []
            for early, row in zip(("true", "false"), rows, strict=True):
                trace, size = row.split()
                tests.append(f"""test "writeback {early}" {{
    let root = empty()
    let trace = 0u32
    write(mut root, mut trace, {early})
    write(mut root, mut trace, {early})
    assert trace == {trace}u32
    let child = match move root.entries.remove(1u32) {{
        .Some(boxed) => boxed.take(), .None => {{ assert false }}
    }}
    assert child.entries.len() == {size}u64
}}""")
            native(root, port, tests)


if __name__ == "__main__":
    unittest.main()
