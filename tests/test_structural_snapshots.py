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
class StructuralSnapshots(unittest.TestCase):
    def test_optional_snapshot_before_branch_join(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub struct Entry { pub state: Vec<i32>, pub tag: i32 }
impl Clone for Entry {
    fn clone(&self) -> Self { panic!("as_ref never calls Clone") }
}
pub struct Table { pub entries: Vec<Option<Entry>>, pub min: i32, pub max: i32 }
impl Table {
    fn valid(&self, idx: i32) -> bool { idx >= self.min && idx <= self.max }
    fn get(&self, idx: i32, calls: &mut i32) -> Option<&Entry> {
        if self.valid(idx) {
            self.entries[{ *calls += 1; (idx - self.min) as usize }].as_ref()
        } else {
            None
        }
    }
    fn select(&self, idx: i32, calls: &mut i32) -> Option<&Entry> {
        match idx {
            -1 => self.entries[2].as_ref(),
            n if n > 2 => { *calls += 1; self.entries[0].as_ref() },
            2 => None,
            _ => self.choose(idx, calls),
        }
    }
    fn choose(&self, idx: i32, calls: &mut i32) -> Option<&Entry> {
        if idx < -3 { return None; }
        if idx >= 0 {
            self.entries[1].as_ref()
        } else if self.valid(idx) {
            self.get(idx, calls)
        } else {
            self.entries[0].as_ref()
        }
    }
}
pub fn probe(x: i8) -> i32 {
    let table = Table {
        entries: vec![
            Some(Entry { state: vec![3], tag: 5 }),
            None,
            Some(Entry { state: vec![7], tag: 11 }),
        ],
        min: -2,
        max: 0,
    };
    let mut calls = 0;
    let idx = (x % 7) as i32;
    let a = table.get(idx, &mut calls);
    let mut r = 0i32;
    if let Some(v) = a { r += v.tag + v.state[0]; }
    if let Some(v) = table.choose(idx, &mut calls) { r += 100 * v.tag + v.state[0]; }
    if let Some(v) = table.select(idx, &mut calls) { r += 10 * v.state[0]; }
    10000 * calls + r
}
pub fn interior(data: &Option<std::cell::Cell<i32>>, ok: bool) -> Option<&std::cell::Cell<i32>> {
    if ok { data.as_ref() } else { None }
}
pub fn exclusive(data: &mut Option<Entry>, ok: bool) -> Option<&mut Entry> {
    if ok { data.as_mut() } else { None }
}

pub struct Effect(Vec<i32>);
impl Drop for Effect {
    fn drop(&mut self) { panic!("drop") }
}
pub fn effect(data: &[Option<Effect>], ok: bool) -> Option<&Effect> {
    if ok { data[0].as_ref() } else { None }
}
pub struct Shared(std::rc::Rc<i32>);
pub fn refcount(data: &[Option<Shared>], ok: bool) -> Option<&Shared> {
    if ok { data[0].as_ref() } else { None }
}
pub struct Slot { n: i32, flag: std::cell::Cell<bool> }
pub fn cell(data: &[Option<Slot>], ok: bool) -> Option<&Slot> {
    if ok { data[0].as_ref() } else { None }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "256"],
                           check=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 256)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("Table_get", "Table_choose", "Table_select", "probe"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("interior", "exclusive", "effect", "refcount", "cell"):
                self.assertTrue(items[name]["todo"], name)

    def test_nested_immutable_reader_snapshots(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub struct Reader<'a> { text: &'a str }
pub struct Store<R> { reader: R }

pub fn make<'a>(text: &'a str) -> Store<Reader<'a>> {
    Store { reader: Reader { text } }
}

pub fn read(store: Store<Reader<'_>>) -> u32 {
    store.reader.text.len() as u32
}

pub fn root(n: u32) -> u32 {
    let input = if n == 0 { "a" } else { "abcd" };
    read(make(input)) + n
}

pub struct BadCell<'a> { value: &'a std::cell::Cell<u32> }
pub struct Mut<'a> { value: &'a mut u32 }
pub struct Manual(u32);
impl Clone for Manual {
    fn clone(&self) -> Self { Manual(self.0 + 1) }
}
pub struct ManualRef<'a> { value: &'a Manual }
pub struct Cycle<'a> { next: Option<&'a Cycle<'a>>, value: u32 }
pub struct CycleRef<'a> { value: &'a Cycle<'a> }
pub struct Dropish(String);
impl Drop for Dropish {
    fn drop(&mut self) {}
}
pub struct PhantomReader<'a, T> { value: &'a u32, marker: std::marker::PhantomData<T> }
pub struct ProjectedReader<'a, I: Iterator> { value: &'a u32, iter: std::vec::IntoIter<I::Item> }

pub fn cell_root(input: &std::cell::Cell<u32>) -> Store<BadCell<'_>> {
    Store { reader: BadCell { value: input } }
}

pub fn manual_root(input: &Manual) -> Store<ManualRef<'_>> {
    Store { reader: ManualRef { value: input } }
}

pub fn cyclic_root<'a>(input: &'a Cycle<'a>) -> Store<CycleRef<'a>> {
    Store { reader: CycleRef { value: input } }
}

pub fn phantom_root(input: &u32) -> Store<PhantomReader<'_, Dropish>> {
    Store { reader: PhantomReader { value: input, marker: std::marker::PhantomData } }
}

pub fn projected_root<'a, I: Iterator>(input: &'a u32, iter: std::vec::IntoIter<I::Item>) -> Store<ProjectedReader<'a, I>> {
    Store { reader: ProjectedReader { value: input, iter } }
}

pub fn mut_root(input: &mut u32) -> Store<Mut<'_>> {
    Store { reader: Mut { value: input } }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["make", "read", "root"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_root"]["todo"], "borrowed generic argument BadCell<'_>")
            self.assertEqual(items["mut_root"]["todo"], "loan wrapper return")
            self.assertEqual(items["manual_root"]["todo"], "borrowed generic argument ManualRef<'_>")
            self.assertEqual(items["cyclic_root"]["todo"], "whole use of partial struct Cycle")
            self.assertIsNone(items["phantom_root"]["todo"])
            self.assertEqual(items["projected_root"]["todo"], "borrowed generic argument ProjectedReader<'_, I>")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "structural_snapshot_test.blood").write_text("""namespace baport
test "structural snapshot literals" {
    assert root(0) == 1
    assert root(4) == 8
    assert phantom_root(7u32).reader.value == 7u32
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "structural_snapshot_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
