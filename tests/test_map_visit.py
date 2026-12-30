"""Replay the exact HashMap key order of the same Rust graph instance."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_map_projection import literal, source as graph
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, ROOT, TOOLCHAIN, installed


def translate_and_run(root, code, driver):
    path = root / "input.rs"
    path.write_text(code)
    port = root / "port"
    subprocess.run([*CLI, path, port, "--edition", "2021"], stdout=subprocess.DEVNULL, check=True)
    exe = root / "oracle"
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings",
                    "-", "-o", exe], text=True, input=code + driver, check=True)
    return port, subprocess.check_output([exe], text=True).splitlines()


def source():
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
    detect = subprocess.check_output(["git", "show", f"{pin}:src/graph/detect_cycle.rs"],
                                     cwd=CHECKOUT, text=True)
    return ("mod data_structures { pub mod graph {\n" + graph().split("#[cfg(test)]")[0]
            + "\n} pub use self::graph::{DirectedGraph, UndirectedGraph}; }\n"
            + detect.split("#[cfg(test)]")[0])


WRAPPERS = """
pub fn directed(g: &DirectedGraph) -> bool { g.detect_cycle_dfs() }
pub fn breadth(g: &UndirectedGraph) -> bool { g.detect_cycle_bfs() }
pub fn depth(g: &UndirectedGraph) -> bool { g.detect_cycle_dfs() }
pub fn first_blank<T: Copy>(g: &DirectedGraph) -> bool {
    let table = g.adjacency_table();
    for key in table.keys() { return key.is_empty(); }
    false
}
pub fn first(g: &DirectedGraph) -> bool { first_blank::<u32>(g) }
"""
NEGATIVE = """
pub fn local() -> bool {
    let g = DirectedGraph::new();
    g.detect_cycle_dfs()
}
pub fn mutable(g: &mut DirectedGraph) -> bool {
    g.add_node("new");
    g.detect_cycle_dfs()
}
pub fn indirect(g: &DirectedGraph) -> bool {
    let other = g;
    other.detect_cycle_dfs()
}
pub fn computed(g: &[DirectedGraph], i: usize) -> bool { g[i].detect_cycle_dfs() }
pub fn callback(g: &DirectedGraph, f: fn(&DirectedGraph) -> bool) -> bool { f(g) && directed(g) }
pub fn borrowed(g: &DirectedGraph) -> Option<&String> {
    let m = g.adjacency_table();
    for k in m.keys() { return Some(k); }
    None
}
pub fn built(g: &DirectedGraph) -> bool {
    let mut table = HashMap::new();
    table.insert(String::from("a"), 0);
    for k in table.keys() { return g.contains(k); }
    false
}
pub fn reassigned(g: &DirectedGraph) -> bool {
    let other = DirectedGraph::new();
    let mut alias = g.adjacency_table();
    if alias.is_empty() { alias = other.adjacency_table(); }
    for k in alias.keys() { return k.is_empty(); }
    false
}
pub fn another(g: &DirectedGraph) -> bool {
    let other = DirectedGraph::new();
    let table = other.adjacency_table();
    for k in table.keys() { return k.is_empty(); }
    g.contains("")
}
pub struct Data { map: HashMap<String,u32> }
impl Data {
    pub fn observe(&self) -> &HashMap<String,u32> { println!("effect"); &self.map }
}
pub fn effect(g: &Data) -> bool {
    let table = g.observe();
    for k in table.keys() { return k.is_empty(); }
    false
}
"""
EDGES = [("", "é"), ("é", "x"), ("a", "b"), ("x", ""), ("a", "b"), ("b", "b"), ("z", "x")]
GRAPHS = [(EDGES[:n], False) for n in range(len(EDGES) + 1)] + [
    ([], True),
    ([("a", "a")], False),
    ([("a", "b")] * 2, False),
    ([("a", "b"), ("b", "a")], True),
]


def samples():
    for graph in ("DirectedGraph", "UndirectedGraph"):
        for edges, isolated in GRAPHS:
            yield graph, edges, isolated


def driver():
    steps = ["fn main() {"]
    for graph, edges, isolated in samples():
        steps.append(f"let mut g = {graph}::new();")
        for a, b in edges:
            steps.append(f"g.add_edge(({literal(a)}, {literal(b)}, 1));")
        if isolated:
            steps.append('g.add_node("isolated");')
        steps.append("let order: Vec<_> = g.adjacency_table().keys().collect();")
        if graph == "DirectedGraph":
            steps.append('println!("[{order:?},{}]", g.detect_cycle_dfs());')
        else:
            steps.append('println!("[{order:?},{},{}]", g.detect_cycle_dfs(), g.detect_cycle_bfs());')
    return "\n".join(steps + ["}"])


ORDER = """
fn main() {
    let mut observed = HashSet::new();
    for _ in 0..256 {
        let mut g = DirectedGraph::new();
        g.add_edge(("", "é", 1));
        let order: Vec<_> = g.adjacency_table().keys().collect();
        let result = first(&g);
        if observed.insert(result) { println!("[{order:?},{result}]"); }
        if observed.len() == 2 { return; }
    }
    panic!("missing order");
}
"""


def setup(graph, edges, isolated, keys):
    add = ("add_edge<DirectedGraph>" if graph == "DirectedGraph"
           else "data_structures__graph__UndirectedGraph_add_edge")
    steps = [f"let g = data_structures__graph__{graph}_new()"]
    for a, b in edges:
        steps.append(f"{add}(mut g, ({literal(a)}, {literal(b)}, 1i32))")
    if isolated:
        steps.append(f'assert add_node<{graph}>(mut g, "isolated")')
    steps.append(f"let order: Vec<str> = {literal(keys)}")
    steps.append("let input = (move g, move order)")
    return steps


def cases(rows, wrappers=False):
    for i, (sample, line) in enumerate(zip(samples(), rows, strict=True)):
        graph, edges, isolated = sample
        keys, *expected = json.loads(line)
        steps = setup(graph, edges, isolated, keys)
        methods = {"dfs": "directed"} if graph == "DirectedGraph" else {"dfs": "depth", "bfs": "breadth"}
        for (method, wrapper), value in zip(methods.items(), expected, strict=True):
            steps.append(f"assert data_structures__graph__{graph}_detect_cycle_{method}(input) == {literal(value)}")
            if wrappers:
                steps.append(f"assert {wrapper}(input) == {literal(value)}")
        yield f'test "graph visits {i}" {{\n' + "\n".join(steps) + "\n}"


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned graph")
class MapVisit(unittest.TestCase):
    def test_graph(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, driver())
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual({r["rust"] for r in meta["functions"] if r["todo"]},
                             {"<data_structures::graph::DirectedGraph as DetectCycle>::detect_cycle_bfs",
                              "local", "mutable", "indirect", "computed", "reassigned", "another", "effect",
                              "callback", "borrowed", "built"})
            native(root, port, list(cases(rows, wrappers=True)))

    def test_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS, ORDER)
            self.assertEqual({json.loads(line)[1] for line in rows}, {False, True})
            tests = []
            for line in rows:
                keys, expected = json.loads(line)
                for call in ("first_blank<u32>", "first_blank__u32", "first"):
                    body = setup("DirectedGraph", *GRAPHS[1], keys) + [f"assert {call}(input) == {literal(expected)}"]
                    tests.append(f'test "first {len(tests)}" {{\n' + "\n".join(body) + "\n}")
            native(root, port, tests)
            # All three failures must precede the return on the first key.
            with (port / "port.blood").open("a") as module:
                for i, keys in enumerate([[""], ["", ""], ["", "unknown"]]):
                    body = setup("DirectedGraph", *GRAPHS[1], keys) + ["let _ = first(input)"]
                    module.write(f'\ntest "invalid order {i}" {{\n' + "\n".join(body) + "\n}\n")
            for i in range(3):
                run = subprocess.run(
                    ["blood", "test", f"baport.invalid order {i}", "--engine", "native",
                     "--db", root / f"invalid{i}"], cwd=port, text=True, capture_output=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                result = run.stdout + run.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", result)
                self.assertIn("blood trap:", result)


if __name__ == "__main__":
    unittest.main()
