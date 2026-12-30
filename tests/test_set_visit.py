"""Replay HashSet inputs as observed by Rust, including early exits and DFS state."""

import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import ROOT, TOOLCHAIN, installed


def audited_removal(root):
    # Read the strict version of the actual std dependency. The host
    # triple and the filename suffix alone do not identify the build.
    rustc = ["rustup", "run", TOOLCHAIN, "rustc"]
    probe = root / "probe.rmeta"
    subprocess.run(
        [*rustc, "--crate-name", "probe", "--crate-type", "lib", "--emit", "metadata", "-o", probe, "-"],
        input="pub fn probe(_: &std::collections::HashSet<u32>) {}", text=True, check=True,
    )
    metadata = subprocess.check_output([*rustc, "-Zls=root", probe], text=True)
    hashes = re.findall(r"^\d+ std-\S+ hash ([0-9a-f]{32}) ", metadata, re.M)
    if len(hashes) != 1:
        raise AssertionError("expected exactly one std dependency")
    return hashes[0] == "93b66ee497ecde7fba7e1a99f6bd49f8"


def check_graph(test, root, meta):
    audited = audited_removal(root)
    blocked = {r["rust"]: r["todo"] for r in meta["functions"] if r["todo"]}
    expected = {} if audited else {"DecrementalConnectivity::delete": "unproven hash set visit order"}
    test.assertEqual(blocked, expected)
    return audited


def source():
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
    return subprocess.check_output(
        ["git", "show", f"{pin}:src/graph/decremental_connectivity.rs"], cwd=CHECKOUT, text=True,
    )


DRIVER = r"""
fn snapshot(a: &[HashSet<usize>]) -> Vec<Vec<usize>> {
    a.iter().map(|s| s.iter().copied().collect()).collect()
}

fn probe(a: Vec<HashSet<usize>>) {
    let n = a.len();
    let input = snapshot(&a);
    let forest = is_forest(&a);
    let mut visited = vec![false; n];
    let cycle = n > 0 && has_cycle(&a, &mut visited, 0, 0);
    let mut g = DecrementalConnectivity {
        adjacent: a, component: vec![], count: 7, visited: vec![0; n], dfs_id: 2,
    };
    let comp = g.calc_component();
    let mut queue = vec![0];
    if n > 0 { g.dfs_step(&mut queue, 1); }
    let step = g.visited.clone();
    // The two searches require distinct components after deletion.
    let smaller = forest && n > 1 && comp[0] != comp[n-1] && g.is_smaller(0, n-1);
    assert_eq!(input, snapshot(&g.adjacent));
    println!("[{input:?},{forest},{cycle},{visited:?},{comp:?},{},{queue:?},{step:?},{smaller},{:?},{}]",
        g.count, g.visited, g.dfs_id);
    match DecrementalConnectivity::new(g.adjacent) {
        Ok(t) => {
            assert_eq!(input, snapshot(&t.adjacent));
            println!("[{:?},{},{:?},{}]", t.component, t.count, t.visited, t.dfs_id);
        }
        Err(message) => println!("{message:?}"),
    }
}

fn main() {
    probe(vec![]);
    probe(vec![HashSet::new()]);
    probe(vec![HashSet::from([0])]);
    probe(vec![HashSet::new(), HashSet::new(), HashSet::from([2])]);
    probe(vec![HashSet::from([1]), HashSet::from([0,1])]);
    for _ in 0..4 {
        let mut graph = vec![
            HashSet::from([0,1,2,3]), HashSet::from([0,4]),
            HashSet::from([0,5,6]), HashSet::from([0]), HashSet::from([1]),
            HashSet::from([2]), HashSet::from([2]), HashSet::from([7,8]), HashSet::from([7])
        ];
        probe(graph.clone());
        graph[2].insert(4);
        graph[4].insert(2);
        probe(graph);
    }
    std::panic::set_hook(Box::new(|_| {}));
    for a in [vec![HashSet::from([1]), HashSet::new()], vec![HashSet::from([2])]] {
        println!("{:?}", snapshot(&a));
        assert!(std::panic::catch_unwind(|| DecrementalConnectivity::new(a)).is_err());
    }
    // The very same edges can panic (missing reverse edge) or return
    // Err (child self-loop). Capture actual Rust inputs for both orders.
    let mut observed = [false; 2];
    for _ in 0..256 {
        let a = vec![HashSet::from([1,2]), HashSet::from([0,1]), HashSet::new()];
        let input = snapshot(&a);
        let result = std::panic::catch_unwind(|| DecrementalConnectivity::new(a));
        let panic = result.is_err();
        assert!(!matches!(result, Ok(Ok(_))));
        if !observed[panic as usize] {
            println!("[{input:?},{panic}]");
            observed[panic as usize] = true;
        }
        if observed == [true; 2] { break; }
    }
    assert_eq!(observed, [true; 2]);
}
"""


