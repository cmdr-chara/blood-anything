import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

PUSH_SOURCE = r'''
use std::cell::Cell;
use std::collections::BTreeMap;
type Graph<V> = BTreeMap<V, Vec<V>>;
pub fn push_edge<V: Ord + Copy>(tree: &mut Graph<V>, a: V, b: V) {
    tree.entry(a).or_default().push(b);
}
pub fn push_edge_u8(tree: &mut Graph<u8>, a: u8, b: u8) {
    push_edge(tree, a, b);
}
pub struct Wrap<V> { pub tree: Graph<V> }
pub fn field_push<V: Ord + Copy>(wrap: &mut Wrap<V>, a: V, b: V) {
    wrap.tree.entry(a).or_default().push(b);
}
pub fn early(tree: &mut Graph<u8>, fail: bool) -> Result<(), u8> {
    tree.entry(1).or_default().push(if fail { return Err(7) } else { 3 });
    Ok(())
}
pub struct Payload(pub Vec<u8>);
pub fn push_payload(tree: &mut BTreeMap<u8, Vec<Payload>>, value: Payload) {
    tree.entry(1).or_default().push(value);
}
pub fn cell_push(tree: &mut BTreeMap<u8, Vec<Cell<u8>>>, value: Cell<u8>) {
    tree.entry(1).or_default().push(value);
}
'''

PUSH_ORACLE = r'''
fn print_graph(name: &str, graph: &Graph<u8>) {
    print!("{name}");
    for (key, values) in graph {
        print!(" {key}");
        for value in values { print!(":{value}"); }
    }
    println!();
}
fn main() {
    let mut graph = Graph::new();
    push_edge::<u8>(&mut graph, 2, 20);
    push_edge::<u8>(&mut graph, 1, 10);
    push_edge::<u8>(&mut graph, 2, 21);
    push_edge::<u8>(&mut graph, 8, 80);
    push_edge_u8(&mut graph, 0, 5);
    print_graph("main", &graph);

    let mut wrap = Wrap { tree: Graph::new() };
    field_push::<u8>(&mut wrap, 7, 70);
    print_graph("field", &wrap.tree);

    let mut falling = Graph::new();
    let err = early(&mut falling, true).unwrap_err();
    println!("earlyerr {err} len {} inner {}", falling.len(), falling.get(&1).map_or(99, |inner| inner.len()));
    assert!(early(&mut falling, false).is_ok());
    print_graph("early", &falling);

    let mut affine = BTreeMap::new();
    push_payload(&mut affine, Payload(vec![1, 2]));
    push_payload(&mut affine, Payload(vec![3]));
    let values = affine.get(&1).unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].0, vec![1, 2]);
    assert_eq!(values[1].0, vec![3]);
    println!("affine ok");
}
'''


def blood_graph(rows):
    outers = []
    for key, values in rows:
        outers.append(f"({key}u8, [" + ", ".join(f"{v}u8" for v in values) + "])")
    return "[" + ", ".join(outers) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeMapEntryPush(unittest.TestCase):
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
        return [
            (int(part.split(":")[0]), [int(x) for x in part.split(":")[1:]])
            for part in row.split()[1:]
        ]

    def test_entry_push_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = self.compile_oracle(root, PUSH_SOURCE + PUSH_ORACLE)
            data = {row.split()[0]: row for row in rows}
            main_rows = self.parse_graph(data["main"])
            field_rows = self.parse_graph(data["field"])
            early_rows = self.parse_graph(data["early"])
            err_parts = data["earlyerr"].split()
            err, empty_len, empty_inner = int(err_parts[1]), int(err_parts[3]), int(err_parts[5])

            source = root / "input.rs"
            source.write_text(PUSH_SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["push_edge", "push_edge_u8", "field_push", "early"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNone(items["push_payload"]["todo"])
            self.assertEqual(items["cell_push"]["todo"], "tree entry push requires ordered snapshot data")
            self.assertIn("push_edge__u8", {item["name"] for item in report.get("instances", [])})

            test = port / "tree_entry_push_test.blood"
            test.write_text(f'''namespace baport

test "ordered tree entry push" {{
    let graph: Vec<(u8, Vec<u8>)> = []
    push_edge<u8>(mut graph, 2u8, 20u8)
    push_edge<u8>(mut graph, 1u8, 10u8)
    push_edge<u8>(mut graph, 2u8, 21u8)
    push_edge__u8(mut graph, 8u8, 80u8)
    push_edge_u8(mut graph, 0u8, 5u8)
    assert graph == {blood_graph(main_rows)}

    let wrap: Wrap<u8> = Wrap {{ tree: [] }}
    field_push<u8>(mut wrap, 7u8, 70u8)
    assert wrap.tree == {blood_graph(field_rows)}

    let falling: Vec<(u8, Vec<u8>)> = []
    assert match (try early(mut falling, true)) {{ .Ok(_) => false, .Err(e) => e.value == {err}u8 }}
    assert falling.len() == {empty_len}
    assert falling[0].1.len() == {empty_inner}
    assert match (try early(mut falling, false)) {{ .Ok(_) => true, .Err(_) => false }}
    assert falling == {blood_graph(early_rows)}

    let affine: Vec<(u8, Vec<Payload>)> = []
    push_payload(mut affine, Payload {{ field0: [1u8, 2u8] }})
    push_payload(mut affine, Payload {{ field0: [3u8] }})
    assert affine[0].1.len() == 2
    assert affine[0].1[0].field0 == [1u8, 2u8]
    assert affine[0].1[1].field0 == [3u8]
}}
''')
            self.check_and_native(root, port, test)

    def test_real_prufer_add_edge_matches_rust(self):
        real = CHECKOUT / "src/graph/prufer_code.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn main() {
    let mut graph: Graph<u8> = Graph::new();
    add_edge::<u8>(&mut graph, 1, 2);
    add_edge::<u8>(&mut graph, 1, 3);
    add_edge::<u8>(&mut graph, 2, 4);
    add_edge::<u8>(&mut graph, 3, 1);
    add_directed_edge::<u8>(&mut graph, 9, 1);
    print!("graph");
    for (key, values) in &graph {
        print!(" {key}");
        for value in values { print!(":{value}"); }
    }
    println!();
}
'''
            rows = self.compile_oracle(root, rust_source + emitter)
            graph_rows = self.parse_graph(rows[-1])

            source = root / "prufer.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["add_directed_edge"]["todo"])
            self.assertIsNone(items["add_edge"]["todo"])

            test = port / "prufer_add_edge_test.blood"
            test.write_text(f'''namespace baport

test "real prufer add edge" {{
    let graph: Vec<(u8, Vec<u8>)> = []
    add_edge<u8>(mut graph, 1u8, 2u8)
    add_edge<u8>(mut graph, 1u8, 3u8)
    add_edge<u8>(mut graph, 2u8, 4u8)
    add_edge<u8>(mut graph, 3u8, 1u8)
    add_directed_edge<u8>(mut graph, 9u8, 1u8)
    assert graph == {blood_graph(graph_rows)}
}}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
