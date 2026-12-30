import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OrderedCursors(unittest.TestCase):
    def test_btree_cursor_wrappers_order_and_generic_body(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "cursors.rs"
            source.write_text(r"""
use std::collections::{btree_map, BTreeMap};

pub struct Table { map: BTreeMap<String, u32> }

pub struct Pairs<'a> { iter: btree_map::Iter<'a, String, u32> }
impl<'a> Iterator for Pairs<'a> {
    type Item = (&'a String, &'a u32);
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
    fn size_hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}
impl<'a> DoubleEndedIterator for Pairs<'a> {
    fn next_back(&mut self) -> Option<Self::Item> { self.iter.next_back() }
}
impl<'a> ExactSizeIterator for Pairs<'a> {
    fn len(&self) -> usize { self.iter.len() }
}

pub struct Keys<'a> { iter: btree_map::Keys<'a, String, u32> }
impl<'a> Iterator for Keys<'a> {
    type Item = &'a String;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
}

pub struct Values<'a> { iter: btree_map::Values<'a, String, u32> }
impl<'a> Iterator for Values<'a> {
    type Item = &'a u32;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
}

pub struct OwnedPairs { iter: btree_map::IntoIter<String, u32> }
impl Iterator for OwnedPairs {
    type Item = (String, u32);
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
}
impl DoubleEndedIterator for OwnedPairs {
    fn next_back(&mut self) -> Option<Self::Item> { self.iter.next_back() }
}

pub struct OwnedValues { iter: btree_map::IntoValues<String, u32> }
impl Iterator for OwnedValues {
    type Item = u32;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
}

pub struct ProjectedCursor {
    iter: <BTreeMap<String, u32> as IntoIterator>::IntoIter,
    value: Option<u32>,
}
impl ProjectedCursor {
    fn new(map: BTreeMap<String, u32>) -> Self {
        Self { iter: map.into_iter(), value: None }
    }
    fn take_value(&mut self) -> Option<u32> {
        match self.iter.next() {
            Some((_, value)) => {
                self.value = Some(value);
                self.value.take()
            }
            None => None,
        }
    }
}

impl Table {
    fn make(n: u32) -> Table {
        let mut map = BTreeMap::new();
        map.insert("ccc".to_string(), n + 4);
        map.insert("a".to_string(), n);
        map.insert("bb".to_string(), n + 2);
        Table { map }
    }
    fn pairs(&self) -> Pairs<'_> { Pairs { iter: self.map.iter() } }
    fn keys(&self) -> Keys<'_> { Keys { iter: self.map.keys() } }
    fn values(&self) -> Values<'_> { Values { iter: self.map.values() } }
    fn into_pairs(self) -> OwnedPairs { OwnedPairs { iter: self.map.into_iter() } }
    fn into_values(self) -> OwnedValues { OwnedValues { iter: self.map.into_values() } }
}
impl<'a> IntoIterator for &'a Table {
    type Item = (&'a String, &'a u32);
    type IntoIter = Pairs<'a>;
    fn into_iter(self) -> Pairs<'a> { self.pairs() }
}

pub fn projected(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("bb".to_string(), n + 1);
    map.insert("a".to_string(), n);
    let mut cursor = ProjectedCursor::new(map);
    cursor.take_value().unwrap() + cursor.take_value().unwrap()
}

pub fn ordered_loop(n: u32) -> u32 {
    let table = Table::make(n);
    let mut total = 0;
    for (_, value) in &table {
        total += *value;
    }
    total
}

pub fn ordered(n: u32) -> u32 {
    let table = Table::make(n);
    let mut it = table.pairs();
    let first = it.next().unwrap();
    let last = it.next_back().unwrap();
    let hint = it.size_hint();
    *first.1 + *last.1 + it.len() as u32 + hint.0 as u32 + hint.1.unwrap() as u32
}

pub fn keys_and_values(n: u32) -> u32 {
    let table = Table::make(n);
    let mut keys = table.keys();
    let mut values = table.values();
    keys.next().unwrap().len() as u32 + keys.next().unwrap().len() as u32 + *values.next().unwrap()
}

pub fn temporary_key(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(9u32, n + 20);
    map.insert(1u32, n);
    *map.keys().next().unwrap()
}

pub fn temporary_back(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(9u32, n + 20);
    map.insert(1u32, n);
    *map.keys().next_back().unwrap()
}

pub fn temporary_owned(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(9u32, n + 20);
    map.insert(1u32, n);
    let (_, value) = map.into_iter().next().unwrap();
    value
}

pub fn owned(n: u32) -> u32 {
    let table = Table::make(n);
    let mut it = table.into_pairs();
    let first = it.next().unwrap();
    let last = it.next_back().unwrap();
    first.1 + last.1 + first.0.len() as u32 + last.0.len() as u32
}

pub fn owned_values(n: u32) -> u32 {
    let table = Table::make(n);
    let mut values = table.into_values();
    values.next().unwrap() + values.next().unwrap()
}

pub fn generic_pair<K: Copy + Ord, V: Copy>(map: BTreeMap<K, V>) -> (V, V) {
    let mut it = map.iter();
    let first = it.next().unwrap();
    let last = it.next_back().unwrap();
    if first.0 <= last.0 { (*first.1, *last.1) } else { (*last.1, *first.1) }
}

pub fn generic_specialized(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(9u32, n + 20);
    map.insert(1u32, n);
    let (first, last) = generic_pair(map);
    first + last
}

pub fn generic_temporary<K: Copy + Ord, V: Copy>(map: BTreeMap<K, V>) -> (K, V) {
    map.into_iter().next().unwrap()
}

pub fn generic_temporary_specialized(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(9u32, n + 20);
    map.insert(1u32, n);
    generic_temporary(map).1
}

pub fn mutable_values(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(1, n);
    let mut values = map.values_mut();
    *values.next().unwrap()
}

pub fn mutable_pairs(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(1, n);
    let mut pairs = map.iter_mut();
    *pairs.next().unwrap().1
}

pub fn cell_snapshot(n: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert(1, std::cell::Cell::new(n));
    let mut it = map.iter();
    it.next().unwrap().1.get()
}

pub fn cell_keys(map: &BTreeMap<u32, std::cell::Cell<u32>>) -> usize {
    map.keys().len()
}

pub fn reverse_iter(map: BTreeMap<core::cmp::Reverse<u32>, u32>) -> u32 {
    let mut it = map.iter();
    *it.next().unwrap().1
}

pub struct ManualClone(pub u32);
impl Clone for ManualClone {
    fn clone(&self) -> Self { ManualClone(self.0 + 0) }
}
pub fn manual_clone_iter(map: BTreeMap<u32, ManualClone>) -> u32 {
    let mut it = map.iter();
    it.next().unwrap().1.0
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 352)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "Pairs__a__next", "Pairs__a__size_hint", "Pairs__a__next_back", "Pairs__a__len",
                "Keys__a__next", "Values__a__next", "OwnedPairs_next", "OwnedPairs_next_back",
                "OwnedValues_next", "Table_pairs", "Table_keys", "Table_values",
                "Table_into_pairs", "Table_into_values", "__a_Table_into_iter", "ordered_loop", "ProjectedCursor_new", "ProjectedCursor_take_value", "projected", "generic_pair",
                "temporary_key", "temporary_back", "temporary_owned", "generic_temporary",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["mutable_values", "mutable_pairs", "cell_snapshot", "cell_keys", "reverse_iter", "manual_clone_iter"]:
                self.assertTrue(items[name]["todo"], name)
            self.assertEqual(items["reverse_iter"]["todo"], "ordered cursor key ordering")
            self.assertEqual(items["manual_clone_iter"]["todo"], "ordered cursor snapshot clone")

            (port / "generic_test.blood").write_text("""namespace baport
test "direct generic ordered cursor" {
    assert generic_pair<u32, u32>([(1, 10), (7, 30)]) == (10, 30)
    assert generic_pair<u16, i32>([(1u16, 40), (9u16, -3)]) == (40, -3)
    assert generic_temporary<u32, u32>([(1, 10), (7, 30)]) == (1, 10)
    assert generic_temporary<u16, i32>([(1u16, 40), (9u16, -3)]) == (1u16, 40)
    assert generic_temporary__u32_u32([(1, 10), (7, 30)]) == (1, 10)
    assert generic_temporary_specialized(10) == 10
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "blood-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
