"""Descend mutably through ordered maps and compare the whole tree with Rust."""

import json
import os
from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_typed import installed

SOURCE = r"""
#![allow(dead_code, unused_assignments)]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Dir { trie: BTreeMap<PathBuf, Dir> }
#[derive(Default)]
pub struct Node { next: BTreeMap<u32, Node>, end: bool, hits: u32 }

pub fn insert(root: &mut Dir, path: &Path) {
    let mut cur = root;
    for part in path.iter() {
        cur = cur.trie.entry(PathBuf::from(part)).or_insert_with(Dir::default);
    }
}
pub fn whole(root: &mut Dir, path: &str) {
    let mut cur = root;
    cur = cur.trie.entry(PathBuf::from(path)).or_default();
}
pub fn add(root: &mut Node, word: &[u32], stop: u32) -> u32 {
    let mut cur = root;
    let mut depth = 0;
    for &c in word {
        if c == stop { return depth; }
        cur = cur.next.entry(c).or_insert_with(|| { depth += 100; Node::default() });
        cur.hits += 1;
        depth += 1;
    }
    cur.end = true;
    depth + cur.hits
}
pub fn eager(root: &mut Node, trace: &mut u32) {
    let mut cur = root;
    cur = cur.next.entry({ *trace = *trace * 10 + 1; 7 })
        .or_insert({ *trace = *trace * 10 + 2; Node { next: BTreeMap::new(), end: true, hits: 5 } });
    cur.hits += 1;
}
"""
NEGATIVE = r"""
pub fn escape(root: &mut Node) -> &mut Node {
    let mut cur = root;
    cur = cur.next.entry(1).or_default();
    cur
}
pub fn kept(root: &mut Node) -> u32 {
    let mut cur = root;
    let old = &mut cur.hits;
    cur = cur.next.entry(1).or_default();
    *old += 1;
    cur.hits
}
pub fn seen(root: &mut Node) -> u32 {
    let mut cur = root;
    let old = &cur.hits;
    cur = cur.next.entry(1).or_default();
    cur.hits + *old
}
pub fn reuse(root: &mut Node) {
    let mut cur = &mut *root;
    cur = cur.next.entry(1).or_default();
    cur.end = true;
    root.hits += 1;
}
#[derive(Default)]
pub struct Loud { next: BTreeMap<u32, Loud> }
impl Drop for Loud { fn drop(&mut self) { println!("drop"); } }
pub fn loud(root: &mut Loud) {
    let mut cur = root;
    cur = cur.next.entry(1).or_default();
}
"""
PATHS = ["", "a/b/c", "a//b/./d", "./a/b", "/etc/x", "/", "../x", "a-b/c", "a/z", "b", "é/ì"]
WHOLE = ["a/b", "a-b", "a//b/", "a", "/a", ".", "..", "./a", "a/./b", "", "a.b", "a/b/c"]
# Exercise actual Windows prefix, separator and normalized equality semantics
# against the same Rust oracle instead of substituting POSIX expectations.
if os.name == "nt":
    PATHS += [r"C:\a\b", "c:/a/./b", "C:a", r"\a\b",
              r"\\server\share\a", r"\\?\C:\a\.\b", r"\\.\COM42",
              "//server/share/a", r"\\?\UNC\server\share\a", r"\\?\cat_pics\a/b"]
    WHOLE += ["c:/a", r"C:\a", "C:a", "C:./a", r"\a", "/a", r"\\server\share",
              "//server/share/", r"\\?\C:\a", r"\\?\C:\a\.", r"\\.\COM42"]
