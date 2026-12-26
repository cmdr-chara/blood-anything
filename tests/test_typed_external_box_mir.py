import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)

DEP = r'''
#[derive(Clone, Copy)]
pub struct SmallIndex(u32);
impl SmallIndex {
    pub const fn new_unchecked(index: usize) -> SmallIndex {
        SmallIndex(index as u32)
    }
    pub fn as_usize(&self) -> usize {
        self.0 as usize
    }
}
impl core::ops::Index<SmallIndex> for [bool] {
    type Output = bool;
    fn index(&self, index: SmallIndex) -> &bool {
        &self[index.as_usize()]
    }
}

pub struct PatternSet {
    len: usize,
    which: Box<[bool]>,
}
impl PatternSet {
    pub fn new(flags: Vec<bool>) -> PatternSet {
        PatternSet { len: 0, which: flags.into_boxed_slice() }
    }
    pub fn insert(&mut self, index: usize) {
        if !self.which[index] {
            self.len += 1;
            self.which[index] = true;
        }
    }
    #[inline(never)]
    pub fn bit(&self, at: usize) -> bool { self.which[at] }
    pub fn discard(&self, at: usize) -> bool {
        let _ = self.bit(at);
        true
    }
    pub fn capacity(&self) -> usize {
        self.which.len()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_full(&self) -> bool {
        self.len() == self.capacity()
    }
    pub fn contains(&self, index: SmallIndex) -> bool {
        index.as_usize() < self.capacity() && self.which[index]
    }
}

pub struct DropCell(String);
impl Drop for DropCell {
    fn drop(&mut self) {}
}
pub struct DropBox {
    payload: Box<DropCell>,
}
impl DropBox {
    pub fn erase_is_unsound(&self) -> bool {
        true
    }
}
'''

APP = r'''
use depbox::{DropBox, PatternSet, SmallIndex};

pub fn capacity_probe(set: &PatternSet) -> usize {
    set.capacity()
}

pub fn full_probe(set: &PatternSet) -> bool {
    set.is_full()
}

pub fn contains_probe(set: &PatternSet, at: usize) -> bool {
    set.contains(SmallIndex::new_unchecked(at))
}

pub fn discard_probe(set: &PatternSet, at: usize) -> bool {
    set.discard(at)
}

pub fn drop_probe(set: &DropBox) -> bool {
    set.erase_is_unsound()
}
'''

ORACLE = r'''
use depbox::{PatternSet, SmallIndex};
fn main() {
    let mut partial = PatternSet::new(vec![false; 3]);
    partial.insert(0);
    partial.insert(2);
    assert_eq!(partial.capacity(), 3);
    assert!(partial.discard(1));
    assert!(std::panic::catch_unwind(|| partial.discard(3)).is_err());
    assert!(!partial.is_full());
    assert!(partial.contains(SmallIndex::new_unchecked(0)));
    assert!(!partial.contains(SmallIndex::new_unchecked(1)));
    assert!(partial.contains(SmallIndex::new_unchecked(2)));
    assert!(!partial.contains(SmallIndex::new_unchecked(3)));
    let mut full = PatternSet::new(vec![false; 3]);
    full.insert(0);
    full.insert(1);
    full.insert(2);
    assert!(full.is_full());
    let empty = PatternSet::new(vec![]);
    assert_eq!(empty.capacity(), 0);
    assert!(empty.is_full());
    assert!(!empty.contains(SmallIndex::new_unchecked(0)));
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedExternalBoxMir(unittest.TestCase):
    def test_boxed_slice_deref_and_drop_backed_box_negative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "depbox"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndepbox = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("capacity_probe", "full_probe", "contains_probe", "discard_probe"):
                self.assertIsNone(items[name]["todo"])
            self.assertEqual(
                items["drop_probe"]["todo"],
                "external type depbox::DropBox: unsupported box std::boxed::Box<depbox::DropCell>",
            )
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "external boxed slice metadata and reads" {
    let partial = Ext_depbox__PatternSet { len: 2u64, which: [true, false, true] }
    assert capacity_probe(partial) == 3u64
    assert !full_probe(partial)
    assert discard_probe(partial, 1u64)
    assert contains_probe(partial, 0u64)
    assert !contains_probe(partial, 1u64)
    assert contains_probe(partial, 2u64)
    assert !contains_probe(partial, 3u64)
    let full = Ext_depbox__PatternSet { len: 3u64, which: [true, true, true] }
    assert full_probe(full)
}

test "empty external boxed slice" {
    let empty = Ext_depbox__PatternSet { len: 0u64, which: [] }
    assert capacity_probe(empty) == 0u64
    assert full_probe(empty)
    assert !contains_probe(empty, 0u64)
}
''')
            db = root / "native" / "native.db"
            db.parent.mkdir()
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2 passed=2", result.stdout + result.stderr)

            (port / "panic_test.blood").write_text('''namespace baport
test "discarded index result still checks bounds" {
    let empty = Ext_depbox__PatternSet { len: 0u64, which: [] }
    assert discard_probe(empty, 0u64)
}
''')
            trap = subprocess.run(
                ["blood", "test", "discarded index result still checks bounds", "--engine", "native",
                 "--db", str(root / "panic.db")],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("blood trap:", trap.stdout + trap.stderr)
