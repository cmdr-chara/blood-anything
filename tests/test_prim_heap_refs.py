import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
REAL_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/graph/prim.rs")) + r''']
mod prim_impl;
pub use prim_impl::{prim, prim_with_start};
'''

GRAPH_LITERAL = '''[(1u8, [(2u8, 6u8), (3u8, 1u8), (4u8, 5u8)]), (2u8, [(1u8, 6u8), (3u8, 5u8), (5u8, 3u8)]), (3u8, [(1u8, 1u8), (2u8, 5u8), (4u8, 5u8), (5u8, 6u8), (6u8, 4u8)]), (4u8, [(1u8, 5u8), (3u8, 5u8), (6u8, 2u8)]), (5u8, [(2u8, 3u8), (3u8, 6u8), (6u8, 6u8)]), (6u8, [(3u8, 4u8), (4u8, 2u8), (5u8, 6u8)])]'''
EXPECTED_LITERAL = '''[(1u8, [(3u8, 1u8)]), (2u8, [(3u8, 5u8), (5u8, 3u8)]), (3u8, [(1u8, 1u8), (2u8, 5u8), (6u8, 4u8)]), (4u8, [(6u8, 2u8)]), (5u8, [(2u8, 3u8)]), (6u8, [(3u8, 4u8), (4u8, 2u8)])]'''

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
class PrimHeapRefs(unittest.TestCase):
    def test_real_prim_direct_generic_oracle_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "prim_input.rs"
            fixture.write_text(REAL_SOURCE)
            port = root / "prim-port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["prim_impl::prim"]["todo"])
            self.assertIsNone(functions["prim_impl::prim_with_start"]["todo"])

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
type Graph = BTreeMap<u8, BTreeMap<u8, u8>>;
fn edge(graph: &mut Graph, a: u8, b: u8, cost: u8) {
    graph.entry(a).or_default().insert(b, cost);
    graph.entry(b).or_default().insert(a, cost);
}
fn input() -> Graph {
    let mut graph = BTreeMap::new();
    for (a, b, cost) in [(1,2,6),(1,3,1),(1,4,5),(2,3,5),(2,5,3),(3,4,5),(3,5,6),(3,6,4),(4,6,2),(5,6,6)] {
        edge(&mut graph, a, b, cost);
    }
    graph
}
fn expected() -> Graph {
    let mut graph = BTreeMap::new();
    for (a, b, cost) in [(1,3,1),(4,6,2),(2,5,3),(2,3,5),(3,6,4)] {
        edge(&mut graph, a, b, cost);
    }
    graph
}
fn main() {
    println!("{}", prim_with_start(&input(), 1) == expected());
    println!("{}", prim(&input()) == expected());
    let one: Graph = BTreeMap::from([(9u8, BTreeMap::new())]);
    println!("{}", prim(&one) == one);
    println!("{}", prim(&Graph::new()) == Graph::new());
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

            test = port / "prim_test.blood"
            test.write_text(f'''namespace baport

test "real prim" {{
    let graph: Vec<(u8, Vec<(u8, u8)>)> = {GRAPH_LITERAL}
    let expected: Vec<(u8, Vec<(u8, u8)>)> = {EXPECTED_LITERAL}
    assert prim_with_start<u8, u8>(graph, 1u8) == expected
    assert prim<u8, u8>(graph) == expected
    let one: Vec<(u8, Vec<(u8, u8)>)> = [(9u8, [])]
    assert prim<u8, u8>(one) == one
    let empty: Vec<(u8, Vec<(u8, u8)>)> = []
    assert prim<u8, u8>(empty) == []
}}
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
