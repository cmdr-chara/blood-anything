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

#[derive(Clone)]
pub struct Table { pub offsets: Vec<usize> }
#[derive(Clone, Copy)]
pub struct Count(pub usize);
pub struct Buffer { pub slots: Vec<Option<usize>>, pub source: Table }
impl Buffer {
    fn allocate(source: Table) -> Self {
        let n = source.offsets.last().map_or(Count(0), |&end| Count(end));
        Self { slots: vec![None; n.0], source }
    }
}
pub struct Custom(pub usize);
impl Clone for Custom {
    fn clone(&self) -> Self { panic!("custom clone") }
}
pub trait Provider {
    fn table(&self) -> &Table;
    fn custom(&self) -> &Custom { &Custom(3) }
}

struct Inner { pub value: usize, source: Arc<dyn Provider> }
pub struct Reader { inner: Arc<Inner> }

impl Reader {
    pub fn new(source: Arc<dyn Provider>) -> Self {
        Self { inner: Arc::new(Inner { value: 7, source }) }
    }
    pub fn lookup(&self) -> &Table { self.inner.source.table() }
    pub fn allocate(&self) -> Buffer { Buffer::allocate(self.lookup().clone()) }
    pub fn custom(&self) -> &Custom { self.inner.source.custom() }
    pub fn duplicate(&self) -> Custom { self.custom().clone() }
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
    pub fn buffer(&self) -> metadata::Buffer { self.reader.allocate() }
    pub fn alias(&self) -> metadata::Buffer { self.buffer() }
    pub fn duplicate(&self) -> metadata::Custom { self.reader.duplicate() }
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
    assert_eq!(search.buffer().slots, vec![None; 6]);
    assert_eq!(search.alias().source.offsets, vec![0, 2, 6]);
    assert_eq!(counter.calls.get(), 6);
    let empty = Search { reader: Reader::new(Arc::new(Counter {
        table: Table { offsets: vec![] }, calls: Cell::new(0)
    })) };
    assert!(empty.buffer().slots.is_empty());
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
            for method in ("checked", "twice", "dropped", "duplicate"):
                self.assertTrue(todo["Search_" + method])
            for method in ("count", "offset", "buffer", "alias"):
                self.assertIsNone(todo["Search_" + method])
            port = out / "port.blood"
            text = port.read_text()
            self.assertEqual(text.count("this()"), 3)
            special = re.search(r"fn (select_\w+)\(", text)[1]
            port.write_text(text + """
priv fn tableView() -> Ext_metadata__Table {
    Ext_metadata__Table { offsets: [0u64, 2u64, 6u64].to_vec() }
}
priv fn emptyTable() -> Ext_metadata__Table {
    Ext_metadata__Table { offsets: [] }
}
test "byte offsets through a forwarded method" {
    let values = [0u64, 2u64, 6u64]
    assert select<u8>([], 0).is_none()
    assert match select<u64>(values, 1) { .Some(x) => x == 2, _ => false }
    assert match SPECIAL(values, 1) { .Some(x) => x == 2, _ => false }
    assert Search_count(tableView) == 3
    let buffer = Search_buffer(tableView)
    assert buffer.slots.len() == 6
    assert buffer.slots[0].is_none()
    assert buffer.slots[5].is_none()
    assert Search_alias(tableView).source.offsets[1] == 2
    assert Search_buffer(emptyTable).slots.len() == 0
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
