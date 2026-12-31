import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
ENV = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


REBUILD_SOURCE = r'''
use std::collections::HashMap;

pub fn initialize_partners(preferences: &HashMap<String, Vec<String>>) -> HashMap<String, Option<String>> {
    let mut current = HashMap::new();
    for name in preferences.keys() {
        current.insert(name.clone(), None);
    }
    current
}

pub fn finalize_owned(input: HashMap<String, Option<String>>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (name, partner) in input {
        if let Some(partner) = partner {
            out.insert(name, partner);
        }
    }
    out
}

pub fn initialize_probe(n: i32) -> i32 {
    let mut preferences = HashMap::new();
    preferences.insert("a".to_string(), vec!["x".to_string()]);
    preferences.insert("b".to_string(), vec!["y".to_string()]);
    if n % 2 == 0 { preferences.insert("c".to_string(), vec!["z".to_string()]); }
    let out = initialize_partners(&preferences);
    out.len() as i32 * 10 + out.contains_key("a") as i32
}

pub fn finalize_probe(n: i32) -> i32 {
    let mut input = HashMap::new();
    input.insert("a".to_string(), Some("x".to_string()));
    input.insert("b".to_string(), None);
    if n % 2 == 0 { input.insert("c".to_string(), Some("z".to_string())); }
    let out = finalize_owned(input);
    out.len() as i32 * 100
        + out.get("a").map(|x| x.len()).unwrap_or(0) as i32 * 10
        + out.contains_key("b") as i32
}

pub fn index_preferences(preferences: &HashMap<String, Vec<String>>) -> HashMap<String, HashMap<String, usize>> {
    let mut ranks = HashMap::new();
    for (person, choices) in preferences {
        let mut rank_map = HashMap::new();
        for (rank, choice) in choices.iter().enumerate() {
            rank_map.insert(choice.clone(), rank);
        }
        ranks.insert(person.clone(), rank_map);
    }
    ranks
}

pub fn nested_probe(n: i32) -> i32 {
    let mut preferences = HashMap::new();
    preferences.insert("a".to_string(), vec!["x".to_string(), "y".to_string()]);
    preferences.insert("b".to_string(), vec!["y".to_string(), "x".to_string()]);
    if n % 2 == 0 { preferences.insert("c".to_string(), vec!["z".to_string()]); }
    let ranks = index_preferences(&preferences);
    ranks.len() as i32 * 1000
        + ranks.get("a").and_then(|m| m.get("y")).copied().unwrap_or(99) as i32 * 100
        + ranks.get("b").and_then(|m| m.get("x")).copied().unwrap_or(99) as i32 * 10
        + ranks.get("c").map(|m| m.len()).unwrap_or(0) as i32
}

pub fn nested_hash_source(preferences: &HashMap<String, Vec<String>>, extra: &std::collections::HashSet<String>) -> HashMap<String, HashMap<String, usize>> {
    let mut ranks = HashMap::new();
    for (person, _) in preferences {
        let mut rank_map = HashMap::new();
        for choice in extra {
            rank_map.insert(choice.clone(), 0usize);
        }
        ranks.insert(person.clone(), rank_map);
    }
    ranks
}

pub fn nested_outer_effect(preferences: &HashMap<String, Vec<String>>) -> HashMap<String, HashMap<String, usize>> {
    let mut ranks = HashMap::new();
    let mut calls = 0usize;
    for (person, choices) in preferences {
        let mut rank_map = HashMap::new();
        for (rank, choice) in choices.iter().enumerate() {
            calls += 1;
            rank_map.insert(choice.clone(), rank);
        }
        ranks.insert(person.clone(), rank_map);
    }
    ranks
}

pub fn partial_key(input: HashMap<(u32, u32), u32>) -> HashMap<u32, u32> {
    let mut out = HashMap::new();
    for ((first, _), value) in input {
        out.insert(first, value);
    }
    out
}
pub fn values_rebuild(input: &HashMap<String, String>) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    for value in input.values() {
        out.insert(value.clone(), 0);
    }
    out
}

pub fn transformed_key(input: &HashMap<String, u64>) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    for key in input.keys() {
        out.insert(format!("{key}x"), 0);
    }
    out
}

pub fn read_output(input: &HashMap<String, u64>) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    for key in input.keys() {
        if !out.contains_key(key) {
            out.insert(key.clone(), 0);
        }
    }
    out
}

pub struct Dropper(String);
impl Drop for Dropper {
    fn drop(&mut self) {}
}
pub fn dropping_value(input: &HashMap<String, u64>) -> HashMap<String, Dropper> {
    let mut out = HashMap::new();
    for key in input.keys() {
        out.insert(key.clone(), Dropper(key.clone()));
    }
    out
}

#[derive(PartialEq, Eq, Hash)]
pub struct Sneaky(String);
impl Clone for Sneaky {
    fn clone(&self) -> Self { Sneaky("changed".into()) }
}
pub fn manual_clone_key(input: &HashMap<Sneaky, u64>) -> HashMap<Sneaky, u64> {
    let mut out = HashMap::new();
    for key in input.keys() {
        out.insert(key.clone(), 0);
    }
    out
}
'''

