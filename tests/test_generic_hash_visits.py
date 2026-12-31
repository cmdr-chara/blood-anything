"""Replay observed key positions without substituting a result for a traversal."""

from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native
from test_hash_local_order import compare
from test_quicksort3_rand_range import blood_test
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed


GRAPHS = [
    ({}, 12, 0.0),
    ({42: []}, 0, 0.0),
    ({7: [7]}, 15, 1e-8),
    ({5: [8, 8, 6, 8], 8: [4, 6], 4: []}, 7, 0.0),
    ({2: [4, 0, 9], 4: [2, 0, 1], 0: [6, 4], 6: [1, 4, 9], 1: []}, 30, 1e-7),
    ({4: [1, 6], 1: [6], 6: [4]}, 100, 1e-6),
]

NEGATIVE = """
pub fn rebound<'a, K: Clone + Eq + Hash>(
    mut first: &'a HashMap<K, Vec<K>>, other: &'a HashMap<K, Vec<K>>,
) -> Vec<K> {
    if first.is_empty() { first = other; }
    let mut keys = Vec::new();
    for (k, v) in first { keys.push(k.clone()); }
    keys
}
pub fn alternate<K: std::borrow::Borrow<usize> + Hash + Eq>(map: &HashMap<K, f64>, q: &usize) -> f64 {
    map[q]
}
pub fn custom<K: Clone + Eq + Hash>(
    table: &HashMap<K, Vec<K>, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>,
) -> Vec<K> {
    let mut keys = Vec::new();
    for (k, v) in table { keys.push(k.clone()); }
    keys
}
pub fn leak<K: Clone + Eq + Hash>(graph: &HashMap<K, Vec<K>>) -> Vec<&K> {
    let mut keys = Vec::new();
    for (key, values) in graph {
        keys.push(key);
        for value in values { keys.push(value); }
    }
    keys
}
pub fn retained<K: Clone + Eq + Hash>(items: &[K]) -> HashSet<&K> {
    let mut seen = HashSet::new();
    for item in items { seen.insert(item); }
    seen
}
pub fn aliased<K: Clone + Eq + Hash>(map: &mut HashMap<K, Vec<K>>, k: &K) {
    if let Some(row) = map.get_mut(k) {
        row.push(k.clone());
        row.clear();
    }
}
"""


def oracle(source):
    instrumented = source.replace("Hash + Eq + Clone", "Hash + Eq + Clone + std::fmt::Debug")
    instrumented = instrumented.replace("let num_pages =", """
    println!("{:?}", all_nodes.iter().collect::<Vec<_>>());
    let num_pages =""", 1)
    instrumented = instrumented.replace("let dangling_nodes:", """
    println!("{:?}", out_degrees.keys().collect::<Vec<_>>());
    let dangling_nodes:""", 1)
    instrumented = instrumented.replace("let total_diff:", """
        println!("1");
        let total_diff:""", 1)
    cases = []
    for graph, iterations, threshold in GRAPHS:
        inserts = [f"graph.insert({key}, vec!{row});" for key, row in graph.items()]
        cases.append("""
        let mut graph: HashMap<i32, Vec<i32>> = HashMap::new();
        """ + "\n".join(inserts) + f"""
        println!("{{:?}}", graph.keys().collect::<Vec<_>>());
        let result = page_rank(&graph, 0.85, {iterations}, {threshold});
        println!("{{:?}}", result.iter().map(|(k, v)| [*k as u64, v.to_bits()]).collect::<Vec<_>>());
        """)
    return instrumented + "\nfn main() {\n" + "\n".join(cases) + "\n}"


