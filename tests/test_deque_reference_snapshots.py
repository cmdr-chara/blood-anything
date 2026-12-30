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

SOURCE = r'''
use std::cell::Cell;
use std::collections::VecDeque;

pub fn drain_refs(a: String, b: String) -> Vec<String> {
    let mut queue = VecDeque::new();
    queue.push_back((&a, None));
    queue.push_back((&b, Some(&a)));
    let mut out = Vec::new();
    while let Some((item, parent)) = queue.pop_front() {
        out.push(item.clone());
        if let Some(parent) = parent {
            out.push(parent.clone());
        }
    }
    out
}

pub fn tuple_snapshot(a: String, b: String) -> (String, String, String) {
    let pair = (&a, &b);
    (pair.0.clone(), pair.1.clone(), a)
}

pub fn empty_refs(a: &String) -> bool {
    let mut queue = VecDeque::new();
    queue.push_back(a);
    let _ = queue.pop_front();
    queue.pop_front().is_none()
}

pub fn drain_generic<T: Copy>(a: T, b: T) -> Vec<T> {
    let mut queue = VecDeque::new();
    queue.push_back(&a);
    queue.push_back(&b);
    let mut out = Vec::new();
    while let Some(item) = queue.pop_front() {
        out.push(*item);
    }
    out
}

pub fn drain_generic_u8(a: u8, b: u8) -> Vec<u8> {
    drain_generic(a, b)
}

pub fn forward<T: Copy>(a: T, b: T) -> Vec<T> {
    drain_generic(b, a)
}

pub fn cell_queue(cell: &Cell<u8>) -> bool {
    let mut queue = VecDeque::new();
    queue.push_back(cell);
    queue.pop_front().is_some()
}
'''

ORACLE_MAIN = r'''
fn main() {
    assert_eq!(drain_refs("ab".into(), "xy".into()), vec!["ab", "xy", "ab"]);
    assert_eq!(drain_refs("".into(), "x".into()), vec!["", "x", ""]);
    assert_eq!(tuple_snapshot("ab".into(), "xy".into()), ("ab".to_string(), "xy".to_string(), "ab".to_string()));
    assert!(empty_refs(&"aa".to_string()));
    assert_eq!(drain_generic(5u8, 9u8), vec![5u8, 9u8]);
    assert_eq!(drain_generic(7u8, 1u8), vec![7u8, 1u8]);
    assert_eq!(forward(7u8, 1u8), vec![1u8, 7u8]);
    assert_eq!(drain_generic_u8(3u8, 4u8), vec![3u8, 4u8]);
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class DequeReferenceSnapshots(unittest.TestCase):
    def test_pop_front_immutable_reference_snapshots_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "deque_refs.rs"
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
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["drain_refs", "tuple_snapshot", "empty_refs", "drain_generic", "drain_generic_u8", "forward"]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions["cell_queue"]["todo"], "pop_front of a borrowed element")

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

            test = port / "deque_refs_test.blood"
            test.write_text('''namespace baport

test "deque immutable reference snapshots" {
    assert drain_refs("ab", "xy") == ["ab", "xy", "ab"]
    assert drain_refs("", "x") == ["", "x", ""]
    let snap = tuple_snapshot("ab", "xy")
    assert snap.0 == "ab"
    assert snap.1 == "xy"
    assert snap.2 == "ab"
    assert empty_refs("aa")
    assert drain_generic<u8>(5u8, 9u8) == [5u8, 9u8]
    assert drain_generic__u8(7u8, 1u8) == [7u8, 1u8]
    assert forward<u8>(7u8, 1u8) == [1u8, 7u8]
    assert drain_generic_u8(3u8, 4u8) == [3u8, 4u8]
}
''')
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
