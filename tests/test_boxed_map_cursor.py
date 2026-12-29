"""Compare recursive maps by exact edges and arity, independent of hash order."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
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
         ["ì", "ìa", "中", "中山", ""], ["x#y", "x", "x#"], ["a", "a#b", "a"]]
DRIVER = """
fn edges(node: &Trie) {
    print!("{} ", node.0.len());
    for (key, value) in &node.0 {
        print!("{} ", *key as u32);
        edges(value);
    }
}
fn main() {
    for words in [%s] {
        let mut a = Autocomplete::default();
        store(&mut a, words);
        edges(&a.trie);
        println!();
    }
}
""" % ", ".join("&" + json.dumps(words, ensure_ascii=False) + " as &[&str]" for words in WORDS)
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
            port, rows = translate_and_run(root, source() + WRAPPERS, DRIVER)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            for name in ("Trie_find", "Trie__elements", "Autocomplete_find_words"):
                self.assertIsNotNone(todos[name])
            with (port / "port.blood").open("a") as module:
                module.write(WITNESS)
            native(root, port, list(cases(rows)))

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