def case(i, graph, iterations, threshold, rows):
    # The input snapshot is shared by the two graph traversals. Replaying a
    # local table takes an independent permutation at each dynamic visit.
    keys = rows.pop(0)
    traces = [[list(graph).index(k) for k in keys]]
    if graph:
        nodes, degrees = rows.pop(0), rows.pop(0)
        dense = list(dict.fromkeys(x for key in keys for x in [key, *graph[key]]))
        order = [dense.index(x) for x in nodes]
        # Initial ranks, degrees and incoming vectors all visit this set.
        traces += [order] * 3
        traces.append([nodes.index(x) for x in degrees])
        # A rank update and its L1 error visit the same unchanged set.
        while rows[0] == 1:
            rows.pop(0)
            traces += [order, order]
    result = rows.pop(0)
    checks = [
        f"assert ranks.lookup({k}i32).unwrap_or(-1.0f64).to_bits() == {bits}u64"
        for k, bits in result
    ]
    inserts = [f"g.insert({key}i32, {row})" for key, row in graph.items()]
    return f"""
service Count{i} {{ fn visits() -> u64; }}
layer Trace{i}: BaHashVisit, Count{i} {{
    let cursor: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn snapshot(size: u64) -> Vec<u64> {{
        let input: Vec<Vec<u64>> = {traces}
        let at = cursor.fetch_add(1u64, .AcqRel)
        assert size == input[at].len()
        input[at].clone()
    }}
    fn visits() -> u64 {{ cursor.load(.Acquire) }}
}}
test "rank on graph {i}" {{
    let g = Map.new<i32, Vec<i32>>()
    {chr(10).join(inserts)}
    provide {{ Trace{i} }} {{
        let ranks = page_rank<i32>(g, 0.85, {iterations}, {threshold:.9f})
        assert ranks.len() == {len(result)}u64
        {chr(10).join(checks)}
        assert Count{i}.visits() == {len(traces)}u64
    }}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").is_file(), "requires pinned TheAlgorithms")
class GenericVisits(unittest.TestCase):
    def test_graph(self):
        source = (CHECKOUT / "src/graph/page_rank.rs").read_text()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, funcs, rows = compare(root, source + NEGATIVE, oracle(source))
            rank = funcs["page_rank"]
            self.assertIsNone(rank["todo"])
            self.assertEqual(rank["needs"], ["BaHashVisit"])
            for name in ("rebound", "alternate", "custom", "aliased", "leak", "retained"):
                self.assertIsNotNone(funcs[name]["todo"], name)
            cases = [case(i, *spec, rows) for i, spec in enumerate(GRAPHS)]
            self.assertFalse(rows)
            cases.append("""
layer Singleton: BaHashVisit {
    fn snapshot(size: u64) -> Vec<u64> { assert size == 1u64; [0] }
}
test "affine text keys" {
    let g = Map.new<str, Vec<str>>()
    g.insert("node", ["node", "node"])
    provide { Singleton } {
        let ranks = page_rank<str>(g, 0.85, 10, 0.00001)
        assert ranks.len() == 1u64 && ranks.lookup("node").unwrap_or(0.0) == 1.0
    }
}
""")
            native(root, port, cases)
            (port / "bad_test.blood").write_text("""
namespace baport
layer Repeated: BaHashVisit {
    fn snapshot(size: u64) -> Vec<u64> { [0, 0] }
}
layer Empty: BaHashVisit {
    fn snapshot(size: u64) -> Vec<u64> { [] }
}
test "validate damping before the empty return" {
    let g = Map.new<i32, Vec<i32>>()
    provide { Empty } { let result = page_rank<i32>(g, 1.0, 0, 0.0) }
}
test "validate convergence before the empty return" {
    let g = Map.new<i32, Vec<i32>>()
    provide { Empty } { let result = page_rank<i32>(g, 0.5, 0, -0.5) }
}
test "duplicate slots are invalid" {
    let g = Map.new<i32, Vec<i32>>()
    g.insert(1i32, [])
    g.insert(2i32, [])
    provide { Repeated } { let result = page_rank<i32>(g, 0.85, 0, 0.0) }
}
""")
            run = blood_test(port, root / "bad", "bad_test.blood")
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0", run.stdout + run.stderr)
            self.assertIn("blood trap:", run.stdout + run.stderr)