def literal(value):
    return json.dumps(value)


def rows_literal(rows):
    return "[" + ", ".join("BaSetVisit<u64> { order: " + literal(row) + " }" for row in rows) + "]"


def cases(lines, prefix=""):
    method = prefix + "DecrementalConnectivity_"
    cycle_fn = "has_cycle_2" if prefix else "has_cycle"
    for i in range(0, len(lines) - 4, 2):
        rows, forest, cycle, seen, comp, count, queue, step, smaller, visited, dfs = json.loads(lines[i])
        result = json.loads(lines[i+1])
        zeros = [0] * len(rows)
        body = [
            f'let input: Vec<BaSetVisit<u64>> = {rows_literal(rows)}',
            f'assert is_forest(input) == {literal(forest)}',
        ]
        if rows:
            body += [
                f'let seen: Vec<bool> = {literal([False] * len(rows))}',
                f'assert {cycle_fn}(input, mut seen, 0, 0) == {literal(cycle)}',
                f'assert seen == {literal(seen)}',
            ]
        body += [
            'let g = DecrementalConnectivity { adjacent: input.clone(), component: [], count: 7, '
            f'visited: {zeros}, dfs_id: 2 }}',
            f'assert {method}calc_component(mut g) == {comp}',
            f'assert g.count == {count}u64',
        ]
        if rows:
            body += [
                'let queue: Vec<u64> = [0]',
                f'{method}dfs_step(mut g, mut queue, 1)',
                f'assert queue == {queue}',
                f'assert g.visited == {step}',
            ]
        if forest and len(rows) > 1 and comp[0] != comp[-1]:
            body += [
                f'assert {method}is_smaller(mut g, 0, {len(rows)-1}) == {literal(smaller)}',
                f'assert g.visited == {visited}',
                f'assert g.dfs_id == {dfs}u64',
            ]
        body.append(f'match try {method}new(move input) {{')
        if isinstance(result, str):
            body.append(f'.Err(e) => assert e.value == {literal(result)}, .Ok(_) => assert false')
        else:
            component, total, flags, seq = result
            body += [
                '.Err(_) => assert false, .Ok(graph) => {',
                f'assert graph.component == {component}',
                f'assert graph.count == {total}u64',
                f'assert graph.visited == {flags}',
                f'assert graph.dfs_id == {seq}u64',
                f'assert graph.adjacent.len() == {len(rows)}u64',
            ]
            body.extend(f'assert graph.adjacent[{j}].order == {row}' for j, row in enumerate(rows))
            body.append('}')
        body.append('}')
        yield f'test "graph {i//2}" {{\n' + "\n".join(body) + "\n}"
    ((early, _), (late, _)) = sorted(map(json.loads, lines[-2:]), key=lambda pair: pair[1])
    assert early[0] != late[0] and set(early[0]) == set(late[0])
    yield f"""test "cycle first" {{
    let input: Vec<BaSetVisit<u64>> = {rows_literal(early)}
    assert !is_forest(input)
    match try {method}new(move input) {{
        .Err(e) => assert e.value == "input graph is not a forest!",
        .Ok(_) => assert false
    }}
}}"""