REAL_STABLE_SOURCE = r'''
mod stable {
    include!(''' + json.dumps(str(CHECKOUT / "src/greedy/stable_matching.rs")) + r''');
    pub fn init_women(preferences: &std::collections::HashMap<String, Vec<String>>) -> std::collections::HashMap<String, Option<String>> {
        initialize_women(preferences)
    }
    pub fn finish_matches(input: std::collections::HashMap<String, Option<String>>) -> std::collections::HashMap<String, String> {
        finalize_matches(input)
    }
    pub fn rank_women(preferences: &std::collections::HashMap<String, Vec<String>>) -> std::collections::HashMap<String, std::collections::HashMap<String, usize>> {
        precompute_woman_ranks(preferences)
    }
}
pub use stable::{finish_matches, init_women, rank_women};
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class HashRebuild(unittest.TestCase):
    def translate(self, text, root, *extra):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        result = subprocess.run(
            [*CLI, source, port, *extra], capture_output=True, text=True, env=ENV
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((port / "translation.json").read_text()), port

    def test_unique_key_rebuild_differential_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, port = self.translate(
                REBUILD_SOURCE, Path(temporary), "--verify", "--edges"
            )
            self.assertCountEqual(report["verified_symbols"], ["initialize_probe", "finalize_probe", "nested_probe"])
            self.assertEqual(report["verified_samples"], 96)
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("initialize_partners", "finalize_owned", "index_preferences"):
                self.assertIsNone(functions[name]["todo"], functions[name])
            for name in ("partial_key", "values_rebuild", "transformed_key", "read_output",
                         "manual_clone_key", "nested_hash_source", "nested_outer_effect"):
                self.assertEqual(functions[name]["todo"], "hash iteration order", functions[name])
            self.assertIsNotNone(functions["dropping_value"]["todo"], functions["dropping_value"])

            direct = port / "direct_test.blood"
            direct.write_text('''test "hash rebuild direct" {
    let prefs: Map<str, Vec<str>> = Map.new()
    prefs.insert("a", ["x"])
    prefs.insert("b", ["y", "z"])
    let initialized = baport.initialize_partners(prefs)
    assert initialized.len() == 2u64
    assert initialized.lookup("a") == .Some(.None)
    assert initialized.lookup("b") == .Some(.None)

    let input: Map<str, Option<str>> = Map.new()
    input.insert("a", .Some("x"))
    input.insert("b", .None)
    input.insert("c", .Some("z"))
    let finalized = baport.finalize_owned(move input)
    assert finalized.len() == 2u64
    assert finalized.lookup("a") == .Some("x")
    assert finalized.lookup("c") == .Some("z")
    assert finalized.lookup("b") == .None

    let nested = baport.index_preferences(prefs)
    let nested_a = nested.lookup("a").unwrap_or(Map.new())
    assert nested_a.lookup("x") == .Some(0u64)
    let nested_b = nested.lookup("b").unwrap_or(Map.new())
    assert nested_b.lookup("z") == .Some(1u64)
}
''')
            native = subprocess.run(
                [
                    "blood", "test", "--engine", "native",
                    "--db", Path(temporary) / "direct.db", direct,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)

    @unittest.skipUnless((CHECKOUT / "src/greedy/stable_matching.rs").is_file(), "requires TheAlgorithms/Rust")
    def test_real_stable_helpers_oracle_check_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            report, port = self.translate(REAL_STABLE_SOURCE, root)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["stable::initialize_women"]["todo"])
            self.assertIsNone(functions["stable::finalize_matches"]["todo"])
            self.assertIsNone(functions["stable::precompute_woman_ranks"]["todo"])
            self.assertIsNone(functions["stable::initialize_men"]["todo"])
            self.assertEqual(functions["stable::initialize_men"]["needs"], ["BaMapOrder_str"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=ENV,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_STABLE_SOURCE + r'''
