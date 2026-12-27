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

pub fn dec(map: &mut BTreeMap<u8, u64>, key: u8) -> u64 {
    let cnt = map.get_mut(&key).unwrap();
    *cnt -= 1;
    *cnt
}
pub fn dec_generic<K: Ord + Copy>(map: &mut BTreeMap<K, u64>, key: K) -> u64 {
    let cnt = map.get_mut(&key).unwrap();
    *cnt -= 1;
    *cnt
}
pub fn dec_caller(map: &mut BTreeMap<u8, u64>, key: u8) -> u64 { dec_generic(map, key) }
pub fn dec_twice(map: &mut BTreeMap<u8, u64>, key: u8) -> u64 {
    let cnt = map.get_mut(&key).unwrap();
    *cnt -= 1;
    if *cnt == 0 { *cnt = 9; }
    *cnt
}
pub fn key_effect(map: &mut BTreeMap<u8, u64>, log: &mut u64, key: u8) -> u64 {
    let cnt = map.get_mut({ *log = *log * 10 + key as u64; &key }).unwrap();
    *cnt -= 1;
    *cnt
}
pub fn dec_direct(map: &mut BTreeMap<u8, u64>, key: u8) {
    *map.get_mut(&key).unwrap() -= 1;
}
pub fn direct_effect(map: &mut BTreeMap<u8, u64>, log: &mut u64, key: u8, rhs: u64) {
    *map.get_mut({ *log = *log * 10 + key as u64; &key }).unwrap() += { *log = *log * 10 + 3; rhs };
}
pub fn dec_cell(map: &mut BTreeMap<u8, Cell<u64>>, key: u8) {
    let cnt = map.get_mut(&key).unwrap();
    cnt.set(cnt.get() - 1);
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub struct ManualKey(pub u8);
impl Ord for ManualKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn dec_manual(map: &mut BTreeMap<ManualKey, u64>, key: ManualKey) -> u64 {
    let cnt = map.get_mut(&key).unwrap();
    *cnt -= 1;
    *cnt
}
'''

ORACLE_MAIN = r'''
fn emit_tree(name: &str, tree: &BTreeMap<u8, u64>, value: u64) {
    print!("{name} {value}");
    for (key, value) in tree { print!(" {key}:{value}"); }
    println!();
}
fn main() {
    let mut tree = BTreeMap::from([(1u8, 3u64), (2, 4), (5, 6)]);
    let value = dec(&mut tree, 2);
    emit_tree("dec", &tree, value);
    let mut generic = BTreeMap::from([(1u8, 3u64), (2, 4), (5, 6)]);
    let value = dec_generic(&mut generic, 5u8);
    emit_tree("generic", &generic, value);
    let mut twice = BTreeMap::from([(1u8, 1u64), (2, 4)]);
    let value = dec_twice(&mut twice, 1);
    emit_tree("twice", &twice, value);
    let mut effect = BTreeMap::from([(1u8, 3u64), (7, 8)]);
    let mut log = 2u64;
    let value = key_effect(&mut effect, &mut log, 7);
    println!("effect {value} {log} {}", effect[&7]);
    let mut direct = BTreeMap::from([(1u8, 3u64), (2, 4)]);
    dec_direct(&mut direct, 2);
    println!("direct {}", direct[&2]);
    let mut direct_effect_map = BTreeMap::from([(1u8, 3u64), (7, 8)]);
    let mut log = 2u64;
    direct_effect(&mut direct_effect_map, &mut log, 7, 5);
    println!("directeffect {} {}", direct_effect_map[&7], log);
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeGetMut(unittest.TestCase):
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

    def test_ordered_get_mut_alias_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree_get_mut.rs"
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
            self.assertEqual(rows["dec"][0], "3")
            self.assertEqual(rows["generic"][0], "5")
            self.assertEqual(rows["twice"][0], "9")
            self.assertEqual(rows["effect"], ["7", "27", "7"])
            self.assertEqual(rows["direct"], ["3"])
            self.assertEqual(rows["directeffect"], ["13", "237"])

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["dec", "dec_generic", "dec_caller", "dec_twice", "key_effect", "dec_direct", "direct_effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["dec_cell"]["todo"], "mutable map lookup requires ordered snapshot data")
            self.assertEqual(items["dec_manual"]["todo"], "mutable map lookup requires ordered snapshot data")

            test = port / "tree_get_mut_test.blood"
            test.write_text('''namespace baport

test "ordered get_mut alias" {
    let tree: Vec<(u8, u64)> = [(1u8, 3u64), (2u8, 4u64), (5u8, 6u64)]
    assert dec(mut tree, 2u8) == 3u64
    assert tree[1].1 == 3u64
    let generic: Vec<(u8, u64)> = [(1u8, 3u64), (2u8, 4u64), (5u8, 6u64)]
    assert dec_generic<u8>(mut generic, 5u8) == 5u64
    assert generic[2].1 == 5u64
    let specialized: Vec<(u8, u64)> = [(1u8, 3u64), (2u8, 4u64), (5u8, 6u64)]
    assert dec_generic__u8(mut specialized, 2u8) == 3u64
    assert specialized[1].1 == 3u64
    let called: Vec<(u8, u64)> = [(1u8, 3u64), (2u8, 4u64)]
    assert dec_caller(mut called, 1u8) == 2u64
    assert called[0].1 == 2u64
    let twice: Vec<(u8, u64)> = [(1u8, 1u64), (2u8, 4u64)]
    assert dec_twice(mut twice, 1u8) == 9u64
    assert twice[0].1 == 9u64
    let effect: Vec<(u8, u64)> = [(1u8, 3u64), (7u8, 8u64)]
    let log: u64 = 2
    assert key_effect(mut effect, mut log, 7u8) == 7u64
    assert log == 27u64
    assert effect[1].1 == 7u64
    let direct: Vec<(u8, u64)> = [(1u8, 3u64), (2u8, 4u64)]
    dec_direct(mut direct, 2u8)
    assert direct[1].1 == 3u64
    let direct_effect_map: Vec<(u8, u64)> = [(1u8, 3u64), (7u8, 8u64)]
    let direct_log: u64 = 2
    direct_effect(mut direct_effect_map, mut direct_log, 7u8, 5u64)
    assert direct_effect_map[1].1 == 13u64
    assert direct_log == 237u64
}
''')
            self.check_and_native(root, port, test)

            panic_test = port / "tree_get_mut_panic_test.blood"
            panic_test.write_text('''namespace baport

test "missing mutable key panics" {
    let missing: Vec<(u8, u64)> = [(1u8, 3u64)]
    let _ = dec(mut missing, 2u8)
}
''')
            self.check_and_native(root, port, panic_test, panic=True)

    def test_real_prufer_encode_and_decode_direct_generic(self):
        real = CHECKOUT / "src/graph/prufer_code.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(real, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["prufer_decode"]["todo"])
            test = port / "prufer_decode_test.blood"
            test.write_text('''namespace baport

test "real prufer decode" {
    let a: Vec<(u8, Vec<u8>)> = prufer_decode<u8>([3u8, 3u8, 2u8, 2u8, 1u8], [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8])
    assert a.len() == 7u64
    assert a[0].0 == 1u8
    assert a[0].1 == [3u8, 2u8]
    assert a[1].1 == [5u8, 4u8, 1u8]
    assert a[2].1 == [7u8, 6u8, 1u8]
    assert a[3].1 == [2u8]
    assert a[4].1 == [2u8]
    assert a[5].1 == [3u8]
    assert a[6].1 == [3u8]
    let b: Vec<(u8, Vec<u8>)> = prufer_decode<u8>([], [1u8, 2u8])
    assert b.len() == 2u64
    assert b[0].1 == [2u8]
    assert b[1].1 == [1u8]
    let tree: Vec<(u8, Vec<u8>)> = [
        (1u8, [2u8, 3u8]),
        (2u8, [1u8, 4u8, 5u8]),
        (3u8, [1u8, 6u8, 7u8]),
        (4u8, [2u8]),
        (5u8, [2u8]),
        (6u8, [3u8]),
        (7u8, [3u8]),
    ]
    assert prufer_encode<u8>(tree) == [3u8, 3u8, 2u8, 2u8, 1u8]
    let path: Vec<(u8, Vec<u8>)> = [
        (1u8, [2u8]), (2u8, [1u8, 3u8]), (3u8, [2u8, 4u8]), (4u8, [3u8, 5u8]), (5u8, [4u8, 6u8]),
        (6u8, [5u8, 7u8]), (7u8, [6u8, 8u8]), (8u8, [7u8, 9u8]), (9u8, [8u8, 10u8]), (10u8, [9u8]),
    ]
    assert prufer_encode<u8>(path) == [9u8, 8u8, 7u8, 6u8, 5u8, 4u8, 3u8, 2u8]
}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
