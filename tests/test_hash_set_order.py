"""Replay Rust's observed order for each immutable integer HashSet argument."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_quicksort3_rand_range import (
    ALGORITHMS, TESTRNG, blood_test, translate, write_oracle_package,
)
from test_typed import installed


SOURCE = r"""
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, DefaultHasher};

pub fn observe(set: &HashSet<i32>) -> (Vec<i32>, Vec<i32>, i32) {
    let a = set.iter().map(|&x| x + 1).collect();
    let b = set.iter().copied().collect();
    (a, b, *set.iter().next().unwrap())
}

pub fn pair(left: &HashSet<i32>, right: &HashSet<i32>) -> (Vec<i32>, Vec<i32>) {
    (left.iter().copied().collect(), right.iter().copied().collect())
}

pub fn mutable(set: &mut HashSet<i32>) -> Vec<i32> {
    set.iter().copied().collect()
}
pub fn local() -> Vec<i32> {
    let set = HashSet::from([5, 6, 7]);
    set.iter().copied().collect()
}
pub fn custom(set: &HashSet<i32, BuildHasherDefault<DefaultHasher>>) -> Vec<i32> {
    set.iter().copied().collect()
}
pub fn keep_borrows(set: &HashSet<i32>) -> Vec<&i32> {
    set.iter().collect()
}
pub fn rebound<'a>(mut set: &'a HashSet<i32>, other: &'a HashSet<i32>) -> Vec<i32> {
    if set.is_empty() { set = other; }
    set.iter().copied().collect()
}
"""

DRIVER = """
fn main() {
    for _ in 0..4 {
        let set: HashSet<i32> = (-3..9).collect();
        let (mapped, values, first) = observe(&set);
        println!("[{mapped:?},{values:?},{first}]");
    }
}
"""


def replay(ty, parameter, orders):
    # The call number distinguishes independently seeded sets with equal members.
    return f"""
