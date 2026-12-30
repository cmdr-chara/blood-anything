import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

ENTRY_SOURCE = r'''
use std::cell::Cell;
use std::collections::BTreeMap;
type Graph<V, E> = BTreeMap<V, BTreeMap<V, E>>;
pub fn add_edge<V: Ord + Copy, E: Ord + Copy>(graph: &mut Graph<V, E>, v1: V, v2: V, c: E) {
    graph.entry(v1).or_default().insert(v2, c);
}
pub fn add_edge_u8(graph: &mut Graph<u8, u8>, v1: u8, v2: u8, c: u8) {
    add_edge(graph, v1, v2, c);
}
pub fn insert_result<V: Ord + Copy, E: Ord + Copy>(graph: &mut Graph<V, E>, v1: V, v2: V, c: E) -> Option<E> {
    graph.entry(v1).or_default().insert(v2, c)
}
pub struct Wrap<V, E> { pub graph: Graph<V, E> }
pub fn field_edge<V: Ord + Copy, E: Ord + Copy>(wrap: &mut Wrap<V, E>, v1: V, v2: V, c: E) {
    wrap.graph.entry(v1).or_default().insert(v2, c);
}
pub fn early(graph: &mut Graph<u8, u8>, fail: bool) -> Result<(), u8> {
    graph.entry(1).or_default().insert(2, if fail { return Err(7) } else { 3 });
    Ok(())
}
pub fn cell_edge(graph: &mut BTreeMap<u8, BTreeMap<u8, Cell<u8>>>, value: Cell<u8>) {
    graph.entry(1).or_default().insert(2, value);
}
'''

ENTRY_ORACLE = r'''
fn print_graph(name: &str, graph: &Graph<u8, u8>) {
    print!("{name}");
    for (key, inner) in graph {
        print!(" {key}");
        for (inner_key, value) in inner { print!(":{inner_key}:{value}"); }
    }
    println!();
}
fn main() {
    let mut graph = Graph::new();
    add_edge::<u8, u8>(&mut graph, 2, 5, 20);
    add_edge::<u8, u8>(&mut graph, 1, 4, 10);
    add_edge::<u8, u8>(&mut graph, 2, 3, 30);
    let old = insert_result::<u8, u8>(&mut graph, 2, 3, 40);
    let none = insert_result::<u8, u8>(&mut graph, 2, 6, 60);
    add_edge::<u8, u8>(&mut graph, 8, 7, 77);
    add_edge_u8(&mut graph, 0, 9, 90);
    println!("old {} none {}", old.unwrap_or(255), none.unwrap_or(255));
    print_graph("main", &graph);

    let mut wrap = Wrap { graph: Graph::new() };
    field_edge::<u8, u8>(&mut wrap, 7, 8, 70);
    print_graph("field", &wrap.graph);

    let mut falling = Graph::new();
    let err = early(&mut falling, true).unwrap_err();
    println!("earlyerr {err} len {} inner {}", falling.len(), falling.get(&1).map_or(99, |inner| inner.len()));
    assert!(early(&mut falling, false).is_ok());
    print_graph("early", &falling);
}
'''


