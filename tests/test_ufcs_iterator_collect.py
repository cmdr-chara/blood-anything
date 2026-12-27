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

SOURCE = r"""
use std::collections::HashMap;
use std::hash::Hash;

pub fn text_map() -> HashMap<&'static str, u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([
        ("A", 1u32),
        ("B", 2u32),
        ("A", 3u32),
    ]))
}

pub fn empty_map() -> HashMap<&'static str, u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([]))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(pub u32);

pub fn custom_key_map() -> HashMap<Key, u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([
        (Key(9), 19u32),
        (Key(1), 11u32),
        (Key(9), 29u32),
    ]))
}

fn make_pairs(n: u32) -> [(&'static str, u32); 2] {
    if n % 2 == 0 { [("even", n), ("zero", 0)] } else { [("odd", n), ("one", 1)] }
}

pub fn effect_map(n: u32) -> usize {
    std::iter::Iterator::collect::<HashMap<&'static str, u32>>(IntoIterator::into_iter(make_pairs(n))).len()
}

pub fn vec_collect(n: u32) -> Vec<u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([n, n + 1, n + 2]))
}

pub fn string_key() -> HashMap<String, u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([(String::from("A"), 1u32)]))
}

pub fn string_value() -> HashMap<&'static str, String> {
    std::iter::Iterator::collect(IntoIterator::into_iter([("A", String::from("x"))]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ManualKey(pub u32);
impl std::hash::Hash for ManualKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) { self.0.hash(state) }
}
pub fn manual_key() -> HashMap<ManualKey, u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter([(ManualKey(1), 7u32)]))
}

pub struct CustomSource;
impl IntoIterator for CustomSource {
    type Item = u32;
    type IntoIter = std::vec::IntoIter<u32>;
    fn into_iter(self) -> Self::IntoIter { vec![1, 2].into_iter() }
}
pub fn custom_source() -> Vec<u32> {
    std::iter::Iterator::collect(IntoIterator::into_iter(CustomSource))
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UfcsIteratorCollect(unittest.TestCase):
    def test_hash_map_collect_duplicates_copy_keys_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "text_map",
                "empty_map",
                "custom_key_map",
                "make_pairs",
                "effect_map",
                "vec_collect",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["string_key"]["todo"], "collect hash map item")
            self.assertEqual(items["string_value"]["todo"], "collect hash map item")
            self.assertEqual(items["manual_key"]["todo"], "hash container key")
            self.assertIsNotNone(items["custom_source"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(
                '#[path = "' + str(source).replace('\\', '\\\\') + '"]\n'
                "mod fixture;\n"
                "fn main() {\n"
                " let text=fixture::text_map();\n"
                ' println!("{} {:?} {:?}",text.len(),text.get("A"),text.get("B"));\n'
                ' println!("empty {}",fixture::empty_map().len());\n'
                " let custom=fixture::custom_key_map();\n"
                ' println!("custom {} {:?} {:?}",custom.len(),custom.get(&fixture::Key(9)),custom.get(&fixture::Key(1)));\n'
                ' println!("effect {} {}",fixture::effect_map(2),fixture::effect_map(3));\n'
                ' println!("vec {:?}",fixture::vec_collect(4));\n'
                "}\n"
            )
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output(binary, text=True),
                "2 Some(3) Some(2)\nempty 0\ncustom 2 Some(29) Some(11)\neffect 2 2\nvec [4, 5, 6]\n",
            )

            (port / "ufcs_test.blood").write_text(r"""namespace baport

test "ufcs collect hash maps" {
    let text = text_map()
    assert text.len() == 2u64
    assert (try text.get("A")).ok() == Option<u32>.Some(3u32)
    assert (try text.get("B")).ok() == Option<u32>.Some(2u32)
    assert empty_map().len() == 0u64
    let custom = custom_key_map()
    assert custom.len() == 2u64
    assert (try custom.get(Key { field0: 9u32 })).ok() == Option<u32>.Some(29u32)
    assert (try custom.get(Key { field0: 1u32 })).ok() == Option<u32>.Some(11u32)
    assert effect_map(2u32) == 2u64
    assert effect_map(3u32) == 2u64
    assert vec_collect(4u32) == [4u32, 5u32, 6u32].to_vec()
}
""")
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check_db = root / "check-db"
            check = subprocess.run(
                ["blood", "--db", str(check_db), "check", "--json", "--all-errors"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics", []), [])
            test_db = root / "test-db"
            runtime = subprocess.run(
                ["blood", "--db", str(test_db), "test", "--engine", "native", "ufcs_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
