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
use std::cell::Cell;

pub fn degree<V: Ord + Copy>(tree: &BTreeMap<V, Vec<V>>, key: V) -> usize { tree[&key].len() }
pub fn degree_u8(tree: &BTreeMap<u8, Vec<u8>>, key: u8) -> usize { degree(tree, key) }
pub fn scalar<V: Ord + Copy>(tree: &BTreeMap<V, u64>, key: V) -> u64 { tree[&key] }
pub fn scalar_u8(tree: &BTreeMap<u8, u64>, key: u8) -> u64 { scalar(tree, key) }
pub fn key_effect(tree: &BTreeMap<u8, u64>, log: &mut u64, key: u8) -> u64 {
    tree[&{ *log = *log * 10 + key as u64; key }]
}
pub fn cell_value(tree: &BTreeMap<u8, Cell<u64>>, key: u8) -> u64 { tree[&key].get() }
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub struct ManualKey(pub u8);
impl Ord for ManualKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn manual_key(tree: &BTreeMap<ManualKey, u64>, key: ManualKey) -> u64 { tree[&key] }
'''

ORACLE_MAIN = r'''
fn main() {
    let tree = BTreeMap::from([(1u8, vec![2u8, 3]), (4, vec![5]), (7, vec![])]);
    println!("degree {}", degree(&tree, 1));
    println!("degreecaller {}", degree_u8(&tree, 4));
    let scalars = BTreeMap::from([(1u8, 30u64), (4, 40), (7, 70)]);
    println!("scalar {}", scalar(&scalars, 7));
    println!("scalarcaller {}", scalar_u8(&scalars, 1));
    let mut log = 2u64;
    println!("effect {} {}", key_effect(&scalars, &mut log, 4), log);
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeIndex(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test, panic=False):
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
        output = native.stdout + native.stderr
        if panic:
            self.assertNotEqual(native.returncode, 0, output)
            self.assertIn("failed=1", output)
            self.assertIn("assertion_failed", output)
        else:
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)

    def test_ordered_index_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree_index.rs"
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
            for line in subprocess.check_output([binary], text=True).splitlines():
                parts = line.split()
                rows[parts[0]] = parts[1:]
            self.assertEqual(rows, {
                "degree": ["2"],
                "degreecaller": ["1"],
                "scalar": ["70"],
                "scalarcaller": ["30"],
                "effect": ["40", "24"],
            })

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["degree", "degree_u8", "scalar", "scalar_u8", "key_effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_value"]["todo"], "map index requires a snapshot")
            self.assertEqual(items["manual_key"]["todo"], "map edit requires a direct receiver and an ordered scalar key")

            test = port / "tree_index_test.blood"
            test.write_text('''namespace baport

test "ordered map index" {
    let tree: Vec<(u8, Vec<u8>)> = [(1u8, [2u8, 3u8]), (4u8, [5u8]), (7u8, [])]
    assert degree<u8>(tree, 1u8) == 2u64
    assert degree__u8(tree, 4u8) == 1u64
    assert degree_u8(tree, 4u8) == 1u64
    assert degree<u8>(tree, 7u8) == 0u64
    let scalars: Vec<(u8, u64)> = [(1u8, 30u64), (4u8, 40u64), (7u8, 70u64)]
    assert scalar<u8>(scalars, 7u8) == 70u64
    assert scalar__u8(scalars, 4u8) == 40u64
    assert scalar_u8(scalars, 1u8) == 30u64
    let log: u64 = 2
    assert key_effect(scalars, mut log, 4u8) == 40u64
    assert log == 24u64
}
''')
            self.check_and_native(root, port, test)

            panic_test = port / "tree_index_panic_test.blood"
            panic_test.write_text('''namespace baport

test "missing ordered index panics" {
    let scalars: Vec<(u8, u64)> = [(1u8, 30u64)]
    let _ = scalar<u8>(scalars, 2u8)
}
''')
            self.check_and_native(root, port, panic_test, panic=True)

    def test_real_prufer_encode_reaches_independent_set_lookup(self):
        real = CHECKOUT / "src/graph/prufer_code.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(real, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertNotEqual(items["prufer_encode"]["todo"], "map index requires a snapshot")


    def test_real_huffman_encode_direct_generic(self):
        real = CHECKOUT / "src/general/huffman_encoding.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text("#[path=" + json.dumps(str(real)) + "]\npub mod huffman_encoding;\n")
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["huffman_encoding::HuffmanDictionary::<T>::encode"]["todo"])
            test = port / "huffman_encode_test.blood"
            test.write_text('''namespace baport

test "real huffman encode" {
    let root: HuffmanNodeView<u8> = HuffmanNodeView<u8> { symbol: Option<u8>.None, frequency: 0u64 }
    let dict: HuffmanDictionaryView<u8> = HuffmanDictionaryView<u8> {
        alphabet: [
            (97u8, HuffmanValue { value: 1u64, bits: 1u32 }),
            (98u8, HuffmanValue { value: 2u64, bits: 2u32 }),
            (99u8, HuffmanValue { value: 0u64, bits: 2u32 }),
        ],
        root: root,
    }
    let out: HuffmanEncoding = huffman_encoding__HuffmanDictionary_T__encode<u8>(dict, [97u8, 98u8, 99u8])
    assert out.num_bits == 5u64
    assert out.data == [5u64]
    let out2: HuffmanEncoding = huffman_encoding__HuffmanDictionary_T__encode<u8>(dict, [99u8, 98u8, 97u8, 97u8, 98u8, 99u8])
    assert out2.num_bits == 10u64
    assert out2.data == [184u64]
}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
