"""Shared String keys collected by membership, without an iteration-order oracle."""

import json
from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_map_projection import source, literal
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed


WRAPPERS = """
pub fn directed(g: &DirectedGraph) -> HashSet<&String> { g.nodes() }
pub fn undirected(g: &UndirectedGraph) -> HashSet<&String> { g.nodes() }
"""

DRIVER = """
fn run<G: Graph>() {
    let mut g = G::new();
    for key in [None, Some(""), Some("é"), Some("東京"), Some("é"), Some("é")] {
        if let Some(k) = key { g.add_node(k); }
        let nodes = g.nodes();
        let visible = ["", "é", "東京", "é", "unknown"].into_iter()
            .map(|s| nodes.contains(&s.to_string())).collect::<Vec<_>>();
        assert_eq!(visible.iter().filter(|&&v| v).count(), nodes.len());
        println!("{visible:?}");
    }
}
fn main() {
    run::<DirectedGraph>();
    run::<UndirectedGraph>();
}
"""


def cases(lines, prefix="", wrappers=False):
    assert len(lines) == 12
    for i, graph in enumerate(("DirectedGraph", "UndirectedGraph")):
        operations = [f"nodes<{graph}>"]
        if wrappers:
            operations.extend([f"nodes__{graph}", "undirected" if i else "directed"])
        for operation in operations:
            body = [f"let g = {prefix}{graph}_new()"]
            keys = [None, "", "é", "東京", "é", "é"]
            for j, key in enumerate(keys):
                if key is not None:
                    body.append(f"let inserted{j} = add_node<{graph}>(mut g, {literal(key)})")
                expected = json.loads(lines[6*i+j])
                body.append(f"let s{j} = {operation}(g)")
                body.append(f"assert s{j}.len() == {sum(expected)}u64")
                for k, found in zip(keys[1:-1] + ["unknown"], expected, strict=True):
                    body.append(f"assert s{j}.contains({literal(k)}) == {literal(found)}")
                body.append(f"assert g.adjacency_table.len() == {sum(expected)}u64")
            yield f'test "keys {operation}" {{\n' + "\n".join(body) + "\n}"


BOUNDARY = """
use std::collections::{HashMap,HashSet};
type Table = HashMap<String,u32>;
pub fn keys(m: &Table) -> HashSet<&String> { m.keys().collect() }
pub fn sequence(m: &Table) -> Vec<&String> { m.keys().collect() }
pub fn first(m: &Table) -> HashSet<&String> { m.keys().take(1).collect() }
pub fn convert(m: &Table) -> HashSet<&str> { m.keys().map(|s| s.as_str()).collect() }
pub fn custom(m: &HashMap<String,u32,std::hash::BuildHasherDefault<std::hash::DefaultHasher>>)
    -> HashSet<&String> { m.keys().collect() }
pub fn observe(m: &Table) -> Vec<String> { keys(m).into_iter().cloned().collect() }
pub fn effects<'a>(m: &'a Table, count: &mut u32) -> HashSet<&'a String> {
    { *count += 1; m }.keys().collect()
}
"""
TRACE = """
fn main() {
    let m = Table::from([("x".into(), 4), ("y".into(), 0)]);
    let mut count = 0;
    let result = effects(&m, &mut count);
    assert_eq!(result,keys(&m));
    println!("[{count},{},{},{}]", result.len(), result.contains(&"x".to_string()), result.contains(&"y".to_string()));
}
"""


@unittest.skipUnless(installed(), "requires installed tools")
class MapKeySet(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS, DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual([r["rust"] for r in meta["functions"] if r["todo"]], [])
            native(root, port, list(cases(rows, wrappers=True)))

    def test_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, BOUNDARY, TRACE)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual({r["rust"] for r in meta["functions"] if r["todo"]},
                             {"sequence", "first", "convert", "custom", "observe"})
            count, size, x, y = json.loads(rows[0])
            native(root, port, [f"""test "single evaluation" {{
    let m = Map.new<str,u32>()
    m.insert("x", 4u32)
    m.insert("y", 0u32)
    let n = 0u32
    let s = effects(m, mut n)
    assert n == {count}u32
    assert s.len() == {size}u64
    assert s.contains("x") == {literal(x)}
    assert s.contains("y") == {literal(y)}
    assert keys(m).len() == {size}u64
}}"""])


if __name__ == "__main__":
    unittest.main()
