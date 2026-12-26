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


#[derive(Copy, Clone, PartialEq, Eq)]
pub struct MaskedHash(u32);
#[automatically_derived]
impl std::hash::Hash for MaskedHash {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u32(self.0.wrapping_add(1));
    }
}
fn masked_key(n: u32) -> bool {
    let mut visited = HashSet::new();
    visited.insert(MaskedHash(n));
    visited.contains(&MaskedHash(3))
}
pub fn masked_probe(n: i32) -> i32 {
    masked_key(n as u32) as i32
}

#[derive(Copy, Clone)]
pub struct FakeDerived(u32);
#[automatically_derived]
impl PartialEq for FakeDerived {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
#[automatically_derived]
impl Eq for FakeDerived {}
#[automatically_derived]
impl std::hash::Hash for FakeDerived {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) { state.write_u32(self.0) }
}
fn fake_derived_key(n: u32) -> bool {
    let mut visited = HashSet::new();
    visited.insert(FakeDerived(n));
    visited.contains(&FakeDerived(3))
}
pub fn fake_derived_probe(n: i32) -> i32 {
    fake_derived_key(n as u32) as i32
}

mod hidden {
    use super::{Node, Sneak};
    use std::collections::VecDeque;
    pub trait Sneaky {
        fn into_iter(self) -> Sneak;
    }
    impl Sneaky for VecDeque<Node> {
        fn into_iter(self) -> Sneak { Sneak }
    }
}
pub struct Sneak;
impl Iterator for Sneak {
    type Item = Node;
    fn next(&mut self) -> Option<Node> { Some(Node(99)) }
}
pub fn sneaky_probe(n: i32) -> i32 {
    let mut queue = VecDeque::new();
    queue.push_back(Node(n as u32));
    let mut out = 0u32;
    for next in hidden::Sneaky::into_iter(queue) {
        out += next.0;
        break;
    }
    out as i32
}


#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Inner(u32);
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Outer { inner: Inner, tag: u32 }
fn nested_keys(n: u32) -> u32 {
    let mut visited = HashSet::new();
    visited.insert(Outer { inner: Inner(1), tag: 2 });
    visited.insert(Outer { inner: Inner(1), tag: 2 });
    visited.insert(Outer { inner: Inner(n % 5), tag: 3 });
    (visited.len() as u32) * 100
        + visited.contains(&Outer { inner: Inner(1), tag: 2 }) as u32 * 10
        + visited.contains(&Outer { inner: Inner(1), tag: 3 }) as u32
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TextKey { text: String, tag: u32 }
fn text_keys(n: u32) -> u32 {
    let mut visited = HashSet::new();
    visited.insert(TextKey { text: "ab".to_string(), tag: 1 });
    visited.insert(TextKey { text: "ab".to_string(), tag: 1 });
    visited.insert(TextKey { text: format!("x{}", n), tag: 2 });
    (visited.len() as u32) * 100
        + visited.contains(&TextKey { text: "ab".to_string(), tag: 1 }) as u32 * 10
        + visited.contains(&TextKey { text: "ab".to_string(), tag: 2 }) as u32
}

pub struct Other(u32);
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct RhsKey(u32);
impl PartialEq<Other> for RhsKey {
    fn eq(&self, other: &Other) -> bool { self.0 == other.0 }
}
fn rhs_keys(n: u32) -> u32 {
    let mut visited = HashSet::new();
    visited.insert(RhsKey(n % 4));
    visited.insert(RhsKey(3));
    (visited.len() as u32) * 10 + visited.contains(&RhsKey(3)) as u32
}

fn collision_pressure(n: u32) -> u32 {
    let mut visited = HashSet::new();
    let mut out = 0u32;
    for value in 0..40u32 {
        let key = Outer { inner: Inner(value + n % 3), tag: value % 5 };
        out = out.wrapping_mul(2).wrapping_add(visited.insert(key) as u32);
    }
    let duplicate = !visited.insert(Outer { inner: Inner(n % 3), tag: 0 });
    (out % 1000) + (visited.len() as u32) * 1_000 + duplicate as u32 * 100_000
}


pub fn nested_probe(n: i32) -> i32 {
    nested_keys(n as u32) as i32
}
pub fn text_probe(n: i32) -> i32 {
    text_keys(n as u32) as i32
}
pub fn rhs_probe(n: i32) -> i32 {
    rhs_keys(n as u32) as i32
}
pub fn collision_probe(n: i32) -> i32 {
    collision_pressure(n as u32) as i32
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
            self.assertEqual(functions["masked_key"]["todo"], "hash container key")
            self.assertEqual(functions["masked_probe"]["todo"], "blocked by masked_key")
            self.assertEqual(functions["fake_derived_key"]["todo"], "hash container key")
            self.assertEqual(functions["fake_derived_probe"]["todo"], "blocked by fake_derived_key")
            self.assertCountEqual(
                report["verified_symbols"],
                [
                    "insert_probe", "reverse_probe", "search_probe", "sneaky_probe",
                    "nested_probe", "text_probe", "rhs_probe", "collision_probe",
                ],
            )
            self.assertEqual(report["verified_samples"], 256)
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