def blood_graph(rows):
    outers = []
    for key, inner in rows:
        pairs = ", ".join(f"({ik}u8, {iv}u8)" for ik, iv in inner)
        outers.append(f"({key}u8, [{pairs}])")
    return "[" + ", ".join(outers) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeMapEntryInsert(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1 failed=0", output)
        self.assertIn("refused=0", output)

    def compile_oracle(self, root, source):
        oracle_source = root / "oracle.rs"
        oracle_source.write_text(source)
        binary = root / "oracle"
        built = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
        ran = subprocess.run([binary], capture_output=True, text=True)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        return ran.stdout.splitlines()

    def parse_graph(self, row):
        parts = row.split()[1:]
        return [
            (int(part.split(":")[0]), [(int(x), int(y)) for x, y in zip(part.split(":")[1::2], part.split(":")[2::2])])
            for part in parts
        ]

    def test_entry_insert_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = self.compile_oracle(root, ENTRY_SOURCE + ENTRY_ORACLE)
            data = {row.split()[0]: row for row in rows}
            main_rows = self.parse_graph(data["main"])
            field_rows = self.parse_graph(data["field"])
            early_rows = self.parse_graph(data["early"])
            old, none = map(int, [data["old"].split()[1], data["old"].split()[3]])
            err_parts = data["earlyerr"].split()
            err, empty_len, empty_inner = int(err_parts[1]), int(err_parts[3]), int(err_parts[5])

            source = root / "input.rs"
            source.write_text(ENTRY_SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["add_edge", "add_edge_u8", "insert_result", "field_edge", "early"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_edge"]["todo"], "map entry edit requires ordered snapshot data")

            test = port / "tree_entry_test.blood"
            test.write_text(f'''namespace baport

test "ordered tree entry insert" {{
    let graph: Vec<(u8, Vec<(u8, u8)>)> = []
    add_edge<u8, u8>(mut graph, 2u8, 5u8, 20u8)
    add_edge<u8, u8>(mut graph, 1u8, 4u8, 10u8)
    add_edge<u8, u8>(mut graph, 2u8, 3u8, 30u8)
    let old: Option<u8> = insert_result<u8, u8>(mut graph, 2u8, 3u8, 40u8)
    let none: Option<u8> = insert_result<u8, u8>(mut graph, 2u8, 6u8, 60u8)
    add_edge__u8_u8(mut graph, 8u8, 7u8, 77u8)
    add_edge_u8(mut graph, 0u8, 9u8, 90u8)
    assert old == .Some({old}u8)
    assert none == .None
    assert graph == {blood_graph(main_rows)}

    let wrap: Wrap<u8, u8> = Wrap {{ graph: [] }}
    field_edge<u8, u8>(mut wrap, 7u8, 8u8, 70u8)
    assert wrap.graph == {blood_graph(field_rows)}

    let falling: Vec<(u8, Vec<(u8, u8)>)> = []
    assert match (try early(mut falling, true)) {{ .Ok(_) => false, .Err(e) => e.value == {err}u8 }}
    assert falling.len() == {empty_len}
    assert falling[0].1.len() == {empty_inner}
    assert match (try early(mut falling, false)) {{ .Ok(_) => true, .Err(_) => false }}
    assert falling == {blood_graph(early_rows)}
}}
''')
            self.check_and_native(root, port, test)

    def test_real_prim_add_edge_matches_rust(self):
        real = CHECKOUT / "src/graph/prim.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn main() {
    let mut graph: Graph<u8, u8> = BTreeMap::new();
    add_edge::<u8, u8>(&mut graph, 2, 5, 20);
    add_edge::<u8, u8>(&mut graph, 1, 4, 10);
    add_edge::<u8, u8>(&mut graph, 2, 3, 30);
    add_edge::<u8, u8>(&mut graph, 2, 3, 40);
    print!("graph");
    for (key, inner) in &graph {
        print!(" {key}");
        for (inner_key, value) in inner { print!(":{inner_key}:{value}"); }
    }
    println!();
}
'''
            rows = self.compile_oracle(root, rust_source + emitter)
            graph_rows = self.parse_graph(rows[-1])

            source = root / "prim.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["add_edge"]["todo"])

            test = port / "prim_add_edge_test.blood"
            test.write_text(f'''namespace baport

test "real prim add edge" {{
    let graph: Vec<(u8, Vec<(u8, u8)>)> = []
    add_edge<u8, u8>(mut graph, 2u8, 5u8, 20u8)
    add_edge<u8, u8>(mut graph, 1u8, 4u8, 10u8)
    add_edge<u8, u8>(mut graph, 2u8, 3u8, 30u8)
    add_edge<u8, u8>(mut graph, 2u8, 3u8, 40u8)
    assert graph == {blood_graph(graph_rows)}
}}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