service Audit {{ fn calls() -> u64; }}
layer Replay: BaSetOrder_{ty}, Audit {{
    let cursor: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn snapshot(parameter: u64, members: [{ty}]) -> Vec<{ty}> {{
        assert parameter == {parameter}u64
        let rows: Vec<Vec<{ty}>> = {orders}
        let at = cursor.fetch_add(1u64, .AcqRel)
        rows[at].clone()
    }}
    fn calls() -> u64 {{ cursor.load(.Acquire) }}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class HashSetOrder(unittest.TestCase):
    def test_scoped_snapshot(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, rows = translate_and_run(root, SOURCE, DRIVER)
            report = json.loads((port / "translation.json").read_text())
            funcs = {r["name"]: r for r in report["functions"]}
            self.assertIsNone(funcs["observe"]["todo"])
            self.assertEqual(funcs["observe"]["needs"], ["BaSetOrder_i32"])
            for name in ("local", "mutable", "custom", "keep_borrows", "rebound"):
                self.assertIsNotNone(funcs[name]["todo"], name)

            oracle = [json.loads(row) for row in rows]
            body = [replay("i32", 0, [r[1] for r in oracle]), """
test "one visit order per argument per invocation" {
    provide { Replay } {
        let set = Set.new<i32>()
        for key in -3i32..9i32 { set.insert(key) }
"""]
            for i, (mapped, keys, first) in enumerate(oracle):
                body.append(f"""
        let result{i} = observe(set)
        let mapped{i}: Vec<i32> = {mapped}
        let keys{i}: Vec<i32> = {keys}
        assert result{i}.0 == mapped{i} && result{i}.1 == keys{i} && result{i}.2 == {first}i32
        assert Audit.calls() == {i+1}u64
""")
            independent = """
layer Separate: BaSetOrder_i32 {
    fn snapshot(parameter: u64, members: [i32]) -> Vec<i32> {
        if parameter == 0u64 { [1, 2] } else { [2, 1] }
    }
}
test "separate set parameters with identical membership" {
    let a = Set.new<i32>()
    let b = Set.new<i32>()
    for key in 1i32..3i32 {
        a.insert(key)
        b.insert(key)
    }
    provide { Separate } {
        let both = pair(a, b)
        assert both.0 == [1i32, 2] && both.1 == [2i32, 1]
    }
}
"""
            native(root, port, ["\n".join(body + ["    }\n}"]), independent])

            # Reject short, repeated and foreign entries even if the body would
            # otherwise return a perfectly usable first element.
            bad = []
            for i, order in enumerate(([1], [1, 1], [1, 3])):
                bad.append(f"""
layer Bad{i}: BaSetOrder_i32 {{
    fn snapshot(parameter: u64, members: [i32]) -> Vec<i32> {{ {order} }}
}}
test "trap{i}" {{
    let set = Set.new<i32>()
    set.insert(1i32)
    set.insert(2i32)
    provide {{ Bad{i} }} {{ let value = observe(set) }}
}}
""")
            (port / "bad_test.blood").write_text("namespace baport\n" + "\n".join(bad))
            run = blood_test(port, root / "bad", "bad_test.blood")
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0", run.stdout + run.stderr)
            self.assertIn("blood trap:", run.stdout + run.stderr)

    @unittest.skipUnless((ALGORITHMS / "Cargo.toml").is_file(), "requires pinned TheAlgorithms")
    def test_ant_routes_match_rust(self):
        # The Rust oracle logs the actual order *after* each removal. The
        # translated crate uses the original source, including its rand calls.
        source = (ALGORITHMS / "src/graph/ant_colony_optimization.rs").read_text()
        trace = 'println!("{:?}", unvisited.iter().copied().collect::<Vec<_>>());'
        instrumented = source.replace("let probabilities:", trace + "\n        let probabilities:", 1)
        instrumented = instrumented.replace("rand::rng()", "testrng::rng()")
        # Coincident cities exercise next().unwrap() after a non-finite draw.
        cities = "[(0.0, 0.0), (0.0, 0.0), (2.0, 0.0), (3.0, 0.0), (5.0, 0.0)]"
        instrumented += "\nmod testrng {\n" + TESTRNG + "\n}\n" + f"""
fn main() {{
    let coordinates = vec!{cities};
    let cities = coordinates.iter().map(|&(x, y)| City {{ x, y }}).collect();
    let mut solver = AntColonyOptimization::new(cities, 3, 2, 0.5, 1.0, 1.0, 1.0);
    let next = solver.select_next_city(0, &(1..5).collect());
    let route = solver.construct_ant_solution();
    let routes = solver.construct_solutions();
    let (best, cost) = solver.solve().unwrap();
    let (path, distance) = ant_colony_optimization(coordinates, 3, 2, 0.5, 1.0, 1.0, 1.0).unwrap();
    println!("[{{next}},{{route:?}},{{routes:?}},{{best:?}},{{}},{{path:?}},{{}},{{}}]",
             cost.to_bits(), distance.to_bits(), testrng::count());
}}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = write_oracle_package(root, instrumented)
            rows = subprocess.check_output([exe], text=True).splitlines()
            next_city, route, routes, best, cost, path, bits, draws = json.loads(rows.pop())
            # Direct selection, one ant, three ants, then two six-ant solves.
            self.assertEqual(len(rows), 1 + 4 + 12 + 24 + 24)
            port = root / "port"
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(source)
            (root / "Cargo.toml").write_text(
                '[package]\nname="routes"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nrand="=0.10.5"\n'
            )
            report = translate(root / "Cargo.toml", port)
            funcs = {r["rust"].split("::")[-1]: r for r in report["functions"]}
            for name in ("select_next_city", "construct_ant_solution", "construct_solutions",
                         "solve", "ant_colony_optimization"):
                self.assertIsNone(funcs[name]["todo"], name)
                self.assertEqual(set(funcs[name]["needs"]), {"BaRandom", "BaSetOrder_u64"}, name)
            names = {name: row["name"] for name, row in funcs.items()}
            native(root, port, [replay("u64", 2, [json.loads(r) for r in rows]) + f"""
service EntropyAudit {{ fn draws() -> u64; }}
layer Script: BaRandom, EntropyAudit {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(987654321u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {{
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }}
    fn draws() -> u64 {{ count.load(.Acquire) }}
}}
test "routes with independent set and entropy traces" {{
    provide {{ Replay, Script }} {{
        let cities: Vec<(f64, f64)> = {cities}
        let points: Vec<City> = []
        for point in cities {{ points.push(City {{ x: point.0, y: point.1 }}) }}
        let solver = {names["new"]}(move points, 3, 2, 0.5, 1.0, 1.0, 1.0)
        let remaining = Set.new<u64>()
        for key in 1u64..5u64 {{ remaining.insert(key) }}
        assert {names["select_next_city"]}(solver, 0, remaining) == {next_city}u64
        let single: Vec<u64> = {route}
        assert {names["construct_ant_solution"]}(solver) == single
        let group: Vec<Vec<u64>> = {routes}
        assert {names["construct_solutions"]}(solver) == group
        let solution = {names["solve"]}(mut solver)
        let first: Vec<u64> = {best}
        assert match solution {{ .Some(pair) => pair.0 == first && pair.1.to_bits() == {cost}u64, _ => false }}
        let got = ant_colony_optimization(move cities, 3, 2, 0.5, 1.0, 1.0, 1.0)
        let expected: Vec<u64> = {path}
        assert match got {{ .Some(pair) => pair.0 == expected && pair.1.to_bits() == {bits}u64, _ => false }}
        assert Audit.calls() == {len(rows)}u64 && EntropyAudit.draws() == {draws}u64
    }}
}}
"""])
