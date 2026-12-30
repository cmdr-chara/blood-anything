"""Compare each graph operation with Rust by key and by exact neighbour sequence."""

import ast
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
        ["git", "show", f"{pin}:src/data_structures/graph.rs"], cwd=CHECKOUT, text=True,
    )


WRAPPERS = """
pub fn node(g: &mut DirectedGraph, s: &str) -> bool { g.add_node(s) }
pub fn directed(g: &mut DirectedGraph, a: &str, b: &str, n: i32) { g.add_edge((a,b,n)) }
pub fn undirected(g: &mut UndirectedGraph, a: &str, b: &str, n: i32) { g.add_edge((a,b,n)) }
"""

DRIVER = r"""
fn run<G: Graph>() {
    let mut g = G::new();
    let keys = ["", "a", "è", "東京", "isolated"];
    for (a,b,w) in [
        ("isolated", None, 0), ("isolated", None, 0),
        ("a", Some("è"), 3), ("a", Some("è"), 3), ("è", Some("a"), -7),
        ("a", None, 0), ("è", Some("è"), 1), ("", Some("東京"), i32::MAX),
        ("東京", Some("a"), 0), ("a", Some(""), -100), ("", Some(""), 0),
    ] {
        match b {
            None => println!("[{:?},null,0,{}]", a, g.add_node(a)),
            Some(b) => {
                g.add_edge((a,b,w));
                println!("[{:?},{:?},{},null]", a,b,w);
            }
        }
        let table = g.adjacency_table();
        let rows = keys.iter().filter_map(|&k| table.get(k).map(|v| (k,v))).collect::<Vec<_>>();
        assert_eq!(rows.len(), table.len());
        println!("{rows:?}");
    }
}
fn main() {
    run::<DirectedGraph>();
    run::<UndirectedGraph>();
}
"""


def literal(value):
    return json.dumps(value, ensure_ascii=False)


def cases(lines, prefix="", wrappers=False):
    data = [ast.literal_eval(line) if i % 2 else json.loads(line) for i, line in enumerate(lines)]
    assert len(data) == 44
    for i, graph in enumerate(("DirectedGraph", "UndirectedGraph")):
        actions = data[22*i:22*(i+1)]
        specialized = f"add_node__{prefix}{graph}"
        edge = prefix + "UndirectedGraph_add_edge" if i else f"add_edge<{graph}>"
        variants = [(f"add_node<{graph}>", edge), (specialized, edge)]
        if wrappers:
            if not i:
                variants[1] = (specialized, "add_edge__DirectedGraph")
            variants.append((specialized if i else "node", "undirected" if i else "directed"))
        for index, (add, link) in enumerate(variants):
            body = [f"let g = {prefix}{graph}_new()"]
            for (a, b, w, result), rows in zip(actions[::2], actions[1::2]):
                if b is None:
                    body.append(f"assert {add}(mut g, {literal(a)}) == {literal(result)}")
                else:
                    args = f"{literal(a)}, {literal(b)}, {w}i32"
                    if link not in ("directed", "undirected"):
                        args = "(" + args + ")"
                    body.append(f"{link}(mut g, {args})")
                body.append(f"assert g.adjacency_table.len() == {len(rows)}u64")
                for key, row in rows:
                    values = ", ".join(f"({literal(k)}, {n}i32)" for k, n in row)
                    body.append(
                        f"assert (try g.adjacency_table.get({literal(key)})).ok() == "
                        f"Option<Vec<(str, i32)>>.Some([{values}])"
                    )
            yield f'test "{graph} {index}" {{\n' + "\n".join(body) + "\n}"