use std::collections::HashMap;
fn main() {
    let mut prefs = HashMap::new();
    prefs.insert("A".to_string(), vec!["X".to_string(), "Y".to_string()]);
    prefs.insert("B".to_string(), vec!["Y".to_string(), "X".to_string()]);
    prefs.insert("C".to_string(), vec!["X".to_string()]);
    let init = init_women(&prefs);
    println!("{}|{:?}|{:?}|{:?}", init.len(), init.get("A"), init.get("B"), init.get("C"));
    let ranks = rank_women(&prefs);
    println!("{}|{:?}|{:?}|{:?}", ranks.len(), ranks.get("A").and_then(|m| m.get("Y")), ranks.get("B").and_then(|m| m.get("X")), ranks.get("C").and_then(|m| m.get("X")));
    let mut input = HashMap::new();
    input.insert("A".to_string(), Some("X".to_string()));
    input.insert("B".to_string(), None);
    input.insert("C".to_string(), Some("Z".to_string()));
    let fin = finish_matches(input);
    println!("{}|{:?}|{:?}|{:?}", fin.len(), fin.get("A"), fin.get("B"), fin.get("C"));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "3|Some(None)|Some(None)|Some(None)",
                    "3|Some(1)|Some(1)|Some(0)",
                    '2|Some("X")|None|Some("Z")',
                ],
            )

            direct = port / "stable_test.blood"
            direct.write_text('''test "stable matching hash rebuild" {
    let prefs: Map<str, Vec<str>> = Map.new()
    prefs.insert("A", ["X", "Y"])
    prefs.insert("B", ["Y", "X"])
    prefs.insert("C", ["X"])
    let initialized = baport.init_women(prefs)
    assert initialized.len() == 3u64
    assert initialized.lookup("A") == .Some(.None)
    assert initialized.lookup("B") == .Some(.None)
    assert initialized.lookup("C") == .Some(.None)
    let ranks = baport.rank_women(prefs)
    assert ranks.len() == 3u64
    assert ranks.lookup("A").unwrap_or(Map.new()).lookup("Y") == .Some(1u64)
    assert ranks.lookup("B").unwrap_or(Map.new()).lookup("X") == .Some(1u64)
    assert ranks.lookup("C").unwrap_or(Map.new()).lookup("X") == .Some(0u64)

    let input: Map<str, Option<str>> = Map.new()
    input.insert("A", .Some("X"))
    input.insert("B", .None)
    input.insert("C", .Some("Z"))
    let finalized = baport.finish_matches(move input)
    assert finalized.len() == 2u64
    assert finalized.lookup("A") == .Some("X")
    assert finalized.lookup("C") == .Some("Z")
    assert finalized.lookup("B") == .None
}
''')
            native = subprocess.run(
                [
                    "blood", "test", "--engine", "native",
                    "--db", root / "stable.db", direct,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
