import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

KEY = r"""
use std::collections::BTreeMap;
use std::cmp::Ordering;
#[derive(Clone)]
pub struct Key { pub sort: u64, pub data: u64 }
impl PartialEq for Key { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for Key {}
impl PartialOrd for Key { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for Key { fn cmp(&self, other: &Self) -> Ordering { self.sort.cmp(&other.sort) } }
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MapAppendKeys(unittest.TestCase):
    def test_equivalent_duplicate_keeps_original_key(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(KEY + r"""
pub fn append_keys(left: &mut BTreeMap<Key, u64>, right: &mut BTreeMap<Key, u64>) -> u64 {
    left.append(right);
    left.len() as u64
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["append_keys"]["todo"])
            self.assertIsNone(items["Key_cmp"]["todo"])
            (port / "direct_test.blood").write_text(r"""namespace baport

test "append duplicate keeps original key" {
    let left: Vec<(Key, u64)> = [
        (Key { sort: 1u64, data: 10u64 }, 100u64),
        (Key { sort: 3u64, data: 30u64 }, 300u64)
    ]
    let right: Vec<(Key, u64)> = [
        (Key { sort: 1u64, data: 20u64 }, 200u64),
        (Key { sort: 2u64, data: 21u64 }, 201u64)
    ]
    assert append_keys(mut left, mut right) == 3
    assert left.len() == 3
    assert right.len() == 0
    assert left[0].0.sort == 1u64
    assert left[0].0.data == 10u64
    assert left[0].1 == 200u64
    assert left[1].0.sort == 2u64
    assert left[1].0.data == 21u64
    assert left[1].1 == 201u64
    assert left[2].0.sort == 3u64
    assert left[2].0.data == 30u64
    assert left[2].1 == 300u64
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(KEY + r"""
fn key(sort: u64, data: u64) -> Key { Key { sort, data } }
fn main() {
    let mut left = BTreeMap::new();
    left.insert(key(1, 10), 100u64);
    left.insert(key(3, 30), 300u64);
    let mut right = BTreeMap::new();
    right.insert(key(1, 20), 200u64);
    right.insert(key(2, 21), 201u64);
    left.append(&mut right);
    for (key, value) in &left {
        println!("{} {} {}", key.sort, key.data, value);
    }
    println!("right {}", right.len());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output([binary], text=True),
                "1 10 200\n2 21 201\n3 30 300\nright 0\n",
            )

    def test_missing_clone_panicking_cmp_drop_and_generic_stay_unsupported(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::collections::BTreeMap;
use std::cmp::Ordering;
pub struct NoClone { sort: u64 }
impl PartialEq for NoClone { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for NoClone {}
impl PartialOrd for NoClone { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for NoClone { fn cmp(&self, other: &Self) -> Ordering { self.sort.cmp(&other.sort) } }
pub fn append_no_clone(left: &mut BTreeMap<NoClone, u64>, right: &mut BTreeMap<NoClone, u64>) { left.append(right); }
#[derive(Clone)]
pub struct PanicKey { sort: u64 }
impl PartialEq for PanicKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for PanicKey {}
impl PartialOrd for PanicKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for PanicKey {
    fn cmp(&self, other: &Self) -> Ordering {
        assert!(self.sort < 100);
        self.sort.cmp(&other.sort)
    }
}
pub fn append_panic_key(left: &mut BTreeMap<PanicKey, u64>, right: &mut BTreeMap<PanicKey, u64>) { left.append(right); }
#[derive(Clone)]
pub struct DropKey { sort: u64 }
impl Drop for DropKey { fn drop(&mut self) {} }
impl PartialEq for DropKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for DropKey {}
impl PartialOrd for DropKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for DropKey { fn cmp(&self, other: &Self) -> Ordering { self.sort.cmp(&other.sort) } }
pub fn append_drop_key(left: &mut BTreeMap<DropKey, u64>, right: &mut BTreeMap<DropKey, u64>) { left.append(right); }
#[derive(Clone)]
pub struct InnerOrd { sort: u64 }
impl PartialEq for InnerOrd { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for InnerOrd {}
impl PartialOrd for InnerOrd {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        std::hint::black_box(());
        Some(self.cmp(other))
    }
}
impl Ord for InnerOrd { fn cmp(&self, other: &Self) -> Ordering { self.sort.cmp(&other.sort) } }
#[derive(Clone)]
pub struct UsesInner { inner: InnerOrd }
impl PartialEq for UsesInner { fn eq(&self, other: &Self) -> bool { self.inner == other.inner } }
impl Eq for UsesInner {}
impl PartialOrd for UsesInner { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for UsesInner {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.inner < other.inner { Ordering::Less } else if self.inner == other.inner { Ordering::Equal } else { Ordering::Greater }
    }
}
pub fn append_overloaded_inner(left: &mut BTreeMap<UsesInner, u64>, right: &mut BTreeMap<UsesInner, u64>) { left.append(right); }
#[derive(Clone)]
pub struct EffectKey { sort: u64 }
impl PartialEq for EffectKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for EffectKey {}
impl PartialOrd for EffectKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for EffectKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let mut scratch = self.sort;
        { scratch = other.sort; }
        scratch.cmp(&other.sort)
    }
}
pub fn append_effect_block(left: &mut BTreeMap<EffectKey, u64>, right: &mut BTreeMap<EffectKey, u64>) { left.append(right); }
#[derive(Clone)]
pub struct ArithKey { sort: u64 }
impl PartialEq for ArithKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for ArithKey {}
impl PartialOrd for ArithKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for ArithKey {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.sort.wrapping_add(1) < other.sort.wrapping_add(1) { Ordering::Less } else if self.sort == other.sort { Ordering::Equal } else { Ordering::Greater }
    }
}
pub fn append_arithmetic(left: &mut BTreeMap<ArithKey, u64>, right: &mut BTreeMap<ArithKey, u64>) { left.append(right); }
#[derive(Clone)]
pub struct LoopKey { sort: u64 }
impl PartialEq for LoopKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for LoopKey {}
impl PartialOrd for LoopKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for LoopKey {
    fn cmp(&self, other: &Self) -> Ordering {
        loop {
            break self.sort.cmp(&other.sort);
        }
    }
}
pub fn append_loop(left: &mut BTreeMap<LoopKey, u64>, right: &mut BTreeMap<LoopKey, u64>) { left.append(right); }
#[derive(Clone, Copy)]
pub struct Flag(pub bool);
impl std::ops::Not for Flag {
    type Output = bool;
    fn not(self) -> bool {
        std::hint::black_box(());
        !self.0
    }
}
#[derive(Clone)]
pub struct NotKey { sort: u64, flag: Flag }
impl PartialEq for NotKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for NotKey {}
impl PartialOrd for NotKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for NotKey {
    fn cmp(&self, other: &Self) -> Ordering {
        if !self.flag { Ordering::Equal } else { self.sort.cmp(&other.sort) }
    }
}
pub fn append_custom_not(left: &mut BTreeMap<NotKey, u64>, right: &mut BTreeMap<NotKey, u64>) { left.append(right); }
#[derive(Clone)]
pub struct Nested { sort: u64 }
#[derive(Clone)]
pub struct BoxedNested { nested: Nested }
impl std::ops::Deref for BoxedNested {
    type Target = Nested;
    fn deref(&self) -> &Nested {
        std::hint::black_box(());
        &self.nested
    }
}
#[derive(Clone)]
pub struct DerefKey { boxed: BoxedNested }
impl PartialEq for DerefKey { fn eq(&self, other: &Self) -> bool { self.boxed.sort == other.boxed.sort } }
impl Eq for DerefKey {}
impl PartialOrd for DerefKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for DerefKey {
    fn cmp(&self, other: &Self) -> Ordering { self.boxed.sort.cmp(&other.boxed.sort) }
}
pub fn append_implicit_deref(left: &mut BTreeMap<DerefKey, u64>, right: &mut BTreeMap<DerefKey, u64>) { left.append(right); }
pub struct LocalDrop;
impl Drop for LocalDrop { fn drop(&mut self) { std::hint::black_box(()); } }
#[derive(Clone)]
pub struct DestructorKey { sort: u64 }
impl PartialEq for DestructorKey { fn eq(&self, other: &Self) -> bool { self.sort == other.sort } }
impl Eq for DestructorKey {}
impl PartialOrd for DestructorKey { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for DestructorKey {
    fn cmp(&self, other: &Self) -> Ordering {
        { let _guard = LocalDrop; }
        self.sort.cmp(&other.sort)
    }
}
pub fn append_implicit_destructor(left: &mut BTreeMap<DestructorKey, u64>, right: &mut BTreeMap<DestructorKey, u64>) { left.append(right); }
pub fn append_generic<K: Ord + Clone, V: Clone>(left: &mut BTreeMap<K, V>, right: &mut BTreeMap<K, V>) -> u64 {
    left.append(right);
    left.len() as u64
}
pub fn append_copy_generic<K: Ord + Copy, V: Copy>(left: &mut BTreeMap<K, V>, right: &mut BTreeMap<K, V>) -> u64 {
    left.append(right);
    left.len() as u64
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["append_no_clone"]["todo"], "map append requires an inert key snapshot")
            self.assertEqual(items["append_panic_key"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_drop_key"]["todo"], "map append requires an inert key snapshot")
            self.assertEqual(items["append_overloaded_inner"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_effect_block"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_arithmetic"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_loop"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_custom_not"]["todo"], "map append key Ord::cmp effects")
            self.assertIn(items["append_implicit_deref"]["todo"], ["map append key Ord::cmp effects", "map append key Ord::cmp"])
            self.assertEqual(items["append_implicit_destructor"]["todo"], "map append key Ord::cmp effects")
            self.assertEqual(items["append_generic"]["todo"], "map append requires inert comparisons and drops")
            self.assertEqual(items["append_copy_generic"]["todo"], "map append requires inert comparisons and drops")


if __name__ == "__main__":
    unittest.main()
