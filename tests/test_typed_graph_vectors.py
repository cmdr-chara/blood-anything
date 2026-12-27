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
    patch(&mut rows, &mut trace, 0, 3, 5);
    assert_eq!(rows[0], [5, 5, 3, 42, 9]);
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
    patch<i32>(mut rows, mut trace, 0, 3, 5)
    assert rows[0] == [5, 5, 3, 42, 9]
    trace = 0
    let empty: Vec<Vec<u32>> = [[]]
    patch<u32>(mut empty, mut trace, 1, 0, 8)
    assert trace == 123
    let values: Vec<u64> = [0, 0, 0, 0, 0]
    repeat(mut values, largest)
    assert values == [0, 0, 2, 3, 0]
}
'''

PAYLOAD = r'''
pub struct Bucket<T> {
    pub entries: Vec<T>,
    pub tag: u8,
}
pub fn put<T: Copy>(slots: &mut Vec<Option<Bucket<T>>>, idx: &mut usize, v: T) {
    let bucket = slots[*idx].as_mut().unwrap();
    *idx += 1;
    bucket.tag = 2;
    bucket.entries.clear();
    bucket.entries.push(v);
}
pub fn caller(slots: &mut Vec<Option<Bucket<i32>>>, idx: &mut usize) {
    put(slots, idx, 75);
}
pub fn replace(slot: &mut Option<Bucket<i32>>) {
    let bucket = slot.as_mut().unwrap();
    bucket.entries.push(63);
    *slot = None;
}
pub fn escape(slot: &mut Option<Bucket<i32>>) {
    let bucket = slot.as_mut().unwrap();
    let alias = &mut bucket.entries;
    alias.push(4);
}
pub fn capture(slot: &mut Option<Bucket<i32>>) {
    let bucket = slot.as_mut().unwrap();
    let mut callback = || bucket.entries.push(4);
    callback();
}
pub struct Track(i32);
impl Drop for Track { fn drop(&mut self) { println!("{}", self.0) } }
pub fn observable(slot: &mut Option<Bucket<Track>>) {
    let bucket = slot.as_mut().unwrap();
    bucket.entries.clear();
}
'''

PAYLOAD_ORACLE = r'''
fn main() {
    let mut slots = vec![
        Some(Bucket { entries: vec![1, 2], tag: 0 }),
        Some(Bucket { entries: vec![3], tag: 1 }),
        None,
    ];
    let mut i = 0;
    caller(&mut slots, &mut i);
    put(&mut slots, &mut i, 91);
    assert_eq!(i, 2);
    assert_eq!(slots[0].as_ref().unwrap().entries, [75]);
    assert_eq!(slots[0].as_ref().unwrap().tag, 2);
    assert_eq!(slots[1].as_ref().unwrap().entries, [91]);
    replace(&mut slots[0]);
    assert!(slots[0].is_none());
    i = 1;
    put(&mut slots, &mut i, 8);
    assert_eq!(slots[1].as_ref().unwrap().entries, [8]);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        put(&mut slots, &mut i, 8);
    }));
    assert!(panic.is_err());
    assert_eq!(i, 2);
    let mut tracked = Some(Bucket { entries: vec![Track(10), Track(11)], tag: 0 });
    observable(&mut tracked);
    println!("after clear");
}
'''

PAYLOAD_BLOOD = r'''
test "unwrap captures original slot and ends before replacement" {
    let first = Bucket<i32> { entries: [1, 2], tag: 0 }
    let second = Bucket<i32> { entries: [3], tag: 1 }
    let slots: Vec<Option<Bucket<i32>>> = [.Some(first), .Some(second), .None]
    let i = 0u64
    caller(mut slots, mut i)
    put__i32(mut slots, mut i, 91)
    assert i == 2
    let a = match slots[0] { .Some(x) => x.clone(), .None => { assert false } }
    let b = match slots[1] { .Some(x) => x.clone(), .None => { assert false } }
    assert a.entries == [75] && a.tag == 2
    assert b.entries == [91]
    replace(mut slots[0])
    assert slots[0].is_none()
    i = 1
    put<i32>(mut slots, mut i, 8)
    assert (match slots[1] { .Some(x) => x.entries == [8], .None => false })
}
'''

GRAPH_ORACLE = r'''
mod data_structures {
    #[path = "ALGO_ROOT/src/data_structures/graph.rs"]
    pub mod graph;
    pub use graph::{DirectedGraph, UndirectedGraph};
}
mod cycles {
    include!("ALGO_ROOT/src/graph/detect_cycle.rs");
    pub fn check() {
        let mut graph = UndirectedGraph::new();
        graph.add_edge(("root", "a", 1));
        graph.add_edge(("root", "b", 2));
        let u = "root".to_string();
        let mut seen = HashSet::new();
        assert!(!undirected_graph_detect_cycle_bfs(&graph, &mut seen, &u));
        assert_eq!(seen.len(), 3);
        graph.add_edge(("a", "b", 3));
        assert!(undirected_graph_detect_cycle_bfs(&graph, &mut HashSet::new(), &u));
    }
}
#[path = "ALGO_ROOT/src/graph/bipartite_matching.rs"]
mod matching;
use matching::BipartiteMatching;
mod scoring {
    include!("ALGO_ROOT/src/graph/depth_first_search_tic_tac_toe.rs");
    pub fn check() {
        use Players::{Blank as B, PlayerX as X, PlayerO as O};
        let tied = vec![vec![B,O,X], vec![O,X,O], vec![B,B,X]];
        let best = minimax(X, &tied).unwrap();
        assert_eq!(best.side, X);
        assert_eq!(best.positions, [
            Position { x: 0, y: 0 }, Position { x: 0, y: 2 }, Position { x: 1, y: 2 },
        ]);
        let mut last = vec![vec![X,B,O], vec![O,X,B], vec![B,O,B]];
        let win = minimax(O, &last).unwrap();
        assert_eq!(win.side, O);
        assert_eq!(win.positions, [Position { x: 2, y: 2 }]);
        assert_eq!(last[2][2], B);
        last[2][2] = X;
        assert!(minimax(O, &last).is_none());
    }
}


