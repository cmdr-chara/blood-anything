"""Pair a Rust iterator's exact key sequence with a shared map projection."""

import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_map_projection import literal, source
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed


WRAPPERS = """
pub fn directed(g: &DirectedGraph) -> Vec<(&String, &String, i32)> { g.edges() }
pub fn undirected(g: &UndirectedGraph) -> Vec<(&String, &String, i32)> { g.edges() }
"""
NEGATIVES = """
pub fn local() -> usize { DirectedGraph::new().edges().len() }
pub fn mutated(g: &mut DirectedGraph) -> usize {
    g.add_node("new");
    g.edges().len()
}
pub fn alias(g: &DirectedGraph) -> Vec<(&String, &String, i32)> {
    let other = g;
    other.edges()
}
pub fn indexed(g: &[DirectedGraph], i: usize) -> Vec<(&String, &String, i32)> { g[i].edges() }
pub fn callback(g: &DirectedGraph, f: fn(&String)) {
    for (a, _, _) in g.edges() { f(a) }
}
pub fn escape(g: &DirectedGraph) -> &String { g.edges()[0].0 }
pub fn plain(g: &DirectedGraph) -> Vec<(&String, &String, i32)> {
    let mut out = Vec::new();
    for (key, values) in g.adjacency_table() {
        for (v, w) in values { out.push((key, v, *w)); }
    }
    out
}
"""

# Fixed inputs, including duplicate arcs with distinct weights, a self-loop,
# isolated vertices and two distinct forms of the same accented letter.
EDGES = [("", "é", -7), ("é", "東京", 1), ("a", "a", 0),
         ("", "é", 99), ("é", "a", -1), ("東京", "é", 4)]
DRIVER = """
fn emit<G: Graph>() {
    let mut g = G::new();
    let inputs = EDGES;
    for n in 0..=(inputs.len() + 1) {
        if n == 1 { g.add_node("isolated"); }
        if n >= 2 { g.add_edge(inputs[n - 2]); }
        let keys = g.adjacency_table().keys().map(String::as_bytes).collect::<Vec<_>>();
        let edges = g.edges().into_iter().map(|(a,b,w)| (a.as_bytes(), b.as_bytes(), w)).collect::<Vec<_>>();
        println!("{:?}", (keys, edges));
    }
}
fn main() {
    emit::<DirectedGraph>();
    emit::<UndirectedGraph>();
}
""".replace("EDGES", "[" + ",".join(f"({literal(a)}, {literal(b)}, {w})" for a, b, w in EDGES) + "]")


def setup(graph, prefix, n, keys):
    steps = [f"let g = {prefix}{graph}_new()"]
    if n:
        steps.append(f'assert add_node<{graph}>(mut g, "isolated")')
    add = f"{prefix}UndirectedGraph_add_edge" if graph == "UndirectedGraph" else f"add_edge<{graph}>"
    for a, b, w in EDGES[:max(0, n - 1)]:
        steps.append(f"{add}(mut g, ({literal(a)}, {literal(b)}, {w}i32))")
    steps.append(f"let keys: Vec<str> = {literal(keys)}")
    steps.append("let input = (move g, move keys)")
    return steps


def cases(rows, prefix="", wrappers=False):
    count = len(EDGES) + 2
    assert len(rows) == 2 * count
    for i, graph in enumerate(("DirectedGraph", "UndirectedGraph")):
        calls = [f"edges<{graph}>"]
        if wrappers:
            calls.extend([f"edges__{graph}", "undirected" if i else "directed"])
        for call in calls:
            for n, line in enumerate(rows[count*i:count*(i+1)]):
                keys, expected = ast.literal_eval(line)
                body = setup(graph, prefix, n, [bytes(k).decode() for k in keys])
                body.extend([f"let out = {call}(input)", f"assert out.len() == {len(expected)}u64"])
                for j, (a, b, w) in enumerate(expected):
                    body.append(f"assert out[{j}].0 == {literal(bytes(a).decode())}")
                    body.append(f"assert out[{j}].1 == {literal(bytes(b).decode())}")
                    body.append(f"assert out[{j}].2 == {w}i32")
                body.append(f"assert input.0.adjacency_table.len() == {len(keys)}u64")
                yield f'test "order {call} {n}" {{\n' + "\n".join(body) + "\n}"


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned graph")
class MapEntries(unittest.TestCase):
    def test_edges(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVES, DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual({r["rust"] for r in meta["functions"] if r["todo"]},
                             {"local", "mutated", "alias", "indexed", "callback", "escape", "plain"})
            native(root, port, list(cases(rows, wrappers=True)))
            with (port / "port.blood").open("a") as module:
                steps = setup("DirectedGraph", "", 2, ["", "é", "é"])
                steps.append("let _ = directed(input)")
                module.write('\ntest "duplicate key" {\n' + "\n".join(steps) + "\n}\n")
            run = subprocess.run(
                ["blood", "test", "baport.duplicate key", "--engine", "native",
                 "--db", root / "invalid"], cwd=port, text=True, capture_output=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            result = run.stdout + run.stderr
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", result)
            self.assertIn("blood trap:", result)

    def test_effectful_getter(self):
        with tempfile.TemporaryDirectory() as directory:
            code = source().replace("&self.adjacency_table\n", 'println!("read"); &self.adjacency_table\n', 1)
            self.assertNotEqual(code, source())
            port, _ = translate_and_run(Path(directory), code + WRAPPERS, "fn main() {}")
            meta = json.loads((port / "translation.json").read_text())
            self.assertTrue({"Graph::edges", "directed", "undirected"}.issubset(
                {r["rust"] for r in meta["functions"] if r["todo"]}))


if __name__ == "__main__":
    unittest.main()
