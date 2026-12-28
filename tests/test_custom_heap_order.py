import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/graph/astar.rs"

CUSTOM = r'''
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, PartialEq, Eq)]
pub struct Key(pub u8, pub u8);
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.cmp(&self.0).then(self.1.cmp(&other.1))
    }
}

pub fn drain_tagged(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    let mut tag = 0u8;
    for value in values {
        tag = tag.wrapping_add(1);
        heap.push(Key(value, tag));
    }
    let mut out = Vec::new();
    while let Some(key) = heap.pop() { out.push(key.0 * 10 + key.1); }
    out
}

#[derive(Clone, PartialEq, Eq)]
pub struct EqualKey(pub u8, pub u8);
impl PartialOrd for EqualKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for EqualKey {
    fn cmp(&self, other: &Self) -> Ordering { other.0.cmp(&self.0) }
}
pub fn drain_equal(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    let mut tag = 0u8;
    for value in values {
        tag = tag.wrapping_add(1);
        heap.push(EqualKey(value, tag));
    }
    let mut out = Vec::new();
    while let Some(key) = heap.pop() { out.push(key.1); }
    out
}

pub fn drain_equal_from(values: Vec<u8>) -> Vec<u8> {
    let mut source = Vec::new();
    let mut tag = 0u8;
    for value in values {
        tag = tag.wrapping_add(1);
        source.push(EqualKey(value, tag));
    }
    let mut heap = BinaryHeap::from(source);
    let mut out = Vec::new();
    while let Some(key) = heap.pop() { out.push(key.1); }
    out
}

#[derive(Clone, PartialEq, Eq)]
pub struct GenericKey<T: Copy>(pub T, pub u8);
impl<T: Copy + Ord> PartialOrd for GenericKey<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl<T: Copy + Ord> Ord for GenericKey<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.cmp(&self.0).then(self.1.cmp(&other.1))
    }
}

pub fn drain_generic<T: Copy + Ord>(values: Vec<T>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    let mut tag = 0u8;
    for value in values {
        tag = tag.wrapping_add(1);
        heap.push(GenericKey(value, tag));
    }
    let mut out = Vec::new();
    while let Some(key) = heap.pop() { out.push(tag - key.1); }
    out
}
pub fn drain_generic_u8(values: Vec<u8>) -> Vec<u8> { drain_generic(values) }

pub struct Entry(pub u8, pub Vec<u8>);
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering { other.0.cmp(&self.0) }
}

pub fn drain_owned(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    let mut tag = 0u8;
    for value in values {
        tag = tag.wrapping_add(1);
        heap.push(Entry(value, vec![tag]));
    }
    let mut out = Vec::new();
    while let Some(item) = heap.pop() { out.push(item.1[0]); }
    out
}

#[derive(Clone, PartialEq, Eq)]
pub struct OverrideLt(pub u8);
impl PartialOrd for OverrideLt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
    fn lt(&self, other: &Self) -> bool { self.0 != other.0 }
}
impl Ord for OverrideLt {
    fn cmp(&self, other: &Self) -> Ordering { self.0.cmp(&other.0) }
}
pub fn override_lt_heap(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    for value in values { heap.push(OverrideLt(value)); }
    let mut out = Vec::new();
    while let Some(key) = heap.pop() { out.push(key.0); }
    out
}

pub fn tuple_custom_heap(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    for value in values { heap.push((Key(value, 1), value)); }
    let mut out = Vec::new();
    while let Some((key, _)) = heap.pop() { out.push(key.0); }
    out
}

pub fn reverse_custom_heap(values: Vec<u8>) -> Vec<u8> {
    let mut heap = BinaryHeap::new();
    for value in values { heap.push(std::cmp::Reverse(Key(value, 1))); }
    let mut out = Vec::new();
    while let Some(std::cmp::Reverse(key)) = heap.pop() { out.push(key.0); }
    out
}
'''