EXTRA = """
use std::collections::HashSet;
type Rows = Vec<HashSet<u32>>;
pub fn trace<T: Copy>(a: &Rows, value: T, out: &mut Vec<u32>) -> T {
    for &x in a[0].iter() { out.push(x); }
    value
}
pub fn call(a: &Rows, out: &mut Vec<u32>) -> u32 { trace(a, 42, out) }
pub fn build() -> Rows { vec![HashSet::from([3,5])] }
pub fn mutate(a: &mut Rows) { a[0].insert(3); }
pub fn remove(a: &mut Rows) { a[0].remove(&3); }
pub fn alias(a: &Rows) -> usize { let b = &a[0]; b.len() }
pub fn escape(a: &Rows) -> &HashSet<u32> { &a[0] }
pub fn leak(a: &Rows) -> Option<&u32> {
    for x in a[0].iter() { return Some(x); }
    None
}
pub fn relay(a: &mut Rows, out: &mut Vec<u32>) -> u32 { mutate(a); call(a, out) }
pub fn computed(a: &Rows) -> u32 { call(&a.clone(), &mut vec![]) }
pub fn captured(a: &Rows) -> usize { (|| a.len())() }
pub fn replace(a: &mut Rows) { a[0] = HashSet::new(); }
pub fn rebuilt(a: &Rows) -> Rows { a.clone() }
pub fn pushed(a: &mut Rows) { a.push(HashSet::new()); }
pub fn borrowed(a: &Rows) -> &Rows { a }
pub struct Wrap<T> { rows: Vec<HashSet<T>> }
pub fn wrap(a: Rows) -> Wrap<u32> { Wrap { rows: a } }
pub fn project(a: &Wrap<u32>) -> u32 {
    for &x in a.rows[0].iter() { return x; }
    0
}
pub fn custom(a: &Vec<HashSet<u32, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>>) -> u32 {
    for &x in a[0].iter() { return x; }
    0
}
"""
TRACE = """
fn main() {
    let a = vec![HashSet::from([0, 42, 12, 34, u32::MAX, 12])];
    let mut out = vec![];
    let tag = call(&a, &mut out);
    println!("{:?}", a[0].iter().copied().collect::<Vec<_>>());
    println!("{tag}");
    println!("{out:?}");
}
"""


@unittest.skipUnless(installed(), "requires installed tools")
class SetVisit(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source(), DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            check_graph(self, root, meta)
            native(root, port, list(cases(rows)))
            bad = [json.loads(line) for line in rows[-4:-2]]
            bad.extend(a for a, panic in map(json.loads, rows[-2:]) if panic)
            bad.append([[0, 0]])
            for i, graph in enumerate(bad):
                with (port / "port.blood").open("a") as module:
                    module.write(f'\ntest "trap{i}" {{ let result = try DecrementalConnectivity_new({rows_literal(graph)}) }}\n')
                run = subprocess.run(
                    ["blood", "test", f"baport.trap{i}", "--engine", "native", "--db", root / f"bad{i}"],
                    cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
                )
                output = run.stdout + run.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_typed_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, EXTRA, TRACE)
            meta = json.loads((port / "translation.json").read_text())
            unsupported = [r["rust"] for r in meta["functions"] if r["todo"]]
            self.assertEqual(set(unsupported), set(
                "build mutate remove alias escape leak relay computed captured replace rebuilt pushed borrowed wrap project custom".split()
            ))
            names = [r["name"] for r in meta["instances"] if r["rust"] == "trace" and not r["todo"]]
            self.assertEqual(len(names), 1, meta["instances"])
            probes = []
            for i, op in enumerate(["trace<u32>", names[0], "call"]):
                args = "42u32, " if op != "call" else ""
                probes.append(f"""test "order {i}" {{
    let a: Vec<BaSetVisit<u32>> = [BaSetVisit<u32> {{ order: {rows[0]} }}]
    let out: Vec<u32> = []
    assert {op}(a, {args}mut out) == {rows[1]}u32
    assert out == {rows[2]}
}}""")
            native(root, port, probes)


if __name__ == "__main__":
    unittest.main()
