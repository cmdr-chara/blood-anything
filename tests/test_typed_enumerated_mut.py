import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


WINDOW = r'''
fn mark(trace: &mut u32, tag: u32, n: usize) -> usize {
    *trace = *trace * 10 + tag;
    n
}

pub fn patch<T: Copy>(rows: &mut Vec<Vec<T>>, trace: &mut u32, start: usize, count: usize, value: T) {
    for (i, slot) in rows[mark(trace, 1, 0)].iter_mut().enumerate()
        .skip(mark(trace, 2, start)).take(mark(trace, 3, count))
    {
        if i == 2 { continue; }
        *slot = value;
    }
}

pub fn caller(rows: &mut Vec<Vec<i32>>, trace: &mut u32) {
    patch(rows, trace, 1, 3, 42);
}

pub fn repeat(xs: &mut [usize], count: usize) {
    for (i, value) in xs.iter_mut().enumerate().take(4).skip(1).take(count).skip(1) {
        *value = i;
    }
}
'''

WINDOW_ORACLE = r'''
fn main() {
    let mut rows = vec![vec![1, 2, 3, 4, 5], vec![6]];
    let mut trace = 0;
    caller(&mut rows, &mut trace);
    assert_eq!(rows, [vec![1, 42, 3, 42, 5], vec![6]]);
    patch(&mut rows, &mut trace, 4, usize::MAX, 9);
    patch(&mut rows, &mut trace, usize::MAX, 3, 7);
    assert_eq!(trace, 123123123);
    assert_eq!(rows[0], [1, 42, 3, 42, 9]);
    trace = 0;
    patch(&mut vec![Vec::new()], &mut trace, 1, 0, 8u32);
    assert_eq!(trace, 123);
    let mut values = [0; 5];
    repeat(&mut values, usize::MAX);
    assert_eq!(values, [0, 0, 2, 3, 0]);
}
'''

WINDOW_BLOOD = r'''
test "enumerated mutable projections preserve original indices and count effects" {
    let rows: Vec<Vec<i32>> = [[1, 2, 3, 4, 5], [6]]
    let trace = 0u32
    caller(mut rows, mut trace)
    assert rows[0] == [1, 42, 3, 42, 5]
    assert rows[1] == [6]
    let largest = 18446744073709551615u64
    patch__i32(mut rows, mut trace, 4, largest, 9)
    patch<i32>(mut rows, mut trace, largest, 3, 7)
    assert trace == 123123123
    assert rows[0] == [1, 42, 3, 42, 9]
    trace = 0
    let empty: Vec<Vec<u32>> = [[]]
    patch<u32>(mut empty, mut trace, 1, 0, 8)
    assert trace == 123
    let values: Vec<u64> = [0, 0, 0, 0, 0]
    repeat(mut values, largest)
    assert values == [0, 0, 2, 3, 0]
}
'''

GRAPH_ORACLE = r'''
#[path = "ALGO_ROOT/src/graph/bipartite_matching.rs"]
mod matching;
use matching::BipartiteMatching;

fn main() {
    let mut graph = BipartiteMatching::new(4, 3);
    for (u, v) in [(1, 1), (1, 2), (2, 1), (3, 3), (4, 3)] {
        graph.add_edge(u, v);
    }
    for _ in 0..2 {
        assert_eq!(graph.hopcroft_karp(), 3);
        assert_eq!(graph.mt1, [-1, 2, 1, 3, -1]);
        assert_eq!(graph.mt2, [-1, 2, 1, 3]);
    }
    assert_eq!(BipartiteMatching::new(0, 0).hopcroft_karp(), 0);
}
'''

GRAPH_BLOOD = r'''
test "augmenting paths and unmatched vertices" {
    let graph = graph__bipartite_matching__BipartiteMatching_new(4, 3)
    graph__bipartite_matching__BipartiteMatching_add_edge(mut graph, 1, 1)
    graph__bipartite_matching__BipartiteMatching_add_edge(mut graph, 1, 2)
    graph__bipartite_matching__BipartiteMatching_add_edge(mut graph, 2, 1)
    graph__bipartite_matching__BipartiteMatching_add_edge(mut graph, 3, 3)
    graph__bipartite_matching__BipartiteMatching_add_edge(mut graph, 4, 3)
    for n in 0u64..2u64 {
        assert graph__bipartite_matching__BipartiteMatching_hopcroft_karp(mut graph) == 3
        assert graph.mt1 == [-1, 2, 1, 3, -1]
        assert graph.mt2 == [-1, 2, 1, 3]
    }
    let empty = graph__bipartite_matching__BipartiteMatching_new(0, 0)
    assert graph__bipartite_matching__BipartiteMatching_hopcroft_karp(mut empty) == 0
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumeratedMut(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def compare(self, source, oracle, assertions):
        rust = self.root / "oracle.rs"
        rust.write_text(oracle)
        binary = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", rust, "-o", binary], check=True)
        subprocess.run([binary], check=True)
        port = self.root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
        with (port / "port.blood").open("a") as file:
            file.write(assertions)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors"], cwd=port, env=env, text=True,
        )
        self.assertTrue(json.loads(check)["ok"])
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env, text=True,
        )
        self.assertIn("executed=1 passed=1", native)

    def test_indexed_receiver_and_repeated_adapters(self):
        source = self.root / "window.rs"
        source.write_text(WINDOW)
        self.compare(source, WINDOW + WINDOW_ORACLE, WINDOW_BLOOD)

    @unittest.skipUnless(os.getenv("BA_ALGORITHMS_SOURCE"), "requires pinned TheAlgorithms/Rust")
    def test_bipartite_matching(self):
        source = Path(os.environ["BA_ALGORITHMS_SOURCE"]).resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pin)
        self.compare(source / "Cargo.toml", GRAPH_ORACLE.replace("ALGO_ROOT", source.as_posix()), GRAPH_BLOOD)
