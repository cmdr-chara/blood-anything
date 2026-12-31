"""Replay observed Rust traversals of locally constructed hash maps."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_map_projection import source as graph_source
from test_quicksort3_rand_range import blood_test
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, TOOLCHAIN, installed


def compare(root, source, instrumented):
    # Only the Rust oracle sees the trace code.
    rust = root / "input.rs"
    rust.write_text(source)
    port = root / "port"
    subprocess.run([*CLI, "--edition", "2021", rust, port], check=True, stdout=subprocess.DEVNULL)
    report = json.loads((port / "translation.json").read_text())
    exe = root / "oracle"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
        input=instrumented, text=True, check=True,
    )
    rows = subprocess.check_output([exe], text=True).splitlines()
    return port, {r["name"]: r for r in report["functions"]}, list(map(json.loads, rows))


def layer(i, dense, order):
    # The host encodes a permutation of the key slots, never the result.
    positions = [dense.index(key) for key in order]
    return f"""
layer Visit{i}: BaHashVisit {{
    fn snapshot(size: u64) -> Vec<u64> {{
        assert size == {len(dense)}u64
        {positions}
    }}
}}"""


EXCLUDED = """
pub fn parameter(map: &mut HashMap<i32, usize>) -> Vec<i32> {
    let mut keys = vec![];
    for (k, _) in &*map { keys.push(*k); }
    keys
}
pub fn owned(map: HashMap<i32, usize>) -> Vec<i32> {
    let mut keys = vec![];
    for (k, _) in &map { keys.push(*k); }
    keys
}
pub fn custom() -> Vec<i32> {
    use std::hash::{BuildHasherDefault, DefaultHasher};
    let mut map: HashMap<i32, usize, BuildHasherDefault<DefaultHasher>> = HashMap::default();
    map.insert(1, 0);
    map.iter().map(|(k, _)| *k).collect()
}
"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").is_file(), "requires pinned TheAlgorithms")
class LocalHashOrder(unittest.TestCase):
    def test_topological_sort(self):
        source = (CHECKOUT / "src/graph/topological_sort.rs").read_text()
        graphs = [[], [(0, 0)], [(4, 3), (3, 4)], [(1, 2), (1, 2), (2, 3)],
                  [(9, 1), (6, 3), (7, 3), (2, 1), (3, 0), (1, 0)]]
        instrumented = source.replace("Hash + Eq + Copy", "Hash + Eq + Copy + std::fmt::Debug")
        instrumented = instrumented.replace(
            "let mut no_incoming_edges_q", """
    println!("{:?}", incoming_edges_count.keys().collect::<Vec<_>>());
    let mut no_incoming_edges_q""", 1)
        instrumented += """
fn main() {
    for edges in [""" + ", ".join(f"vec!{edges}" for edges in graphs) + """] {
        let sorted = topological_sort(&edges);
        println!("{}", sorted.is_ok());
        println!("{:?}", sorted.unwrap_or_default());
    }
}"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, functions, rows = compare(root, source + EXCLUDED, instrumented)
            for excluded in ("owned", "parameter", "custom"):
                self.assertIsNotNone(functions[excluded]["todo"], excluded)
            sort = functions["topological_sort"]
            self.assertIsNone(sort["todo"])
            self.assertEqual(sort["needs"], ["BaHashVisit"])
            cases = []
            for i, edges in enumerate(graphs):
                order, ok, sorted_nodes = rows[3*i:3*i+3]
                dense = list(dict.fromkeys(k for edge in edges for k in edge))
                expected = f".Some({sorted_nodes})" if ok else ".None"
                cases.append(layer(i, dense, order) + f"""
test "queue order and repeated edges {i}" {{
    let edges: Vec<(i32, i32)> = {edges}
    provide {{ Visit{i} }} {{
        let got = (try topological_sort<i32>(edges)).ok()
        assert got == Option<Vec<i32>>{expected}
    }}
}}""")
            native(root, port, cases)

            bad = ["namespace baport"]
            for i, order in enumerate(([0], [1, 1], [1, 2])):
                bad.append(f"""
layer Invalid{i}: BaHashVisit {{
    fn snapshot(size: u64) -> Vec<u64> {{ {order} }}
}}
test "invalid permutation {i}" {{
    let edges: Vec<(i32, i32)> = [(1, 2)]
    provide {{ Invalid{i} }} {{ let result = (try topological_sort<i32>(edges)).ok() }}
}}""")
            (port / "bad_test.blood").write_text("\n".join(bad))
            run = blood_test(port, root / "bad", "bad_test.blood")
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0", run.stdout + run.stderr)
            self.assertIn("blood trap:", run.stdout + run.stderr)

    def test_degree_filter(self):
        graph = graph_source()
        detect = (CHECKOUT / "src/graph/detect_cycle.rs").read_text()
        source = """
pub mod data_structures {
    pub use graph::{DirectedGraph, UndirectedGraph};
    pub mod graph {
""" + graph + "\n    }\n}\n" + detect
        instrumented = source.replace(
            "let mut queue: VecDeque<&String> = in_degree", """
        println!("{:?}", self.adjacency_table().keys().collect::<Vec<_>>());
        println!("{:?}", in_degree.keys().collect::<Vec<_>>());
        let mut queue: VecDeque<&String> = in_degree""", 1)
        graphs = [[], [(0, 0)], [(4, 3), (3, 4)], [(1, 2), (1, 2), (2, 3)],
                  [(9, 1), (6, 3), (7, 3), (2, 1), (3, 0), (1, 0)]]
        instrumented += """
fn main() {
    for edges in [""" + ", ".join(f"vec!{edges}" for edges in graphs) + """] {
        let mut graph = DirectedGraph::new();
        graph.add_node("isolated");
        for (u, v) in edges {
            graph.add_edge((&u.to_string(), &v.to_string(), 0));
        }
        println!("{}", graph.detect_cycle_bfs());
    }
}"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, functions, rows = compare(root, source, instrumented)
            bfs = next(r for r in functions.values() if r["name"].endswith("DirectedGraph_detect_cycle_bfs"))
            self.assertIsNone(bfs["todo"])
            self.assertEqual(set(bfs["needs"]), {"BaHashVisit", "BaMapOrder_str"})
            cases = []
            for i, edges in enumerate(graphs):
                keys, order, cycle = rows[3*i:3*i+3]
                values = {k: [] for k in keys}
                for u, v in edges:
                    values[str(u)].append(f'("{v}", 0i32)')
                inserts = [f'table.insert("{k}", [{", ".join(v)}])' for k, v in values.items()]
                cases.append(layer(i, keys, order) + f"""
layer InputOrder{i}: BaMapOrder_str {{
    fn snapshot(parameter: u64, members: [str]) -> Vec<str> {{
        assert parameter == 0u64 && members.len() == {len(keys)}u64
        {json.dumps(keys)}
    }}
}}
test "filter and update counters {i}" {{
    let table = Map.new<str, Vec<(str, i32)>>()
    {chr(10).join(inserts)}
    let graph = DirectedGraph {{ adjacency_table: table }}
    provide {{ Visit{i}, InputOrder{i} }} {{
        assert {bfs["name"]}(graph) == {json.dumps(cycle)}
    }}
}}""")
            native(root, port, cases)
