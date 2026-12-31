"""Rust key order remains observable when pushing cloned map keys into a queue."""

import json
from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed


NEGATIVE = """
pub fn local_owned(input: HashMap<String, usize>) -> Vec<String> {
    let mut keys = Vec::new();
    for key in input.keys() { keys.push(key.clone()); }
    keys
}
pub fn mutable_input(input: &mut HashMap<String, usize>) -> Vec<String> {
    let mut keys = Vec::new();
    for key in input.keys() { keys.push(key.clone()); }
    keys
}
pub fn borrowed_keys(input: &HashMap<String, usize>) -> Vec<&String> {
    let mut keys = Vec::new();
    for key in input.keys() { keys.push(key); }
    keys
}
"""

ORACLE = """
fn main() {
    for _ in 0..4 {
        let men = HashMap::from([
            ("A".into(), vec!["Y".into(), "X".into(), "Z".into()]),
            ("B".into(), vec!["X".into(), "Y".into(), "Z".into()]),
            ("C".into(), vec!["X".into(), "Z".into(), "Y".into()]),
        ]);
        let women = HashMap::from([
            ("X".into(), vec!["C".into(), "B".into(), "A".into()]),
            ("Y".into(), vec!["B".into(), "C".into(), "A".into()]),
            ("Z".into(), vec!["A".into(), "B".into(), "C".into()]),
        ]);
        let (queue, next) = initialize_men(&men);
        assert!(next.values().all(|index| *index == 0));
        let result = stable_matching(&men, &women);
        println!("[{queue:?},{result:?}]");
    }
}
"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").is_file(), "requires Blood and pinned TheAlgorithms")
class HashKeyOrder(unittest.TestCase):
    def test_stable_matching(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = (CHECKOUT / "src/greedy/stable_matching.rs").read_text()
            port, rows = translate_and_run(root, source + NEGATIVE, ORACLE)
            report = json.loads((port / "translation.json").read_text())
            funcs = {r["name"]: r for r in report["functions"]}
            for name in ("local_owned", "mutable_input", "borrowed_keys"):
                self.assertIsNotNone(funcs[name]["todo"], name)
            for name in ("initialize_men", "stable_matching"):
                self.assertIsNone(funcs[name]["todo"], name)
                self.assertEqual(funcs[name]["needs"], ["BaMapOrder_str"])
            self.assertEqual(funcs["initialize_women"]["needs"], [])

            cases = []
            for i, row in enumerate(rows):
                queue, matches = json.loads(row)
                checks = []
                for key, value in matches.items():
                    checks.append(f'assert initial.1.lookup("{key}") == .Some(0u64)')
                    checks.append(f'assert actual.lookup("{key}") == .Some("{value}")')
                cases.append(f"""
layer InputOrder{i}: BaMapOrder_str {{
    fn snapshot(parameter: u64, members: [str]) -> Vec<str> {{
        assert parameter == 0u64 && members.len() == 3u64
        {json.dumps(queue)}
    }}
}}
test "matching with Rust input order {i}" {{
    let men: Map<str, Vec<str>> = Map.new()
    men.insert("A", ["Y", "X", "Z"])
    men.insert("B", ["X", "Y", "Z"])
    men.insert("C", ["X", "Z", "Y"])
    let women: Map<str, Vec<str>> = Map.new()
    women.insert("X", ["C", "B", "A"])
    women.insert("Y", ["B", "C", "A"])
    women.insert("Z", ["A", "B", "C"])
    provide {{ InputOrder{i} }} {{
        let initial = initialize_men(men)
        let expected: Vec<str> = {json.dumps(queue)}
        assert initial.0 == expected && initial.1.len() == 3u64
        let actual = stable_matching(men, women)
        assert actual.len() == {len(matches)}u64
        {chr(10).join(checks)}
    }}
}}
""")
            native(root, port, cases)