fn main() {
    cycles::check();
    scoring::check();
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
test "BFS retains shared text in queued nodes and optional parents" {
    let graph = data_structures__graph__UndirectedGraph_new()
    graph.adjacency_table.insert("root", [("a", 1i32), ("b", 2i32)])
    graph.adjacency_table.insert("a", [("root", 1i32)])
    graph.adjacency_table.insert("b", [("root", 2i32)])
    let seen: Set<str> = Set.new()
    assert !undirected_graph_detect_cycle_bfs(graph, mut seen, "root")
    assert seen.len() == 3
    graph.adjacency_table.insert("a", [("root", 1i32), ("b", 3i32)])
    graph.adjacency_table.insert("b", [("root", 2i32), ("a", 3i32)])
    seen.clear()
    assert undirected_graph_detect_cycle_bfs(graph, mut seen, "root")
}

test "minimax keeps tied best positions and replaces inferior candidates" {
    let x = Players.PlayerX
    let o = Players.PlayerO
    let b = Players.Blank
    let tied: Vec<Vec<Players>> = [[b, o, x], [o, x, o], [b, b, x]]
    let best = match minimax(x, tied) { .Some(v) => v.clone(), .None => { assert false } }
    assert (match best.side { .PlayerX => true, _ => false })
    assert best.positions.len() == 3
    assert best.positions[0].x == 0 && best.positions[0].y == 0
    assert best.positions[1].x == 0 && best.positions[1].y == 2
    assert best.positions[2].x == 1 && best.positions[2].y == 2
    let last: Vec<Vec<Players>> = [[x, b, o], [o, x, b], [b, o, b]]
    let win = match minimax(o, last) { .Some(v) => v.clone(), .None => { assert false } }
    assert (match win.side { .PlayerO => true, _ => false })
    assert win.positions.len() == 1
    assert win.positions[0].x == 2 && win.positions[0].y == 2
    assert (match last[2][2] { .Blank => true, _ => false })
    last[2][2] = x
    assert minimax(o, last).is_none()
}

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
class GraphVectors(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def compare(self, source, oracle, assertions, count=1):
        rust = self.root / "oracle.rs"
        rust.write_text(oracle)
        binary = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2021", rust, "-o", binary], check=True)
        output = subprocess.run([binary], check=True, capture_output=True, text=True)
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
        self.assertIn(f"executed={count} passed={count}", native)
        report = json.loads((port / "translation.json").read_text())
        return output.stdout, {f["name"]: f["todo"] for f in report["functions"]}

    def test_queued_borrows(self):
        source = self.root / "text.rs"
        program = r'''
use std::collections::VecDeque;
pub fn lengths(a: &String, b: &String) -> usize {
    let mut q: VecDeque<(&String, Option<&String>)> = VecDeque::new();
    q.push_back((a, None));
    q.push_back((b, Some(a)));
    let mut n = 0;
    while let Some((node, parent)) = q.pop_front() {
        n = n * 10 + node.len();
        if let Some(p) = parent { n = n * 10 + p.len(); }
    }
    n
}
pub fn other(q: &mut VecDeque<&i32>) -> bool { q.pop_front().is_some() }
'''
        source.write_text(program)
        _, todos = self.compare(source, program + r'''
fn main() { assert_eq!(lengths(&"é".to_string(), &"xyz".to_string()), 232); }
''', r'''
test "front removal preserves node and parent" {
    assert lengths("é", "xyz") == 232
}
''')
        self.assertIsNotNone(todos["other"])

    def test_unwrap_payload_stores_and_aliases(self):
        source = self.root / "payload.rs"
        source.write_text(PAYLOAD)
        output, todos = self.compare(source, PAYLOAD + PAYLOAD_ORACLE, PAYLOAD_BLOOD)
        self.assertEqual(output.splitlines(), ["10", "11", "after clear"])
        for name in ("escape", "capture", "observable"):
            self.assertIsNotNone(todos[name], name)
        port = self.root / "port"
        (port / "panic.blood").write_text('''namespace baport
test "missing payload panics" {
    let slots: Vec<Option<Bucket<i32>>> = [.None]
    let i = 0u64
    put<i32>(mut slots, mut i, 8)
}
''')
        panic = subprocess.run(
            ["blood", "test", "--engine", "native", "panic.blood"], cwd=port,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
        )
        self.assertNotEqual(panic.returncode, 0)
        self.assertIn("executed=1 passed=0 failed=1", panic.stdout + panic.stderr)
        self.assertIn("assertion_failed", panic.stdout + panic.stderr)

    def test_indexed_receiver_and_repeated_adapters(self):
        source = self.root / "window.rs"
        source.write_text(WINDOW)
        self.compare(source, WINDOW + WINDOW_ORACLE, WINDOW_BLOOD)

    @unittest.skipUnless(os.getenv("BA_ALGORITHMS_SOURCE"), "requires pinned TheAlgorithms/Rust")
    def test_graph_algorithms(self):
        source = Path(os.environ["BA_ALGORITHMS_SOURCE"]).resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pin)
        oracle = GRAPH_ORACLE.replace("ALGO_ROOT", source.as_posix())
        self.compare(source / "Cargo.toml", oracle, GRAPH_BLOOD, count=3)
