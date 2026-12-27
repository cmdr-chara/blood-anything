"""A dependency forwards a named shared borrow to a virtual getter."""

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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

DEPENDENCY = """
use std::sync::Arc;

pub struct Table { pub offsets: Vec<usize> }
pub trait Provider { fn table(&self) -> &Table; }

struct Inner { pub value: usize, source: Arc<dyn Provider> }
pub struct Reader { inner: Arc<Inner> }

impl Reader {
    pub fn new(source: Arc<dyn Provider>) -> Self {
        Self { inner: Arc::new(Inner { value: 7, source }) }
    }
    pub fn lookup(&self) -> &Table { self.inner.source.table() }
    pub fn checked(&self) -> &Table {
        assert_ne!(self.inner.value, 0);
        self.inner.source.table()
    }
    pub fn twice(&self) -> &Table {
        self.inner.source.table();
        self.inner.source.table()
    }
    pub fn dropped(&self) -> &Table {
        let _guard = Guard;
        self.inner.source.table()
    }
}
struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!("guard"); } }
"""

SOURCE = """
use metadata::Reader;
pub struct Search { reader: Reader }

pub fn select<T: Copy>(values: &[T], at: usize) -> Option<T> {
    values.get(at).copied()
}
impl Search {
    pub fn offset(&self, at: usize) -> Option<usize> {
        select(&self.reader.lookup().offsets, at)
    }
    pub fn count(&self) -> usize { self.reader.lookup().offsets.len() }
    pub fn checked(&self) -> usize { self.reader.checked().offsets.len() }
    pub fn twice(&self) -> usize { self.reader.twice().offsets.len() }
    pub fn dropped(&self) -> usize { self.reader.dropped().offsets.len() }
}
"""

ORACLE = """
use metadata::{Table, Provider};
use std::sync::Arc;
use std::cell::Cell;

struct Counter { table: Table, calls: Cell<usize> }
impl Provider for Counter {
    fn table(&self) -> &Table {
        self.calls.set(self.calls.get() + 1);
        &self.table
    }
}
fn main() {
    let offsets = "é🌷".char_indices().map(|(i, _)| i).chain([6]).collect();
    let counter = Arc::new(Counter { table: Table { offsets }, calls: Cell::new(0) });
    let search = Search { reader: Reader::new(counter.clone()) };
    assert_eq!(search.count(), 3);
    assert_eq!(search.offset(1), Some(2));
    assert_eq!(search.offset(2), Some(6));
    assert_eq!(search.offset(3), None);
    assert_eq!(counter.calls.get(), 4);
    assert_eq!(select::<usize>(&[0, 2, 6], 1), Some(2));
    assert_eq!(select::<u8>(&[], 0), None);
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "Blood and Rust required")
class VirtualCaptureTest(unittest.TestCase):
    def test_shared_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "metadata"
            (dep / "src").mkdir(parents=True)
            (root / "src").mkdir()
            for path, name in [(dep, "metadata"), (root, "consumer")]:
                (path / "Cargo.toml").write_text(
                    f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                    + ('[dependencies]\nmetadata={path="metadata"}\n' if path == root else "")
                )
            (dep / "src/lib.rs").write_text(DEPENDENCY)
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(SOURCE + ORACLE)
            subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, check=True)
            out = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", root / "Cargo.toml", out],
                check=True, stdout=subprocess.PIPE,
            )
            report = json.loads((out / "translation.json").read_text())
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for method in ("checked", "twice", "dropped"):
                self.assertTrue(todo["Search_" + method])
            for method in ("count", "offset"):
                self.assertIsNone(todo["Search_" + method])
            port = out / "port.blood"
            text = port.read_text()
            self.assertEqual(text.count("this()"), 2)
            special = re.search(r"fn (select_\w+)\(", text)[1]
            port.write_text(text + """
priv fn tableView() -> Ext_metadata__Table {
    Ext_metadata__Table { offsets: [0u64, 2u64, 6u64].to_vec() }
}
test "byte offsets through a forwarded method" {
    let values = [0u64, 2u64, 6u64]
    assert select<u8>([], 0).is_none()
    assert match select<u64>(values, 1) { .Some(x) => x == 2, _ => false }
    assert match SPECIAL(values, 1) { .Some(x) => x == 2, _ => false }
    assert Search_count(tableView) == 3
    assert match Search_offset(tableView, 1) { .Some(x) => x == 2, _ => false }
    assert match Search_offset(tableView, 2) { .Some(x) => x == 6, _ => false }
    assert Search_offset(tableView, 3).is_none()
}
""".replace("SPECIAL", special))
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=out,
                           check=True, stdout=subprocess.PIPE)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=out,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout)
