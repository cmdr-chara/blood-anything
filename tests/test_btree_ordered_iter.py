import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
use std::collections::BTreeMap;
use std::ops::Add;

pub fn build(pairs: &[(u8, u64)]) -> BTreeMap<u8, u64> {
    let mut map = BTreeMap::new();
    for &(key, value) in pairs {
        map.insert(key, value);
    }
    map
}

pub fn iter_sum(map: &BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for (k, v) in map.iter() { out = out * 1000 + *k as u64 * 100 + *v; }
    out
}

pub fn direct_sum(map: &BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for (k, v) in map { out = out * 1000 + *k as u64 * 100 + *v; }
    out
}

pub fn key_sum(map: &BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for k in map.keys() { out = out * 1000 + *k as u64; }
    out
}

pub fn value_sum(map: &BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for v in map.values() { out = out * 1000 + *v; }
    out
}

pub fn text_map() -> BTreeMap<u8, String> {
    let mut text = BTreeMap::new();
    text.insert(2u8, "abcd".to_owned());
    text.insert(1u8, "xy".to_owned());
    text
}

pub fn string_lens(map: &BTreeMap<u8, String>) -> u64 {
    let mut out = 0;
    for (_, v) in map.iter() { out = out * 1000 + v.len() as u64; }
    out
}

pub fn generic_iter<V: Ord + Copy>(map: &BTreeMap<V, u64>) -> u64 {
    let mut out = 0;
    for (_, v) in map.iter() { out = out * 1000 + *v; }
    out
}

pub fn generic_direct<V: Ord + Copy>(map: &BTreeMap<V, u64>) -> u64 {
    let mut out = 0;
    for (_, v) in map { out = out * 1000 + *v; }
    out
}

pub fn generic_caller(map: &BTreeMap<u8, u64>) -> u64 {
    generic_iter(map)
}

pub fn nested_len<V: Ord + Copy>(graph: &BTreeMap<V, BTreeMap<V, u64>>) -> u64 {
    let mut out = 0;
    for (_, edges) in graph.iter() {
        for (_, weight) in edges.iter() { out = out * 1000 + *weight; }
    }
    out
}

pub fn into_iter_sum(map: &BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for (k, v) in map.into_iter() { out = out * 1000 + *k as u64 * 100 + *v; }
    out
}

pub fn consume_sum(map: BTreeMap<u8, u64>) -> u64 {
    let mut out = 0;
    for (k, v) in map.into_iter() { out = out * 1000 + k as u64 * 100 + v; }
    out
}

pub fn guarded_add<T: Copy + Add<Output = T> + Ord>(x: Option<T>, d: T) -> bool {
    match x {
        Some(y) if y + d >= y => true,
        _ => false,
    }
}

pub struct Observed(pub u64);
impl Clone for Observed {
    fn clone(&self) -> Self { Observed(self.0 + 1) }
}
pub fn observed_len(map: &BTreeMap<u8, Observed>) -> u64 {
    let mut out = 0;
    for (_, v) in map.iter() { out = out * 1000 + v.0; }
    out
}

pub struct CopyObserved(pub u64);
impl Clone for CopyObserved {
    fn clone(&self) -> Self { CopyObserved(self.0 + 1) }
}
impl Copy for CopyObserved {}
pub fn copy_observed_len<V: Ord + Copy>(map: &BTreeMap<V, CopyObserved>) -> u64 {
    let mut out = 0;
    for (_, v) in map.iter() { out = out * 1000 + v.0; }
    out
}
'''

ORACLE_MAIN = r'''
fn main() {
    let pairs = [(3u8, 7u64), (1, 5), (2, 11)];
    let map = build(&pairs);
    println!("iter {}", iter_sum(&map));
    println!("direct {}", direct_sum(&map));
    println!("keys {}", key_sum(&map));
    println!("values {}", value_sum(&map));
    println!("generic {}", generic_iter(&map));
    println!("generic_direct {}", generic_direct(&map));
    println!("caller {}", generic_caller(&map));
    println!("intoiter {}", into_iter_sum(&map));
    println!("consume {}", consume_sum(build(&pairs)));
    let mut text = BTreeMap::new();
    text.insert(2u8, "abcd".to_owned());
    text.insert(1u8, "xy".to_owned());
    println!("text {}", string_lens(&text));
    let mut graph: BTreeMap<u8, BTreeMap<u8, u64>> = BTreeMap::new();
    let mut left = BTreeMap::new();
    left.insert(2u8, 3u64);
    left.insert(3u8, 4u64);
    let mut right = BTreeMap::new();
    right.insert(1u8, 5u64);
    graph.insert(2u8, right);
    graph.insert(1u8, left);
    println!("nested {}", nested_len(&graph));
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class BTreeOrderedIter(unittest.TestCase):
    def translate(self, source: Path, port: Path):
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_ordered_iteration_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree_iter.rs"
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
            rows = dict(row.split() for row in subprocess.check_output([binary], text=True).splitlines())

            port = root / "port"
            report = self.translate(source, port)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "build", "iter_sum", "text_map", "direct_sum", "key_sum", "value_sum", "string_lens",
                "generic_iter", "generic_direct", "generic_caller", "nested_len",
                "into_iter_sum", "consume_sum",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["observed_len"]["todo"], "ordered map iterator data")
            self.assertEqual(items["copy_observed_len"]["todo"], "ordered map iterator data")
            self.assertEqual(items["guarded_add"]["todo"], "match guard")

            test = port / "tree_iter_test.blood"
            test.write_text(f'''namespace baport

test "ordered tree iteration" {{
    let map = build([(3u8, 7u64), (1u8, 5u64), (2u8, 11u64)])
    assert iter_sum(map) == {rows["iter"]}u64
    assert direct_sum(map) == {rows["direct"]}u64
    assert key_sum(map) == {rows["keys"]}u64
    assert value_sum(map) == {rows["values"]}u64
    assert generic_iter<u8>(map) == {rows["generic"]}u64
    assert generic_iter__u8(map) == {rows["generic"]}u64
    assert generic_direct<u8>(map) == {rows["generic_direct"]}u64
    assert generic_caller(map) == {rows["caller"]}u64
    assert into_iter_sum(map) == {rows["intoiter"]}u64
    assert consume_sum(build([(3u8, 7u64), (1u8, 5u64), (2u8, 11u64)])) == {rows["consume"]}u64
    let text = text_map()
    assert string_lens(text) == {rows["text"]}u64
    let graph: Vec<(u8, Vec<(u8, u64)>)> = [
        (1u8, [(2u8, 3u64), (3u8, 4u64)]),
        (2u8, [(1u8, 5u64)]),
    ]
    assert nested_len<u8>(graph) == {rows["nested"]}u64
}}
''')

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
            self.assertIn("refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
