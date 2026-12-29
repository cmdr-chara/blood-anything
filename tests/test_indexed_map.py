"""Differential checks for recursive maps, affine inputs and memoized search."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import ROOT, installed


def source():
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]

    def pinned(path):
        return subprocess.check_output(
            ["git", "show", f"{pin}:src/{path}.rs"], cwd=CHECKOUT, text=True,
        )

    return pinned("data_structures/trie") + pinned("dynamic_programming/word_break").replace(
        "use crate::data_structures::Trie;", ""
    )


WRAPPERS = """
pub fn create() -> Trie<char, bool> { Trie::new() }
pub fn put(t: &mut Trie<char, bool>, word: &str, val: bool) {
    t.insert(word.chars(), val)
}
pub fn read(t: &Trie<char, bool>, word: &str) -> Option<bool> {
    t.get(word.chars()).copied()
}
"""
WRITES = [("", False), ("ab", True), ("a", False), ("ac", True), ("ab", False),
          ("è", True), ("è中", False), ("中", True), ("", True)]
QUERIES = ["", "a", "ab", "abc", "ac", "è", "è中", "中", "missing"]
SPLITS = [
    ("", [], 0), ("applepenapple", ["apple", "pen"], 0),
    ("catsandog", ["cats", "dog", "sand", "and", "cat"], 0),
    ("cars", ["car", "ca", "rs"], 0), ("a", [], 0),
    ("a", ["a", "a", ""], 0), ("xxabcd", ["a", "abc", "b", "cd"], 2),
    ("a" * 15 + "b", ["a", "aa", "aaa"], 0),
    ("pineapplepenapple", ["apple", "pen", "applepen", "pine", "pineapple"], 0),
    ("abc" * 1000, ["a", "ab", "abc"], 0), ("x" * 1000, ["a", "ab", "abc"], 0),
]


def literal(value):
    return json.dumps(value, ensure_ascii=False)


DRIVER = """
fn main() {
    let mut trie = create();
    for (word, value) in [%s] {
        put(&mut trie, word, value);
        for q in %s {
            let mut calls = 0;
            let mut chars = q.chars();
            let result = trie.get(std::iter::from_fn(|| { calls += 1; chars.next() }));
            assert_eq!(result.copied(), read(&trie, q));
            println!("{result:?} {calls}");
        }
    }
    for (s, words, start) in [%s] {
        let mut t = create();
        for w in words { put(&mut t, w, true); }
        let mut memo = vec![None; s.len()+1];
        let result = search(&t, s, start, &mut memo);
        let states: String = memo.iter().map(|x| match x {
            None => '-', Some(true) => '1', Some(false) => '0'
        }).collect();
        println!("{} {result} {states}", word_break(s, words));
    }
    std::panic::set_hook(Box::new(|_| {}));
    assert!(std::panic::catch_unwind(|| word_break("è", &["è"])).is_err());
}
""" % (", ".join(f"({literal(w)}, {literal(v)})" for w, v in WRITES), literal(QUERIES),
       ", ".join(f"({literal(s)}, &{literal(words)} as &[&str], {start})"
                 for s, words, start in SPLITS))

# The input owns a vector and cannot implement Copy. A probe past the
# first absent edge fails even when the eventual result would still be None.
WITNESS = """
pub struct ProbeInput { keys: Vec<u32>, pos: u64, limit: u64 }
impl BaTrait_std_iter_Iterator<u32> for ProbeInput {}
impl BaTrait_std_iter_IntoIterator<u32, ProbeInput> for ProbeInput {
    fn into_iter(move arg0: ProbeInput) -> ProbeInput { arg0 }
    fn into_iter_next(mut arg0: ProbeInput) -> Option<u32> {
        assert arg0.pos < arg0.limit
        if arg0.pos >= arg0.keys.len() { return Option<u32>.None }
        let val = arg0.keys[arg0.pos]
        arg0.pos += 1u64
        Option<u32>.Some(val)
    }
}
"""


def probe(word, calls):
    keys = ", ".join(f"{ord(c)}u32" for c in word)
    return f"ProbeInput {{ keys: [{keys}], pos: 0u64, limit: {calls}u64 }}"


def cases(rows, prefix=""):
    name = prefix + "Trie_Key__Type__"
    generic = "<u32, bool, ProbeInput, ProbeInput>"
    concrete = "__char_bool_std__str__Chars____"
    values = iter(rows)
    for index in range(len(WRITES)):
        expected = [next(values).split() for _ in QUERIES]
        for variant in range(2 if prefix else 3):
            ctor = [name + "new<u32, bool>", name + "new__char_bool", "create"][variant]
            steps = [f"let t = {ctor}()"]
            for w, v in WRITES[:index + 1]:
                steps.append([
                    f"{name}insert{generic}(mut t, {probe(w, len(w)+1)}, {literal(v)})",
                    f"{name}insert{concrete}(mut t, ({literal(w)}, 0u64), {literal(v)})",
                    f"put(mut t, {literal(w)}, {literal(v)})",
                ][variant])
            for query, (result, calls) in zip(QUERIES, expected, strict=True):
                get = [
                    f"{name}get{generic}(t, {probe(query, calls)})",
                    f"{name}get{concrete}(t, ({literal(query)}, 0u64))",
                    f"read(t, {literal(query)})",
                ][variant]
                steps.append(f"assert {get} == Option<bool>.{result}")
            yield 'test "map %d %d" {\n%s\n}' % (index, variant, "\n".join(steps))
    for index, (s, words, start) in enumerate(SPLITS):
        result, found, states = next(values).split()
        steps = [f"assert word_break({literal(s)}, {literal(words)}) == {result}"]
        if len(s) < 100:
            steps.append(f"let t = {name}new__char_bool()")
            for word in words:
                steps.append(f"{name}insert{concrete}(mut t, ({literal(word)}, 0u64), true)")
            slots = ", ".join(["Option<bool>.None"] * len(states))
            steps.append(f"let memo: Vec<Option<bool>> = [{slots}]")
            call = f"search(t, {literal(s)}, {start}u64, mut memo)"
            steps.append(f"assert {call} == {found}")
            for i, state in enumerate(states):
                value = {"-": "None", "0": "Some(false)", "1": "Some(true)"}[state]
                steps.append(f"assert memo[{i}u64] == Option<bool>.{value}")
            steps.append(f"assert {call} == {found}")
        yield 'test "split %d" {\n%s\n}' % (index, "\n".join(steps))
    assert next(values, None) is None


NEGATIVE = """
#![allow(dead_code, unused_assignments, unused_mut)]
use std::collections::HashMap;
#[derive(Default)]
struct Cell<K, V> { next: HashMap<K, Cell<K, V>>, data: Option<V> }
struct Book { top: Cell<u32, u32> }
fn fresh() -> Book { Book { top: Cell::default() } }
fn effect(t: &mut Book, key: u32, trace: &mut u32, early: bool) {
    let mut slot = &mut t.top;
    slot = slot.next.entry(key).or_default();
    *trace += 1;
    if early { return; }
    slot.data = Some({ *trace *= 3; *trace });
}
fn observe(t: &Book, key: u32) -> Option<&u32> {
    let mut slot = &t.top;
    slot = slot.next.get(&key)?;
    slot.data.as_ref()
}
fn escape(t: &mut Book) -> &mut Cell<u32, u32> {
    let mut slot = &mut t.top;
    slot = slot.next.entry(1).or_default();
    slot
}
fn alias(t: &mut Book) {
    let mut slot = &mut t.top;
    let alias = &mut slot.next;
    alias.clear();
    slot.data = Some(1)
}
fn identity(t: &mut Book) -> &mut Book { t }
fn computed(t: &mut Book) {
    let mut slot = &mut identity(t).top;
    slot.data = Some(1)
}
fn overlap(t: &mut Book) {
    let mut slot = &mut t.top;
    slot.data = Some(slot.next.len() as u32)
}
fn exposed(t: &Book) -> Option<u32> { t.top.data }
fn destructure(t: &Book) -> Option<u32> {
    let Cell { data, .. } = &t.top;
    *data
}
fn capture(t: &mut Book) {
    let mut slot = &mut t.top;
    (|| slot.next.clear())();
    slot.data = Some(1)
}
fn redirect(t: &mut Book, other: &mut Book) {
    let mut slot = &mut t.top;
    slot = &mut other.top;
    slot.data = Some(1)
}
fn converted(t: &mut Book, k: u16) {
    let mut slot = &mut t.top;
    slot = slot.next.entry(k.into()).or_default();
    slot.data = Some(1)
}
#[derive(Default, Hash, Eq, PartialEq)]
struct Token(u32);
impl Drop for Token { fn drop(&mut self) { println!("token"); } }
struct File { top: Cell<Token, u32> }
fn dropped_key(t: &mut File, k: Token) {
    let mut slot = &mut t.top;
    slot = slot.next.entry(k).or_default();
    slot.data = Some(1)
}
struct Branch<K,V> { next: HashMap<K, Branch<K,V>>, data: Option<V> }
impl<K,V> Default for Branch<K,V> {
    fn default() -> Self { panic!("observable default") }
}
struct Shelf { top: Branch<u32,u32> }
fn custom(t: &mut Shelf, k: u32) {
    let mut slot = &mut t.top;
    slot = slot.next.entry(k).or_default();
    slot.data = Some(1)
}
"""
TRACE = """
fn main() {
    let mut t = fresh();
    let mut trace = 0;
    for early in [true, false, false] {
        effect(&mut t, 5, &mut trace, early);
        println!("{} {:?} {}", trace, observe(&t, 5), t.top.next.len());
    }
}
"""


@unittest.skipUnless(installed(), "requires installed tools")
class IndexedMap(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS, DRIVER)
            with (port / "port.blood").open("a") as module:
                module.write(WITNESS)
            native(root, port, list(cases(rows)))
            # Rust also traps on the first non-boundary byte in search.
            with (port / "port.blood").open("a") as module:
                module.write('\ntest "boundary" { assert word_break("è", ["è"]) }\n')
            run = subprocess.run(
                ["blood", "test", "baport.boundary", "--engine", "native", "--db", root / "panic"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertIn("utf8_boundary", output)
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)

    def test_safety(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, NEGATIVE, TRACE)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            for name in ("escape", "alias", "computed", "overlap", "exposed", "destructure",
                         "capture", "redirect", "converted", "custom", "dropped_key"):
                self.assertIsNotNone(todos[name], name)
            steps = ["let t = fresh()", "let trace = 0u32"]
            for early, row in zip(("true", "false", "false"), rows, strict=True):
                trace, value, size = row.split()
                steps += [f"effect(mut t, 5u32, mut trace, {early})",
                          f"assert trace == {trace}u32",
                          f"assert observe(t, 5u32) == Option<u32>.{value}",
                          f"assert t.top.next[0u64].len() == {size}u64"]
            native(root, port, ['test "effects" {\n' + "\n".join(steps) + "\n}"])


if __name__ == "__main__":
    unittest.main()
