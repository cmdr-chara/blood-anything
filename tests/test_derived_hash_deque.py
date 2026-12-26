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
class DerivedHashDeque(unittest.TestCase):
    def test_derived_struct_keys_and_deque_reverse_iteration(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "hash_deque.rs"
            source.write_text(r"""
use std::collections::{HashSet, VecDeque};

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct Node(u32);

fn insert_effects(n: u32) -> u32 {
    let mut events = 0u32;
    let mut visited = HashSet::new();
    let first = visited.insert(Node({
        events = events * 10 + 1;
        n % 7
    }));
    let second = visited.insert(Node({
        events = events * 10 + 2;
        n % 7
    }));
    events * 100 + first as u32 * 10 + second as u32
}

fn reverse_values(n: u32) -> u32 {
    let mut queue = VecDeque::new();
    queue.push_back(Node(1));
    queue.push_back(Node(n % 8));
    queue.push_back(Node(9));
    let mut out = 0u32;
    for value in queue.into_iter().rev() {
        out = out * 10 + value.0;
    }
    out
}

fn search_order(n: u32) -> u32 {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(Node(1));
    queue.push_back(Node(1));
    let mut history = 0u32;
    while let Some(current) = queue.pop_front() {
        history = history * 10 + current.0;
        if current.0 == n % 5 + 1 {
            return history;
        }
        let mut neighbors = VecDeque::new();
        if current.0 == 1 {
            neighbors.push_back(Node(2));
            neighbors.push_back(Node(3));
        } else if current.0 == 2 {
            neighbors.push_back(Node(4));
        }
        for next in neighbors.into_iter().rev() {
            if visited.insert(next) {
                queue.push_front(next);
            }
        }
    }
    history
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub struct ManualHash(u32);
impl std::hash::Hash for ManualHash {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u32(self.0.wrapping_add(1));
    }
}
fn manual_key(n: u32) -> bool {
    let mut visited = HashSet::new();
    visited.insert(ManualHash(n));
    visited.contains(&ManualHash(3))
}
pub fn manual_probe(n: i32) -> i32 {
    manual_key(n as u32) as i32
}

pub fn insert_probe(n: i32) -> i32 {
    insert_effects(n as u32) as i32
}
pub fn reverse_probe(n: i32) -> i32 {
    reverse_values(n as u32) as i32
}
pub fn search_probe(n: i32) -> i32 {
    search_order(n as u32) as i32
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["manual_key"]["todo"], "hash container key")
            self.assertEqual(functions["manual_probe"]["todo"], "blocked by manual_key")
            self.assertCountEqual(
                report["verified_symbols"], ["insert_probe", "reverse_probe", "search_probe"]
            )
            self.assertEqual(report["verified_samples"], 96)
            module = (port / "module.blood").read_text()
            self.assertIn("@derive(Copy, Eq, Hash)\npub struct Node", module)
            self.assertNotIn("@derive(Copy, Eq, Hash)\npub struct ManualHash", module)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
