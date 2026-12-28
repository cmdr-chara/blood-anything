"""Immediate observation of BTreeMap::entry without escaping borrows.

`match map.entry(k)` consumed directly inside the match dissolves the std
entry value: the probe scans the sorted array once, and arm mutations write
through the probed coordinates exactly where the std methods would. rustc's
borrow checker has already proven the map is not otherwise aliased, so the
write-through is sound. Negative shapes — an entry escaping the scrutinee
into a variable, or a method returning a live borrow — must stay blocked.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"

LIB = r'''
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

pub fn build(pairs: &[(String, u32)]) -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    let mut dup = 0u32;
    for (k, v) in pairs {
        match map.entry(k.clone()) {
            Entry::Vacant(e) => {
                e.insert(*v);
            }
            Entry::Occupied(_) => {
                dup += 1;
            }
        }
    }
    map.len() as u32 * 100 + dup
}

pub fn bump(pairs: &[(String, u32)]) -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    for (k, v) in pairs {
        match map.entry(k.clone()) {
            Entry::Vacant(e) => {
                e.insert(*v);
            }
            Entry::Occupied(mut e) => {
                e.insert(*v + 1000);
            }
        }
    }
    map.values().sum()
}

pub fn inverted(pairs: &[(String, u32)]) -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    for (k, v) in pairs {
        match map.entry(k.clone()) {
            Entry::Occupied(mut e) => {
                e.insert(*v * 10);
            }
            Entry::Vacant(e) => {
                e.insert(*v);
            }
        }
    }
    map.values().sum()
}

pub fn twice() -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    match map.entry("x".to_string()) {
        Entry::Vacant(e) => {
            e.insert(1);
        }
        Entry::Occupied(_) => {}
    }
    match map.entry("x".to_string()) {
        Entry::Vacant(e) => {
            e.insert(2);
        }
        Entry::Occupied(mut e) => {
            e.insert(7);
        }
    }
    map.values().sum()
}

pub fn sorted_keys() -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    for (i, k) in ["c", "a", "b"].iter().enumerate() {
        match map.entry(k.to_string()) {
            Entry::Vacant(e) => {
                e.insert(i as u32);
            }
            Entry::Occupied(_) => {}
        }
    }
    let mut acc = 0u32;
    for (n, (_, v)) in map.iter().enumerate() {
        acc = acc * 10 + (v + 1) * (n as u32 + 1);
    }
    acc
}

pub fn escapes() -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    let e = map.entry("x".to_string());
    match e {
        Entry::Vacant(v) => {
            v.insert(1);
        }
        Entry::Occupied(_) => {}
    }
    0
}

pub fn used_result() -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    map.insert("x".to_string(), 5u32);
    let old = match map.entry("x".to_string()) {
        Entry::Vacant(e) => {
            e.insert(1);
            0
        }
        Entry::Occupied(mut e) => e.insert(9),
    };
    old
}

pub struct DropVal(pub u32);
impl Drop for DropVal {
    fn drop(&mut self) {}
}

pub fn drop_observable() -> u32 {
    let mut map: BTreeMap<String, DropVal> = BTreeMap::new();
    map.insert("x".to_string(), DropVal(5));
    match map.entry("x".to_string()) {
        Entry::Vacant(e) => {
            e.insert(DropVal(1));
        }
        Entry::Occupied(mut e) => {
            e.insert(DropVal(9));
        }
    }
    map.values().map(|v| v.0).sum()
}

pub fn chain_or_insert(pairs: &[(String, u32)]) -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    for (k, v) in pairs {
        map.entry(k.clone()).or_insert(*v);
    }
    map.len() as u32 * 100 + map.values().sum::<u32>()
}

pub fn borrow_out() -> u32 {
    let mut map: BTreeMap<String, u32> = BTreeMap::new();
    match map.entry("x".to_string()) {
        Entry::Vacant(e) => {
            e.insert(5);
        }
        Entry::Occupied(mut e) => {
            let r = e.get_mut();
            *r += 1;
        }
    }
    map.values().sum()
}
'''

MAIN = r'''
fn main() {
    let p = vec![("a".to_string(), 1u32), ("b".to_string(), 2), ("a".to_string(), 3)];
    println!(
        "{} {} {} {} {} {}",
        entprobe::build(&p),
        entprobe::bump(&p),
        entprobe::inverted(&p),
        entprobe::twice(),
        entprobe::sorted_keys(),
        entprobe::chain_or_insert(&p)
    );
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BtreeEntryImmediate(unittest.TestCase):
    def test_immediate_entry_probe_write_through_matches_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="entprobe"\nversion="0.1.0"\nedition="2021"\n'
            )
            (crate / "src/lib.rs").write_text(LIB)
            (crate / "src/main.rs").write_text(MAIN)
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=crate, text=True
            ).split()
            self.assertEqual(oracle, ["201", "1005", "32", "7", "263", "203"])

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            for name in ["build", "bump", "inverted", "twice", "sorted_keys", "chain_or_insert"]:
                self.assertIsNone(functions[name]["todo"], f"{name}: {functions[name]['todo']}")
            # Negative shapes stay blocked: an escaping entry value and a
            # method returning a live borrow have no sound write-through.
            self.assertIsNotNone(functions["escapes"]["todo"])
            self.assertIsNotNone(functions["borrow_out"]["todo"])
            # A used occupied-insert result (the owned old value escapes) and
            # a replaced value with a handwritten destructor both observe the
            # drop the emission cannot reproduce.
            self.assertIsNotNone(functions["used_result"]["todo"])
            self.assertIsNotNone(functions["drop_observable"]["todo"])

            pairs = '[("a", 1u32), ("b", 2u32), ("a", 3u32)]'
            (port / "entry_test.blood").write_text(
                "namespace baport\n\n"
                'test "immediate entry write-through" {\n'
                f"    let p: [(str, u32)] = {pairs}\n"
                "    assert build(p) == 201u32\n"
                f"    let q: [(str, u32)] = {pairs}\n"
                "    assert bump(q) == 1005u32\n"
                f"    let r: [(str, u32)] = {pairs}\n"
                "    assert inverted(r) == 32u32\n"
                "    assert twice() == 7u32\n"
                "    assert sorted_keys() == 263u32\n"
                f"    let c: [(str, u32)] = {pairs}\n"
                "    assert chain_or_insert(c) == 203u32\n"
                "}\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
