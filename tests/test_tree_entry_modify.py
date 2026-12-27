import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/graph/floyd_warshall.rs"

SIMPLE = r'''
use std::collections::BTreeMap;

pub fn edit(map: &mut BTreeMap<u8, BTreeMap<u8, u8>>, outer: u8, inner: u8, value: u8) {
    map.entry(outer).and_modify(|mp| {
        mp.insert(inner, value);
    });
}

pub fn edit_generic<K: Ord + Copy, V: Ord + Copy>(map: &mut BTreeMap<K, BTreeMap<K, V>>, outer: K, inner: K, value: V) {
    map.entry(outer).and_modify(|mp| {
        mp.insert(inner, value);
    });
}

pub fn edit_u8(map: &mut BTreeMap<u8, BTreeMap<u8, u8>>, outer: u8, inner: u8, value: u8) {
    edit_generic(map, outer, inner, value)
}

pub fn local_capture(map: &mut BTreeMap<u8, BTreeMap<u8, u8>>, outer: u8, inner: u8) {
    let extra = 7u8;
    let write = |mp: &mut BTreeMap<u8, u8>| {
        mp.insert(inner, extra);
    };
    map.entry(outer).and_modify(write);
}

pub fn capture_mut(map: &mut BTreeMap<u8, BTreeMap<u8, u8>>, outer: u8, inner: u8) {
    let mut total = 0u8;
    map.entry(outer).and_modify(|mp| {
        total += 1;
        mp.insert(inner, total);
    });
}

pub fn chained(map: &mut BTreeMap<u8, BTreeMap<u8, u8>>, outer: u8, inner: u8, value: u8) {
    map.entry(outer).and_modify(|mp| {
        mp.insert(inner, value);
    }).or_default();
}
'''

ORACLE_MAIN = r'''
fn print_map(name: &str, map: &BTreeMap<u8, BTreeMap<u8, u8>>) {
    print!("{name}");
    for (outer, row) in map {
        print!(" {outer}");
        for (inner, value) in row { print!(":{inner}={value}"); }
    }
    println!();
}
fn main() {
    let mut map = BTreeMap::from([(2u8, BTreeMap::from([(1u8, 9u8)])), (5u8, BTreeMap::new())]);
    edit(&mut map, 2, 3, 7);
    print_map("insert", &map);
    edit(&mut map, 2, 3, 8);
    print_map("replace", &map);
    edit(&mut map, 4, 1, 6);
    print_map("missing", &map);
    let mut local = BTreeMap::from([(1u8, BTreeMap::new())]);
    local_capture(&mut local, 1, 2);
    print_map("local", &local);
    let mut generic = BTreeMap::from([(1u8, BTreeMap::new())]);
    edit_generic(&mut generic, 1u8, 2u8, 4u8);
    print_map("generic", &generic);
    let mut caller = BTreeMap::from([(1u8, BTreeMap::new())]);
    edit_u8(&mut caller, 1u8, 2u8, 4u8);
    print_map("caller", &caller);
}
'''


def parse_row(row):
    result = []
    for outer_part in row.split()[1:]:
        outer, *inner_parts = outer_part.split(":")
        row_values = []
        for part in inner_parts:
            inner, value = part.split("=")
            row_values.append((int(inner), int(value)))
        result.append((int(outer), row_values))
    return result


def nested_u8_map(rows):
    return "[" + ", ".join(
        f"({outer}u8, [" + ", ".join(f"({inner}u8, {value}u8)" for inner, value in row) + "])"
        for outer, row in rows
    ) + "]"


