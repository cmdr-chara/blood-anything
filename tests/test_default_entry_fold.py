"""Default builders for the remaining items of a Vec cursor."""

import json
from pathlib import Path
import tempfile
import unittest

from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_random_state import KEYS
from test_typed import installed


ORACLE = """
use itertools::Itertools;
fn main() {
    for data in [vec![], vec![2, 1, 0], vec![2, 0, 2, 1, 3], vec![1, 1, 1, 1]] {
        let mut it = data.clone().into_iter();
        let unique = it.all_unique();
        let counts = data.clone().into_iter().counts();
        let mut n = 0;
        let projected = data.clone().into_iter().counts_by(|x| { n += 1; (x + n) % 4 });
        let groups = data.iter().map(|&x| (x / 2, x)).into_group_map();
        let by = data.clone().into_iter().into_group_map_by(|&x| x % 2);
        println!("{data:?}|{unique}|{:?}|{n}", it.as_slice());
        for key in 0..4 {
            println!("{}|{}|{:?}|{:?}",
                     counts.get(&key).unwrap_or(&0), projected.get(&key).unwrap_or(&0),
                     groups.get(&key).cloned().unwrap_or_default(),
                     by.get(&key).cloned().unwrap_or_default());
        }
    }
}
"""


def compare(index, lines):
    values, unique, remaining, calls = lines[0].split("|")
    pairs = [(v // 2, v) for v in json.loads(values)]
    case = f"""
test "default hash builders {index}" {{
    provide {{ ScriptKeys }} {{
        let start = AuditKeys.draws()
        let input: Vec<i32> = {values}
        assert all_unique<i32>(mut input) == {unique}
        assert AuditKeys.draws() == start + 1
        let actual = counts<i32>({values})
        assert AuditKeys.draws() == start + 2
        let n = 0i32
        let projected = counts_by<i32, i32>({values}, {{ (x: i32) -> i32 => {{
            n += 1
            (x + n) % 4
        }} }})
        assert AuditKeys.draws() == start + 3 && n == {calls}
        let groups = into_group_map<i32, i32>({pairs})
        assert AuditKeys.draws() == start + 4
        let by = into_group_map_by<i32, i32>({values}, parityKey)
        assert AuditKeys.draws() == start + 5
"""
    suffix = json.loads(remaining)
    case += f"        assert input.len() == {len(suffix)}\n"
    for i, value in enumerate(suffix):
        case += f"        assert input[{i}] == {value}\n"
    for k, row in enumerate(lines[1:]):
        plain, mapped, groups, by = row.split("|")
        for table, count in (("actual", plain), ("projected", mapped)):
            case += f"        assert (try {table}.get({k}i32)).ok().unwrap_or(0) == {count}\n"
        for table, group in (("groups", json.loads(groups)), ("by", json.loads(by))):
            name = f"{table}{k}"
            case += f"        let {name} = (try {table}.get({k}i32)).ok().unwrap_or([])\n"
            case += f"        assert {name}.len() == {len(group)}\n"
            for i, value in enumerate(group):
                case += f"        assert {name}[{i}] == {value}\n"
    return case + "    }\n}\n"


@unittest.skipUnless(installed(), "requires Blood and rustc")
class DefaultEntryFold(unittest.TestCase):
    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_remaining_input_and_key_draws(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            methods = {f["rust"]: f for f in report["functions"]}
            for name in ("all_unique", "counts", "counts_by", "into_group_map", "into_group_map_by"):
                f = methods["Itertools::" + name]
                self.assertIsNone(f["todo"], name)
                self.assertEqual(f["needs"], ["BaHashKeys"])
                self.assertEqual(f["calls"], [name + "_with_hasher"])
            lines = itertools_oracle(root, ORACLE)
            self.assertEqual(len(lines), 20)
            tests = KEYS + "fn parityKey(x: i32) -> i32 { x % 2 }\n"
            for i in range(4):
                tests += compare(i, lines[i * 5:i * 5 + 5])
            native(self, out, tests, 4)

    def test_overridden_reduction_and_effectful_builder(self):
        source = """
use std::{collections::HashMap, hash::{Hash, BuildHasher, RandomState}};
pub trait Reduce: Iterator + Sized where Self::Item: Hash + Eq {
    fn seeded<S: BuildHasher>(self, state: S) -> HashMap<Self::Item, usize, S> {
        let mut result = HashMap::with_hasher(state);
        self.for_each(|key| *result.entry(key).or_default() += 1);
        result
    }
    fn unseeded(self) -> HashMap<Self::Item, usize> {
        self.seeded(RandomState::new())
    }
}
impl<I: Iterator> Reduce for I where I::Item: Hash + Eq {
    fn seeded<S: BuildHasher>(self, state: S) -> HashMap<Self::Item, usize, S> {
        HashMap::with_hasher(state)
    }
}
pub fn build<I: Iterator, S: BuildHasher>(it: I, state: S) -> HashMap<I::Item, usize, S>
where I::Item: Eq + Hash {
    let mut result = HashMap::with_hasher(state);
    it.for_each(|k| *result.entry(k).or_default() += 1);
    result
}
pub fn plain<I: Iterator>(it: I) -> HashMap<I::Item, usize> where I::Item: Eq + Hash {
    build(it, RandomState::new())
}
pub fn extra<I: Iterator>(it: I) -> HashMap<I::Item, usize> where I::Item: Eq + Hash {
    build(it, { println!("observed"); RandomState::new() })
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "lib.rs"
            path.write_text(source)
            out = root / "port"
            report = translate(path, out)
            todo = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todo["plain"])
            self.assertTrue(todo["Reduce::unseeded"])
            self.assertTrue(todo["extra"])
            native(self, out, KEYS + """
test "one draw with a direct call" {
    provide { ScriptKeys } {
        let data: Vec<i32> = [2, 2]
        let freq = plain<i32>(move data)
        assert (try freq.get(2i32)).ok().unwrap_or(0) == 2
        assert AuditKeys.draws() == 1
    }
}
""", 1)