ORACLE_MAIN = r'''
fn main() {
    for values in [
        vec![3u8, 1, 4, 1, 5, 9, 2, 6, 5],
        vec![2u8, 2, 2, 2, 2, 2],
        vec![5u8, 4, 3, 2, 1],
        vec![1u8, 2, 3, 4, 5],
        vec![9u8, 1, 9, 1, 9, 1, 9],
    ] {
        println!("tagged {:?}", drain_tagged(values.clone()));
        println!("equal {:?}", drain_equal(values.clone()));
        println!("equal_from {:?}", drain_equal_from(values.clone()));
        println!("generic {:?}", drain_generic::<u8>(values.clone()));
        println!("caller {:?}", drain_generic_u8(values));
    }
}
'''


def blood_u8s(text):
    values = json.loads(text.replace("u8", "")) if text.startswith("[") else json.loads(text)
    return "[" + ", ".join(f"{value}u8" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class CustomHeapOrder(unittest.TestCase):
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

    def test_custom_order_matches_rust_and_conservatives_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(CUSTOM + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for line in subprocess.check_output([binary], text=True).splitlines():
                kind, values = line.split(" ", 1)
                rows.setdefault(kind, []).append(blood_u8s(values))

            source = root / "input.rs"
            source.write_text(CUSTOM)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["drain_tagged", "drain_equal", "drain_owned", "drain_equal_from", "drain_generic", "drain_generic_u8"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["override_lt_heap"]["todo"])
            self.assertIsNotNone(items["tuple_custom_heap"]["todo"])
            self.assertIsNotNone(items["reverse_custom_heap"]["todo"])
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["drain_generic__u8"]["todo"])

            assertions = []
            inputs = [
                "[3u8, 1u8, 4u8, 1u8, 5u8, 9u8, 2u8, 6u8, 5u8]",
                "[2u8, 2u8, 2u8, 2u8, 2u8, 2u8]",
                "[5u8, 4u8, 3u8, 2u8, 1u8]",
                "[1u8, 2u8, 3u8, 4u8, 5u8]",
                "[9u8, 1u8, 9u8, 1u8, 9u8, 1u8, 9u8]",
            ]
            for input_text, tagged, equal, equal_from, generic, caller in zip(inputs, rows["tagged"], rows["equal"], rows["equal_from"], rows["generic"], rows["caller"]):
                assertions.append(f"assert drain_tagged({input_text}) == {tagged}")
                assertions.append(f"assert drain_equal({input_text}) == {equal}")
                # Identical priority and insertion order must preserve the tag
                # sequence even when the payload cannot be copied or cloned.
                assertions.append(f"assert drain_owned({input_text}) == {equal}")
                assertions.append(f"assert drain_equal_from({input_text}) == {equal_from}")
                assertions.append(f"assert drain_generic<u8>({input_text}) == {generic}")
                assertions.append(f"assert drain_generic__u8({input_text}) == {generic}")
                assertions.append(f"assert drain_generic_u8({input_text}) == {caller}")
            test = port / "custom_heap_test.blood"
            test.write_text("namespace baport\n\ntest \"custom heap order\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_astar_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            project = root / "astarprobe"
            (project / "src").mkdir(parents=True)
            (project / "Cargo.toml").write_text('''[package]
name = "astarprobe"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2"
''')
            (project / "src/lib.rs").write_text(
                f"#[path = {json.dumps(str(REAL_SOURCE.resolve()))}]\nmod ast;\n"
                "pub use ast::astar;\n"
                "pub fn astar_u8(graph: &std::collections::BTreeMap<u8, std::collections::BTreeMap<u8, u8>>, start: u8, target: u8) -> Option<(u8, Vec<u8>)> { astar(graph, start, target, |_| 0) }\n"
            )
            (project / "src/main.rs").write_text(r'''
use std::collections::BTreeMap;
fn add_edge(graph: &mut BTreeMap<u8, BTreeMap<u8, u8>>, a: u8, b: u8, cost: u8) {
    graph.entry(a).or_default().insert(b, cost);
    graph.entry(b).or_default();
}
fn graph() -> BTreeMap<u8, BTreeMap<u8, u8>> {
    let mut graph = BTreeMap::new();
    add_edge(&mut graph, 0, 1, 1);
    add_edge(&mut graph, 0, 2, 1);
    add_edge(&mut graph, 1, 3, 1);
    add_edge(&mut graph, 2, 3, 1);
    graph
}
fn print_result(name: &str, result: Option<(u8, Vec<u8>)>) {
    print!("{name}");
    match result {
        None => println!(" none"),
        Some((weight, path)) => {
            print!(" {weight}");
            for vertex in path { print!(":{vertex}"); }
            println!();
        }
    }
}
fn main() {
    let graph = graph();
    print_result("diamond", astarprobe::astar(&graph, 0, 3, |_| 0));
    print_result("heuristic", astarprobe::astar(&graph, 0, 3, |v| if v == 3 { 0 } else { 1 }));
    print_result("reverse", astarprobe::astar(&graph, 3, 0, |_| 0));
    print_result("same", astarprobe::astar(&graph, 2, 2, |_| 0));
    print_result("caller", astarprobe::astar_u8(&graph, 0, 3));
}
''')
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "-q", "--manifest-path", project / "Cargo.toml"],
                capture_output=True,
                text=True,
                timeout=180,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            rows = {}
            for row in run.stdout.splitlines():
                name, result = row.split(" ", 1)
                rows[name] = result

            def blood_result(result):
                if result.strip() == "none":
                    return "Option<(u8, Vec<u8>)>.None"
                weight, *vertices = result.strip().split(":")
                weight, vertices = weight.strip(), vertices
                path = "[" + ", ".join(f"{vertex}u8" for vertex in vertices) + "]"
                return f"Option<(u8, Vec<u8>)>.Some(({weight.strip()}u8, {path}))"

            port = root / "port"
            self.translate(project / "Cargo.toml", port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["astar"]["todo"])
            self.assertIsNone(items["astar_u8"]["todo"])
            instances = {item["name"]: item for item in report.get("instances", [])}
            if "astar__u8_u8" in instances:
                self.assertIsNone(instances["astar__u8_u8"]["todo"])

            graph_text = "[(0u8, [(1u8, 1u8), (2u8, 1u8)]), (1u8, [(3u8, 1u8)]), (2u8, [(3u8, 1u8)]), (3u8, [])]"
            diamond = blood_result(rows["diamond"])
            heuristic = blood_result(rows["heuristic"])
            reverse = blood_result(rows["reverse"])
            same = blood_result(rows["same"])
            caller = blood_result(rows["caller"])
            specialization = ""
            if "astar__u8_u8" in instances:
                specialization = f"assert astar__u8_u8({graph_text}, 0u8, 3u8, |v: u8| -> u8 {{ 0u8 }}) == {diamond}\n    "
            test = port / "astar_test.blood"
            test.write_text(f'''namespace baport

impl BaTrait_num_traits_Zero for u8 {{
    fn zero() -> u8 {{ 0u8 }}
}}

test "real astar custom heap" {{
    let graph: Vec<(u8, Vec<(u8, u8)>)> = {graph_text}
    assert astar<u8, u8>(graph, 0u8, 3u8, |v: u8| -> u8 {{ 0u8 }}) == {diamond}
    assert astar<u8, u8>(graph, 0u8, 3u8, |v: u8| -> u8 {{ if v == 3u8 {{ 0u8 }} else {{ 1u8 }} }}) == {heuristic}
    assert astar<u8, u8>(graph, 3u8, 0u8, |v: u8| -> u8 {{ 0u8 }}) == {reverse}
    assert astar<u8, u8>(graph, 2u8, 2u8, |v: u8| -> u8 {{ 0u8 }}) == {same}
    {specialization}assert astar_u8(graph, 0u8, 3u8) == {caller}
}}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
