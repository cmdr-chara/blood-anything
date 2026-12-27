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
class HashMapCollect(unittest.TestCase):
    def test_static_and_method_map_collect(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct Key(pub u32);

pub fn static_lookup(n: u32) -> u32 {
    let key = if n % 3 == 0 { "a" } else if n % 3 == 1 { "b" } else { "missing" };
    let map: HashMap<&'static str, &'static str> = std::iter::Iterator::collect(IntoIterator::into_iter([
        ("b", "two"),
        ("a", "one"),
        ("b", "last"),
    ]));
    match map.get(key).copied().unwrap_or("") {
        "one" => 1,
        "last" => 2,
        _ => 0,
    }
}

pub fn method_lookup(n: u32) -> u32 {
    let added = n % 3;
    let map: HashMap<Key, u32> = [
        (Key(1), 10),
        (Key(added), 20),
        (Key(1), 30),
    ].into_iter().collect();
    map.get(&Key(1)).copied().unwrap_or(0) * 1000
        + map.get(&Key(added)).copied().unwrap_or(0) * 10
        + map.len() as u32
}

pub fn owned_lookup(n: u32) -> u32 {
    let first = "a".to_string();
    let second = if n % 2 == 0 { "b".to_string() } else { "a".to_string() };
    let map: HashMap<String, u32> = std::iter::Iterator::collect(IntoIterator::into_iter([
        (first, 1),
        (second, 2),
        ("a".to_string(), 9),
    ]));
    map.get("a").copied().unwrap_or(0) * 100
        + map.get("b").copied().unwrap_or(0) * 10
        + map.len() as u32
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub struct ManualHash(pub u32);
impl Hash for ManualHash {
    fn hash<H: Hasher>(&self, state: &mut H) { state.write_u32(self.0) }
}
pub fn manual_hash() -> usize {
    let map: HashMap<ManualHash, u32> = [(ManualHash(1), 1)].into_iter().collect();
    map.len()
}

pub fn cell_value() -> usize {
    let map: HashMap<u32, core::cell::Cell<u32>> = [(1, core::cell::Cell::new(1))].into_iter().collect();
    map.len()
}

pub struct One;
impl Iterator for One {
    type Item = (u32, u32);
    fn next(&mut self) -> Option<Self::Item> { None }
    fn collect<B: std::iter::FromIterator<Self::Item>>(self) -> B { std::iter::empty().collect() }
}
pub fn overridden() -> usize {
    let map: HashMap<u32, u32> = Iterator::collect(One);
    map.len()
}

pub fn probe(n: i32) -> i32 {
    let n = n as u32;
    (static_lookup(n) * 100000 + method_lookup(n) * 100 + owned_lookup(n)) as i32
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "64"],
                check=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["static_lookup", "method_lookup", "owned_lookup", "probe"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_value"]["todo"], "collect hash map item")
            self.assertEqual(items["overridden"]["todo"], "overridden iterator collect")
            self.assertTrue(items["manual_hash"]["todo"])
            self.assertCountEqual(
                report["verified_symbols"],
                ["static_lookup", "method_lookup", "owned_lookup", "probe"],
            )
            self.assertEqual(report["verified_samples"], 256)
            (port / "direct_test.blood").write_text("""namespace baport
test "hash map collect duplicates" {
    assert static_lookup(0u32) == 1u32
    assert static_lookup(1u32) == 2u32
    assert static_lookup(2u32) == 0u32
    assert method_lookup(0u32) == 30202u32
    assert method_lookup(1u32) == 30301u32
    assert owned_lookup(0u32) == 922u32
    assert owned_lookup(1u32) == 901u32
}
""")
            subprocess.run(["blood", "check"], cwd=port, check=True)
            native = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertIn("passed=1", native.stdout + native.stderr)