WORDS = [([], 0), ([3, 1, 2], 0), ([3, 1], 0), ([3, 1, 9, 4], 9), ([2], 0), ([3, 1, 2], 0)]
RUN = r"""
fn dir(d: &Dir) {
    print!("{} ", d.trie.len());
    for (k, v) in &d.trie {
        let b = k.as_os_str().as_encoded_bytes();
        print!("{} ", b.len());
        for x in b { print!("{} ", x); }
        dir(v);
    }
}
fn node(n: &Node) {
    print!("{} {} {} ", n.end as u32, n.hits, n.next.len());
    for (k, v) in &n.next { print!("{} ", k); node(v); }
}
fn main() {
    let mut d = Dir::default();
    for p in PATHS { insert(&mut d, Path::new(p)); }
    dir(&d); println!();
    let mut d = Dir::default();
    for p in WHOLE { whole(&mut d, p); }
    dir(&d); println!();
    let mut n = Node::default();
    let mut out = vec![];
    for (w, s) in WORDS { out.push(add(&mut n, w, *s)); }
    for o in &out { print!("{} ", o); } println!();
    node(&n); println!();
    let mut n = Node::default(); let mut t = 0;
    eager(&mut n, &mut t); eager(&mut n, &mut t);
    println!("{}", t); node(&n); println!();
}
"""


def dir_checks(row):
    values, checks = iter(map(int, row.split())), []

    def walk(place):
        count = next(values)
        checks.append(f"assert {place}.trie.len() == {count}u64")
        for i in range(count):
            size = next(values)
            checks.append(f"assert {place}.trie[{i}].0.encoded.len() == {size}u64")
            checks.extend(f"assert {place}.trie[{i}].0.encoded[{j}] == {next(values)}u8" for j in range(size))
            walk(f"{place}.trie[{i}].1")

    walk("root")
    assert next(values, None) is None
    return "\n".join(checks)


def node_checks(row):
    values, checks = iter(map(int, row.split())), []

    def walk(place):
        end, hits, count = next(values), next(values), next(values)
        checks.extend([f"assert {place}.end == {'true' if end else 'false'}", f"assert {place}.hits == {hits}u32",
                       f"assert {place}.next.len() == {count}u64"])
        for i in range(count):
            checks.append(f"assert {place}.next[{i}].0 == {next(values)}u32")
            walk(f"{place}.next[{i}].1")

    walk("root")
    return "\n".join(checks)


@unittest.skipUnless(installed(), "requires installed tools")
class TreeCursor(unittest.TestCase):
    def test_descent(self):
        run = "const PATHS: &[&str] = &%s;\nconst WHOLE: &[&str] = &%s;\nconst WORDS: &[(&[u32], u32)] = &[%s];\n" % (
            json.dumps(PATHS, ensure_ascii=False), json.dumps(WHOLE), ", ".join(f"(&{w}, {s})" for w, s in WORDS))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, SOURCE + NEGATIVE, run + RUN)
            todos = {row["name"]: row["todo"] for row in
                     json.loads((port / "translation.json").read_text())["functions"]}
            for name in ("escape", "kept", "seen", "reuse", "loud"):
                self.assertIsNotNone(todos[name], name)
            for name in ("insert", "whole", "add", "eager"):
                self.assertIsNone(todos[name], name)
            encoded = lambda p: "{ let t: [u8] = %s\n t.to_vec() }" % json.dumps(p, ensure_ascii=False)
            new = "Node { next: [], end: false, hits: 0 }"
            adds = "\n".join(
                f"assert add(mut root, [{', '.join(f'{c}u32' for c in w)}], {s}u32) == {got}u32" if w else
                f"let none: Vec<u32> = []\nassert add(mut root, none[..], {s}u32) == {got}u32"
                for (w, s), got in zip(WORDS, rows[2].split(), strict=True))
            native(root, port, [
                'test "components" {\nlet root = Dir { trie: [] }\n' + "\n".join(
                    f"insert(mut root, Ext_std__path__Path {{ encoded: {encoded(p)} }})" for p in PATHS)
                + "\n" + dir_checks(rows[0]) + "\n}",
                'test "path order" {\nlet root = Dir { trie: [] }\n' + "\n".join(
                    f"whole(mut root, {json.dumps(p)})" for p in WHOLE) + "\n" + dir_checks(rows[1]) + "\n}",
                f'test "words" {{\nlet root = {new}\n{adds}\n{node_checks(rows[3])}\n}}',
                f'test "eager value" {{\nlet root = {new}\nlet trace = 0u32\neager(mut root, mut trace)\n'
                f'eager(mut root, mut trace)\nassert trace == {rows[4]}u32\n{node_checks(rows[5])}\n}}',
            ])


if __name__ == "__main__":
    unittest.main()
