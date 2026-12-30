import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

REAL_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/graph/dijkstra.rs")) + r''']
mod dijkstra_impl;
pub use dijkstra_impl::dijkstra;

pub fn dijkstra_u8(
    graph: &std::collections::BTreeMap<u8, std::collections::BTreeMap<u8, u32>>,
    start: u8,
) -> std::collections::BTreeMap<u8, Option<(u8, u32)>> {
    dijkstra(graph, start)
}
'''

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
class RealDijkstra(unittest.TestCase):
    def test_direct_generic_paths_and_relaxation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "dijkstra_fixture.rs"
            fixture.write_text(REAL_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["dijkstra_impl::dijkstra"]["todo"])
            self.assertIsNone(functions["dijkstra_u8"]["todo"])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_SOURCE + r'''
use std::collections::BTreeMap;
type Graph = BTreeMap<u8, BTreeMap<u8, u32>>;
fn graph(edges: &[(u8, u8, u32)]) -> Graph {
    let mut graph: Graph = BTreeMap::new();
    for (u, v, w) in edges.iter().copied() {
        graph.entry(u).or_default().insert(v, w);
        graph.entry(v).or_default();
    }
    graph
}
fn expected(entries: &[(u8, Option<(u8, u32)>)]) -> BTreeMap<u8, Option<(u8, u32)>> {
    entries.iter().copied().collect()
}
fn main() {
    let one = graph(&[(0, 1, 2)]);
    println!("{}", dijkstra(&one, 0) == expected(&[(0, None), (1, Some((0, 2)))]));
    let branch = graph(&[(0, 1, 2), (0, 2, 6), (1, 2, 1)]);
    println!("{}", dijkstra(&branch, 0) == expected(&[(0, None), (1, Some((0, 2))), (2, Some((1, 3)))]));
    let tie = graph(&[(0, 1, 1), (0, 2, 1), (1, 3, 2), (2, 3, 2)]);
    println!("{}", dijkstra(&tie, 0) == expected(&[(0, None), (1, Some((0, 1))), (2, Some((0, 1))), (3, Some((1, 3)))]));
    let relax = graph(&[(0, 1, 5), (0, 2, 1), (2, 1, 1)]);
    println!("{}", dijkstra(&relax, 0) == expected(&[(0, None), (1, Some((2, 2))), (2, Some((0, 1)))]));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.splitlines(), ["true", "true", "true", "true"])

            test = port / "dijkstra_test.blood"
            test.write_text('''namespace baport

test "real dijkstra direct generic" {
    let one: Vec<(u8, Vec<(u8, u32)>)> = [(0u8, [(1u8, 2u32)]), (1u8, [])]
    let one_expected: Vec<(u8, Option<(u8, u32)>)> = [(0u8, .None), (1u8, .Some((0u8, 2u32)))]
    assert dijkstra<u8, u32>(one, 0u8) == one_expected
    let branch: Vec<(u8, Vec<(u8, u32)>)> = [(0u8, [(1u8, 2u32), (2u8, 6u32)]), (1u8, [(2u8, 1u32)]), (2u8, [])]
    let branch_expected: Vec<(u8, Option<(u8, u32)>)> = [(0u8, .None), (1u8, .Some((0u8, 2u32))), (2u8, .Some((1u8, 3u32)))]
    assert dijkstra<u8, u32>(branch, 0u8) == branch_expected
    let tie: Vec<(u8, Vec<(u8, u32)>)> = [(0u8, [(1u8, 1u32), (2u8, 1u32)]), (1u8, [(3u8, 2u32)]), (2u8, [(3u8, 2u32)]), (3u8, [])]
    let tie_expected: Vec<(u8, Option<(u8, u32)>)> = [(0u8, .None), (1u8, .Some((0u8, 1u32))), (2u8, .Some((0u8, 1u32))), (3u8, .Some((1u8, 3u32)))]
    assert dijkstra<u8, u32>(tie, 0u8) == tie_expected
    let relax: Vec<(u8, Vec<(u8, u32)>)> = [(0u8, [(1u8, 5u32), (2u8, 1u32)]), (1u8, []), (2u8, [(1u8, 1u32)])]
    let relax_expected: Vec<(u8, Option<(u8, u32)>)> = [(0u8, .None), (1u8, .Some((2u8, 2u32))), (2u8, .Some((0u8, 1u32)))]
    assert dijkstra<u8, u32>(relax, 0u8) == relax_expected
    assert dijkstra__u8_u32(relax, 0u8) == relax_expected
    assert dijkstra_u8(relax, 0u8) == relax_expected
}
''')
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            self.assertIn("refused=0", native.stdout)

if __name__ == "__main__":
    unittest.main()