EXTRA = """
use std::collections::HashMap;
type Table = HashMap<u32, Vec<u32>>;
pub fn change(m: &mut Table, k: u32, n: u32) {
    m.entry(k).and_modify(|v| { v.push(n); });
}
pub fn chain(m: &mut Table) { m.entry(1).and_modify(|v| v.push(2)).or_default(); }
pub fn escape(m: &mut Table) -> std::collections::hash_map::Entry<'_,u32,Vec<u32>> {
    m.entry(1).and_modify(|v| v.push(1))
}
pub fn capture(m: &mut Table, n: &mut u32) {
    m.entry(1).and_modify(|v| { *n += 1; v.push(*n); });
}
pub fn computed(m: &mut Table) { m.clone().entry(1).and_modify(|v| v.push(1)); }
pub fn custom(m: &mut HashMap<u32, Vec<u32>, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>) {
    m.entry(1).and_modify(|v| v.push(1));
}
pub fn alias(m: &mut Table) { let e = m.entry(1); e.and_modify(|v| v.push(1)); }
pub fn overlap(m: &mut Table, other: &mut Vec<u32>) {
    m.entry(1).and_modify(|v| { other.append(v); });
}
pub fn alias_row(m: &mut Table, alt: &mut Table, pick: bool) {
    let row = if pick { m } else { alt };
    row.entry(1).and_modify(|v| v.push(1));
}
pub fn reborrow(m: &mut Table) {
    let row = &mut *m;
    row.entry(3).and_modify(|v| v.push(1));
}
pub fn borrowed_keys(m: &mut HashMap<&str,Vec<u32>>) {
    m.entry("k").and_modify(|v| v.push(2));
}
pub fn order(m: &Table) -> Vec<u32> { m.keys().copied().collect() }
pub trait Access {
    fn table(&mut self) -> &mut Table;
    fn fill(&mut self) { self.table().insert(4, vec![5]); }
}
pub struct Record { a: Table, b: Table, switch: bool }
impl Access for Record {
    fn table(&mut self) -> &mut Table {
        self.switch = !self.switch;
        if self.switch { &mut self.a } else { &mut self.b }
    }
}
"""
TRACE = """
fn main() {
    let mut m = Table::from([(3, vec![11])]);
    for key in [0, 3, 3] {
        change(&mut m, key, 99);
        println!("[{},{},{:?}]", key, m.len(), m[&3]);
    }
    reborrow(&mut m);
    println!("{:?}", m[&3]);
}
"""


PROJECTION = """
use std::collections::HashMap;
type Table = HashMap<u32,Vec<u32>>;
pub struct Storage { data: Table }
pub trait Data {
    fn entries(&mut self) -> &mut Table;
    fn update(&mut self, key: u32, value: Option<u32>, effects: &mut Vec<u32>) -> Option<u32> {
        self.entries().insert({
            effects.push(1);
            key
        }, {
            effects.push(2);
            let item = value?;
            effects.push(3);
            vec![item]
        });
        Some(key)
    }
}
impl Data for Storage {
    fn entries(&mut self) -> &mut Table { &mut self.data }
}
pub fn record(s: &mut Storage, key: u32, value: Option<u32>, effects: &mut Vec<u32>) -> Option<u32> {
    s.update(key,value,effects)
}
"""
EFFECTS = """
fn main() {
    let mut s = Storage { data: Table::from([(7,vec![15])]) };
    let mut effects = vec![];
    for value in [None, Some(5), None, Some(3)] {
        let result = record(&mut s, 7, value, &mut effects);
        println!("[{},{},{:?},{:?}]", value.unwrap_or(0), result.unwrap_or(0), effects, s.data[&7]);
    }
}
"""


@unittest.skipUnless(installed(), "requires installed tools")
class MapProjection(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS, DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual([r["rust"] for r in meta["functions"] if r["todo"]],
                             [])
            native(root, port, list(cases(rows, wrappers=True)))

    def test_effects(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, PROJECTION, EFFECTS)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual([r for r in meta["functions"] + meta["instances"] if r["todo"]], [])
            probes = []
            for i, operation in enumerate(["update<Storage>", "update__Storage", "record"]):
                body = [
                    "let m = Map.new<u32, Vec<u32>>()",
                    "m.insert(7u32, [15u32])",
                    "let s = Storage { data: m }",
                    "let trace: Vec<u32> = []",
                ]
                for value, result, effects, row in map(json.loads, rows):
                    arg = f".Some({value}u32)" if value else ".None"
                    expected = f".Some({result}u32)" if result else ".None"
                    body += [
                        f"assert {operation}(mut s, 7u32, {arg}, mut trace) == Option<u32>{expected}",
                        f"assert trace == {effects}",
                        f"assert (try s.data.get(7u32)).ok() == Option<Vec<u32>>.Some({row})",
                    ]
                probes.append(f'test "effect {i}" {{\n' + "\n".join(body) + "\n}")
            native(root, port, probes)

    def test_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, EXTRA, TRACE)
            meta = json.loads((port / "translation.json").read_text())
            blocked = {r["rust"] for r in meta["functions"] if r["todo"]}
            expected = set("chain escape capture computed custom alias order Access::fill "
                           "overlap borrowed_keys alias_row".split())
            self.assertEqual(blocked, expected | {"<Record as Access>::table"})
            body = ["let m = Map.new<u32, Vec<u32>>()", "m.insert(3u32, [11u32])"]
            for key, size, row in map(json.loads, rows[:-1]):
                body += [
                    f"change(mut m, {key}u32, 99u32)",
                    f"assert m.len() == {size}u64",
                    f"assert (try m.get(3u32)).ok() == Option<Vec<u32>>.Some({row})",
                ]
            body += [
                "reborrow(mut m)",
                f"assert (try m.get(3u32)).ok() == Option<Vec<u32>>.Some({json.loads(rows[-1])})",
            ]
            native(root, port, ['test "entry" {\n' + "\n".join(body) + "\n}"])


if __name__ == "__main__":
    unittest.main()
