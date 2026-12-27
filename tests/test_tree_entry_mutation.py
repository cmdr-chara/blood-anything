import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
use std::collections::BTreeMap;

pub struct Holder {
    pub tree: BTreeMap<u8, u64>,
}

pub fn count(tree: &mut BTreeMap<u8, u64>, key: u8) {
    *tree.entry(key).or_insert(0) += 1;
}
pub fn count_generic<K: Ord + Copy>(tree: &mut BTreeMap<K, u64>, key: K) {
    *tree.entry(key).or_insert(0) += 1;
}
pub fn count_u8(tree: &mut BTreeMap<u8, u64>, key: u8) { count_generic(tree, key) }
pub fn count_field(holder: &mut Holder, key: u8) { count(&mut holder.tree, key) }
pub fn order(tree: &mut BTreeMap<u8, u64>, log: &mut u64, key: u8) {
    *tree.entry({ *log = *log * 10 + 1; key }).or_insert({ *log = *log * 10 + 2; 40 }) += { *log = *log * 10 + 3; 2 };
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub struct ManualKey(pub u8);
impl Ord for ManualKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn count_manual(tree: &mut BTreeMap<ManualKey, u64>, key: ManualKey) {
    *tree.entry(key).or_insert(0) += 1;
}
pub fn count_string(tree: &mut BTreeMap<String, u64>, key: String) {
    *tree.entry(key).or_insert(0) += 1;
}
'''

ORACLE_MAIN = r'''
fn emit_tree(name: &str, tree: &BTreeMap<u8, u64>) {
    print!("{name}");
    for (key, value) in tree { print!(" {key}:{value}"); }
    println!();
}
fn main() {
    let mut tree = BTreeMap::new();
    for key in [2u8, 1, 2, 3, 1, 1] { count(&mut tree, key); }
    emit_tree("count", &tree);
    let mut generic = BTreeMap::new();
    count_generic(&mut generic, 3u8);
    count_u8(&mut generic, 3u8);
    count_u8(&mut generic, 1u8);
    emit_tree("generic", &generic);
    let mut ordered = BTreeMap::new();
    let mut log = 0u64;
    order(&mut ordered, &mut log, 1);
    println!("orderabsent {log} {}", ordered[&1]);
    order(&mut ordered, &mut log, 1);
    println!("orderpresent {log} {}", ordered[&1]);
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeEntryMutation(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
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

    def test_ordered_entry_mutation_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree_entry.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["count", "count_generic", "count_u8", "count_field", "order"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["count_manual"]["todo"], "entry mutation key")
            self.assertEqual(items["count_string"]["todo"], "entry mutation shape")

            def entries_assertions(binding, expected):
                lines = [f"assert {binding}.len() == {len(expected)}u64"]
                for at, pair in enumerate(expected):
                    key, value = pair.split(":")
                    lines.append(f"assert {binding}[{at}].0 == {key}u8")
                    lines.append(f"assert {binding}[{at}].1 == {value}u64")
                return lines

            assertions = ["let counted: Vec<(u8, u64)> = []"]
            for key in [2, 1, 2, 3, 1, 1]:
                assertions.append(f"count(mut counted, {key}u8)")
            assertions += entries_assertions("counted", rows["count"])
            assertions.extend([
                "let generic: Vec<(u8, u64)> = []",
                "count_generic<u8>(mut generic, 3u8)",
                "count_generic__u8(mut generic, 3u8)",
                "count_u8(mut generic, 1u8)",
            ])
            assertions += entries_assertions("generic", rows["generic"])
            assertions.extend([
                "let holder: Holder = Holder { tree: [] }",
                "count_field(mut holder, 4u8)",
                "count_field(mut holder, 4u8)",
                "assert holder.tree.len() == 1",
                "assert holder.tree[0].1 == 2u64",
                "let ordered: Vec<(u8, u64)> = []",
                "let log: u64 = 0",
                "order(mut ordered, mut log, 1u8)",
                f"assert log == {rows['orderabsent'][0]}u64",
                f"assert ordered[0].1 == {rows['orderabsent'][1]}u64",
                "order(mut ordered, mut log, 1u8)",
                f"assert log == {rows['orderpresent'][0]}u64",
                f"assert ordered[0].1 == {rows['orderpresent'][1]}u64",
            ])
            test = port / "tree_entry_test.blood"
            test.write_text("namespace baport\n\ntest \"ordered entry mutation\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_prufer_decode_shape_is_type_driven(self):
        real = CHECKOUT / "src/graph/prufer_code.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(real, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            # The entry mutation itself no longer blocks the real body. Any
            # remaining failure must come from the independent priority queue.
            self.assertNotEqual(items["prufer_decode"]["todo"], "method std::collections::btree_map::Entry::<'a, K, V, A>::or_insert")


if __name__ == "__main__":
    unittest.main()