def u8_u32_map(rows):
    return "[" + ", ".join(
        f"({outer}u8, [" + ", ".join(f"({inner}u8, {value}u32)" for inner, value in row) + "])"
        for outer, row in rows
    ) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeEntryModify(unittest.TestCase):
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

    def test_and_modify_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SIMPLE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                rows[row.split()[0]] = parse_row(row)

            source = root / "input.rs"
            source.write_text(SIMPLE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["edit", "edit_generic", "edit_u8", "local_capture"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["capture_mut"]["todo"], "entry modifier capture")
            self.assertIsNotNone(items["chained"]["todo"])
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["edit_generic__u8_u8"]["todo"])

            initial = "[(2u8, [(1u8, 9u8)]), (5u8, [])]"
            test = port / "tree_entry_modify_test.blood"
            test.write_text(f'''namespace baport

test "ordered entry and modify" {{
    let map: Vec<(u8, Vec<(u8, u8)>)> = {initial}
    edit(mut map, 2u8, 3u8, 7u8)
    assert map == {nested_u8_map(rows["insert"])}
    edit(mut map, 2u8, 3u8, 8u8)
    assert map == {nested_u8_map(rows["replace"])}
    edit(mut map, 4u8, 1u8, 6u8)
    assert map == {nested_u8_map(rows["missing"])}
    let generic: Vec<(u8, Vec<(u8, u8)>)> = [(1u8, [])]
    edit_generic<u8, u8>(mut generic, 1u8, 2u8, 4u8)
    assert generic == {nested_u8_map(rows["generic"])}
    let instance: Vec<(u8, Vec<(u8, u8)>)> = [(1u8, [])]
    edit_generic__u8_u8(mut instance, 1u8, 2u8, 4u8)
    assert instance == {nested_u8_map(rows["generic"])}
    let local: Vec<(u8, Vec<(u8, u8)>)> = [(1u8, [])]
    local_capture(mut local, 1u8, 2u8)
    assert local == {nested_u8_map(rows["local"])}
    let caller: Vec<(u8, Vec<(u8, u8)>)> = [(1u8, [])]
    edit_u8(mut caller, 1u8, 2u8, 4u8)
    assert caller == {nested_u8_map(rows["caller"])}
}}
''')
            self.check_and_native(root, port, test)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_floyd_warshall_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            project = root / "fwproj"
            (project / "src").mkdir(parents=True)
            (project / "Cargo.toml").write_text('''[package]
name = "fwprobe"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2"
''')
            (project / "src/lib.rs").write_text(
                f"#[path = {json.dumps(str(REAL_SOURCE.resolve()))}]\nmod fw;\n"
                "pub use fw::floyd_warshall;\n"
                "pub fn fw_u8(graph: &std::collections::BTreeMap<u8, std::collections::BTreeMap<u8, u32>>) -> std::collections::BTreeMap<u8, std::collections::BTreeMap<u8, u32>> { floyd_warshall(graph) }\n"
            )
            (project / "src/main.rs").write_text(r'''
use std::collections::BTreeMap;
fn print_map(name: &str, map: &BTreeMap<u8, BTreeMap<u8, u32>>) {
    print!("{name}");
    for (outer, row) in map {
        print!(" {outer}");
        for (inner, value) in row { print!(":{inner}={value}"); }
    }
    println!();
}
fn main() {
    let mut single = BTreeMap::new();
    single.insert(0u8, BTreeMap::new());
    print_map("single", &fwprobe::floyd_warshall(&single));
    let mut edge = BTreeMap::new();
    for (a, b, cost) in [(0u8, 1u8, 2u32), (1, 0, 2), (1, 2, 3), (2, 1, 3)] {
        edge.entry(a).or_insert_with(BTreeMap::new).insert(b, cost);
    }
    print_map("edge", &fwprobe::floyd_warshall(&edge));
    print_map("caller", &fwprobe::fw_u8(&edge));
    let mut directed = BTreeMap::new();
    for (a, b, cost) in [(0u8, 1u8, 5u32), (0, 2, 10), (1, 2, 3), (2, 3, 1), (3, 1, 1)] {
        directed.entry(a).or_insert_with(BTreeMap::new).insert(b, cost);
    }
    print_map("directed", &fwprobe::floyd_warshall(&directed));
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
                rows[row.split()[0]] = parse_row(row)

            port = root / "port"
            self.translate(project / "Cargo.toml", port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["floyd_warshall"]["todo"])
            self.assertIsNone(items["fw_u8"]["todo"])
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["floyd_warshall__u8_u32"]["todo"])

            edge_input_rows = [(0, [(1, 2)]), (1, [(0, 2), (2, 3)]), (2, [(1, 3)])]
            directed_input_rows = [(0, [(1, 5), (2, 10)]), (1, [(2, 3)]), (2, [(3, 1)]), (3, [(1, 1)])]
            edge_input = u8_u32_map(edge_input_rows)
            directed_input = u8_u32_map(directed_input_rows)
            test = port / "floyd_test.blood"
            test.write_text(f'''namespace baport

impl BaTrait_num_traits_Zero for u32 {{
    fn zero() -> u32 {{ 0u32 }}
}}

test "real floyd warshall" {{
    assert floyd_warshall<u8, u32>([(0u8, [])]) == {u8_u32_map(rows["single"])}
    let edge_input: Vec<(u8, Vec<(u8, u32)>)> = {edge_input}
    let edge_out: Vec<(u8, Vec<(u8, u32)>)> = {u8_u32_map(rows["edge"])}
    assert floyd_warshall<u8, u32>(edge_input) == edge_out
    assert floyd_warshall__u8_u32(edge_input) == edge_out
    assert fw_u8(edge_input) == {u8_u32_map(rows["caller"])}
    assert floyd_warshall<u8, u32>({directed_input}) == {u8_u32_map(rows["directed"])}
}}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
