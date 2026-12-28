import json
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class HigherRankedCallbacks(unittest.TestCase):
    def verify(self, source_text):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "hr.rs"
        source.write_text(source_text)
        port = root / "port"
        subprocess.run(
            [*CLI, source, port, "--verify"],
            check=True,
            capture_output=True,
            text=True,
        )
        report = json.loads((port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def verify_fallible(self, source_text):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "hr.rs"
        source.write_text(source_text)
        port = root / "port"
        result = subprocess.run(
            [*CLI, source, port],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0 or not (port / "translation.json").exists():
            return None
        report = json.loads((port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_shared_ref_output_is_owned_snapshot(self):
        # A higher-ranked callback returning a shared reference tied to its
        # input: non-capturing implementations can only name input data or
        # statics, so the owned snapshot copy preserves every observable read.
        todos = self.verify("""
fn ident<'f>(x: &'f u32) -> &'f u32 { x }

pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> &'f u32,
{
    *f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(ident, &(x % 10)) + apply(|v: &u32| v, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_shared_ref_input_scalar_output(self):
        todos = self.verify("""
fn count(x: &u32) -> u32 { *x + 1 }

pub fn apply<F: FnOnce(&u32) -> u32>(f: F, x: &u32) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(count, &(x % 10)) + apply(|v: &u32| *v + 2, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_slice_roundtrip(self):
        # The parse_str shape in miniature: a byte slice in, a subslice view
        # out, copied through owned snapshots on both sides.
        todos = self.verify("""
fn first<'f>(x: &'f [u8]) -> &'f [u8] { &x[..1.min(x.len())] }

pub fn apply<F>(f: F, x: &[u8]) -> u32
where
    F: for<'f> FnOnce(&'f [u8]) -> &'f [u8],
{
    f(x).len() as u32
}

pub fn probe(x: u32) -> u32 {
    let data = [x as u8, 2, 3];
    apply(first, &data) * 100 + apply(|v: &[u8]| v, &data)
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_fallible_fn_item_callback_value_abi(self):
        # The fail channel cannot cross a function value: the wrapper
        # captures it into the std.Result value ABI.
        todos = self.verify("""
fn check(x: &u32) -> Result<&u32, ()> { if *x < 100 { Ok(x) } else { Err(()) } }

pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> Result<&'f u32, ()>,
{
    match f(x) {
        Ok(v) => *v,
        Err(()) => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    apply(check, &(x % 200))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_fallible_closure_literal_callback(self):
        todos = self.verify("""
pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> Result<&'f u32, ()>,
{
    match f(x) {
        Ok(v) => *v,
        Err(()) => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    apply(|v: &u32| if *v < 50 { Ok(v) } else { Err(()) }, &(x % 200))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_effectful_callback_rejected(self):
        # A callback whose implementation mutates state cannot travel as a
        # function value; the caller must stay blocked.
        todos = self.verify_fallible("""
use std::sync::atomic::{AtomicU64, Ordering};
pub static EFFECT: AtomicU64 = AtomicU64::new(0);

fn evil(x: &u32) -> u32 {
    EFFECT.fetch_add(1, Ordering::SeqCst);
    *x
}

pub fn apply<F: FnOnce(&u32) -> u32>(f: F, x: &u32) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(evil, &(x % 10))
}
""")
        assert todos is not None
        self.assertIsNotNone(todos.get("probe"))

    def test_interior_mutability_input_rejected(self):
        # A shared reference to interior-mutability data cannot snapshot:
        # mutations through the cell would be lost at the copy boundary.
        todos = self.verify_fallible("""
use std::cell::Cell;

fn read_cell(c: &Cell<u32>) -> u32 {
    c.set(c.get() + 1);
    c.get()
}

pub fn apply<F: FnOnce(&Cell<u32>) -> u32>(f: F, x: &Cell<u32>) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    let c = Cell::new(x % 200);
    apply(read_cell, &c)
}
""")
        assert todos is not None
        self.assertIsNotNone(todos.get("probe"))

    def test_interior_mutability_output_rejected(self):
        todos = self.verify_fallible("""
use std::cell::Cell;

fn leak<'f>(x: &'f u32, cell: &'f Cell<u32>) -> &'f Cell<u32> {
    let _ = x;
    cell
}

pub fn apply<'f, F>(f: F, x: &'f u32, cell: &'f Cell<u32>) -> u32
where
    F: FnOnce(&'f u32, &'f Cell<u32>) -> &'f Cell<u32>,
{
    f(x, cell).get()
}

pub fn probe(x: u32) -> u32 {
    let c = Cell::new(7u32);
    apply(leak, &(x % 200), &c)
}
""")
        assert todos is not None
        self.assertIsNotNone(todos.get("probe"))


if __name__ == "__main__":
    unittest.main()
