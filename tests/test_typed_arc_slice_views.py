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


APP = r'''
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub struct Patterns {
    values: Arc<[String]>,
}
impl Patterns {
    pub fn new(values: Vec<String>) -> Patterns {
        Patterns { values: Arc::from(values) }
    }
}
pub fn patterns(p: &Patterns) -> &[String] {
    &p.values
}
pub fn effect_patterns(p: &Patterns, calls: &mut usize) -> usize {
    patterns({ *calls += 1; p }).len()
}
pub fn shared_clone(p: &Patterns) -> Arc<[String]> {
    p.values.clone()
}
pub fn strong_count(p: &Patterns) -> usize {
    Arc::strong_count(&p.values)
}
pub fn ptr_same(a: &Patterns, b: &Patterns) -> bool {
    Arc::ptr_eq(&a.values, &b.values)
}

pub struct Inner {
    pub x: u32,
}
pub struct Wrapper {
    pub shared: Arc<Inner>,
}
pub fn read_direct(w: &Wrapper) -> u32 {
    w.shared.x
}
pub fn clone_inner(w: &Wrapper) -> Arc<Inner> {
    w.shared.clone()
}
pub fn make_local(calls: &mut u32) -> Rc<Inner> {
    Rc::new(Inner { x: { *calls += 1; *calls } })
}
pub fn local_value(handle: &Rc<Inner>) -> u32 {
    handle.x
}
pub struct Label { pub text: Rc<str> }
pub fn label(text: &str) -> Label { Label { text: Rc::from(text) } }
pub fn label_count(value: &Label) -> usize { Rc::strong_count(&value.text) }
pub fn label_eq(a: &Label, b: &Label) -> bool { Rc::ptr_eq(&a.text, &b.text) }
pub struct Labels { pub values: std::cell::RefCell<Vec<Label>>, pub base: usize }
impl Labels {
    pub fn count(&self) -> usize { self.values.borrow().len() }
    pub fn total(&self) -> usize { self.base + self.count() }
}
pub struct Position { pub index: Option<usize> }
pub struct Selected { pub current: std::cell::RefCell<Position> }
impl Selected {
    pub fn index(&self) -> Option<usize> { self.current.borrow().index }
}
pub fn local_slice(handles: &Rc<[String]>) -> &[String] {
    handles
}
pub fn local_count(handle: &Rc<Inner>) -> usize {
    Rc::strong_count(handle)
}
pub fn local_same(a: &Rc<Inner>, b: &Rc<Inner>) -> bool {
    Rc::ptr_eq(a, b)
}
pub fn local_custom(input: OddClone) -> Rc<OddClone> { Rc::new(input) }
pub fn local_drop(input: DropElement) -> Rc<DropElement> { Rc::new(input) }
pub fn local_cell(input: Cell<u32>) -> Rc<Cell<u32>> { Rc::new(input) }
pub struct Borrowed<'a> {
    pub record: &'a Inner,
    pub opaque: &'a dyn std::fmt::Debug,
}
impl Inner {
    pub fn number(&self) -> u32 { self.x }
}
pub fn field(b: &Borrowed<'_>) -> u32 { b.record.x }
pub fn forward(b: &Borrowed<'_>) -> u32 { b.record.number() }
pub fn escape<'a>(b: &Borrowed<'a>) -> &'a Inner { b.record }
pub fn replace<'a>(b: &mut Borrowed<'a>, other: &'a Inner) { b.record = other; }

pub struct NameTable {
    table: HashMap<Arc<str>, u32>,
}
pub fn NameTable_new(table: HashMap<Arc<str>, u32>) -> NameTable {
    NameTable { table }
}
pub fn lookup(table: &NameTable, name: &str) -> Option<u32> {
    table.table.get(name).copied()
}

pub struct Rec {
    value: u32,
    next: Option<Arc<Rec>>,
}
pub fn recursive_value(r: &Rec) -> u32 {
    r.value + r.next.as_ref().map(|n| n.value).unwrap_or(0)
}

pub struct Node {
    value: u32,
    next: Option<Arc<Node>>,
}
pub struct NodeSlice {
    values: Arc<[Node]>,
}
pub fn node_slice(v: &NodeSlice) -> &[Node] {
    &v.values
}

pub struct OddClone {
    x: u32,
}
impl Clone for OddClone {
    fn clone(&self) -> Self {
        Self { x: self.x + 1 }
    }
}
pub struct OddCloneBox {
    shared: Arc<OddClone>,
}
pub fn odd_clone_value(v: &OddCloneBox) -> u32 {
    v.shared.x
}
pub struct OddCloneSlice {
    values: Arc<[OddClone]>,
}
pub fn odd_clone_slice(v: &OddCloneSlice) -> &[OddClone] {
    &v.values
}

pub struct CellPatterns {
    values: Arc<[Cell<bool>]>,
}
pub fn cell_patterns(p: &CellPatterns) -> &[Cell<bool>] {
    &p.values
}

pub struct DropElement(String);
impl Drop for DropElement {
    fn drop(&mut self) {}
}
pub struct DropPatterns {
    values: Arc<[DropElement]>,
}
pub fn drop_patterns(p: &DropPatterns) -> &[DropElement] {
    &p.values
}
'''

ORACLE = r'''
use std::collections::HashMap;
use arcviews::{clone_inner, effect_patterns, lookup, patterns, read_direct, Inner, Patterns, Wrapper};

fn main() {
    let values = Patterns::new(vec!["alpha".into(), "beta".into(), "gamma".into()]);
    assert_eq!(patterns(&values), ["alpha", "beta", "gamma"]);
    assert_eq!(patterns(&values)[1], "beta");
    let empty = Patterns::new(Vec::new());
    assert_eq!(patterns(&empty).len(), 0);
    let mut calls = 0usize;
    assert_eq!(effect_patterns(&values, &mut calls), 3);
    assert_eq!(calls, 1);
    assert_eq!(effect_patterns(&empty, &mut calls), 0);
    assert_eq!(calls, 2);
    let shared = arcviews::shared_clone(&values);
    assert_eq!(&*shared, ["alpha", "beta", "gamma"]);

    let wrapper = Wrapper { shared: std::sync::Arc::new(Inner { x: 42 }) };
    assert_eq!(read_direct(&wrapper), 42);
    assert_eq!(clone_inner(&wrapper).x, 42);
    let mut local_calls = 10;
    let first = arcviews::make_local(&mut local_calls);
    let second = arcviews::make_local(&mut local_calls);
    assert_eq!(local_calls, 12);
    assert_eq!(arcviews::local_value(&first), 11);
    assert_eq!(arcviews::local_value(&second), 12);
    assert_eq!(&*arcviews::label("città").text, "città");
    let labels = arcviews::Labels { values: vec![arcviews::label("città")].into(), base: 7 };
    assert_eq!(labels.total(), 8);
    let selected = arcviews::Selected { current: arcviews::Position { index: Some(4) }.into() };
    assert_eq!(selected.index(), Some(4));
    let slice = std::rc::Rc::from([String::from("città")]);
    assert_eq!(arcviews::local_slice(&slice), ["città"]);
    let borrowed = arcviews::Borrowed { record: &first, opaque: &0u8 };
    assert_eq!(arcviews::field(&borrowed), 11);
    assert_eq!(arcviews::forward(&borrowed), 11);
    let mut table = HashMap::new();
    table.insert(std::sync::Arc::<str>::from("year"), 7);
    table.insert(std::sync::Arc::<str>::from("month"), 3);
    let names = arcviews::NameTable_new(table);
    assert_eq!(lookup(&names, "year"), Some(7));
    assert_eq!(lookup(&names, "month"), Some(3));
    assert_eq!(lookup(&names, "day"), None);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedArcSliceViews(unittest.TestCase):
    def test_shared_arc_slice_views(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "arcviews"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["patterns"]["todo"])
            self.assertIsNone(items["effect_patterns"]["todo"])
            self.assertIsNone(items["shared_clone"]["todo"])
            self.assertIsNone(items["read_direct"]["todo"])
            self.assertIsNone(items["clone_inner"]["todo"])
            for name in ["make_local", "local_value", "local_slice", "field", "forward", "label"]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["local_count", "local_same", "local_custom", "local_drop", "local_cell",
                         "escape", "replace", "label_count"]:
                self.assertIsNotNone(items[name]["todo"], name)
            self.assertIsNone(items["label_eq"]["todo"])
            self.assertRegex((port / "port.blood").read_text(), r"fn label_eq\(a: BaRcProjection\w+, b: BaRcProjection\w+\)")
            self.assertIsNone(items["NameTable_new"]["todo"])
            for name in ["Labels_count", "Labels_total", "Selected_index"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNone(items["lookup"]["todo"])
            self.assertEqual(items["recursive_value"]["todo"], "unavailable field Rec.next")
            self.assertEqual(items["node_slice"]["todo"], "unsupported item NodeSlice")
            self.assertEqual(items["odd_clone_value"]["todo"], "unsupported item OddCloneBox")
            self.assertEqual(items["odd_clone_slice"]["todo"], "unsupported item OddCloneSlice")
            self.assertEqual(items["strong_count"]["todo"], "call to std::sync::Arc::<T, A>::strong_count")
            self.assertEqual(items["ptr_same"]["todo"], "call to std::sync::Arc::<T, A>::ptr_eq")
            self.assertEqual(items["cell_patterns"]["todo"], "unsupported item CellPatterns")
            self.assertEqual(items["drop_patterns"]["todo"], "unsupported item DropPatterns")
            blood = (port / "port.blood").read_text()
            self.assertIn("pub struct Patterns { values: Vec<str> }", blood)
            self.assertIn("pub struct Wrapper { shared: Inner }", blood)
            self.assertIn("pub struct NameTable { table: Map<str, u32> }", blood)
            self.assertNotIn("pub struct CellPatterns", blood)
            self.assertNotIn("pub struct DropPatterns", blood)
            self.assertNotIn("pub struct NodeSlice", blood)
            self.assertNotIn("pub struct OddCloneBox", blood)
            self.assertNotIn("pub struct OddCloneSlice", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "shared arc slice data matches rust oracle" {
    let values = Patterns { values: ["alpha", "beta", "gamma"] }
    assert patterns(values).len() == 3u64
    assert patterns(values)[1] == "beta"
    assert patterns(Patterns { values: [] }).len() == 0u64
}

test "arc slice receiver literals and effects" {
    assert patterns(Patterns { values: ["alpha", "beta"] })[1] == "beta"
    let calls = 0u64
    assert effect_patterns(Patterns { values: ["alpha", "beta", "gamma"] }, mut calls) == 3u64
    assert calls == 1u64
    assert effect_patterns(Patterns { values: [] }, mut calls) == 0u64
    assert calls == 2u64
    let copied = shared_clone(Patterns { values: ["alpha", "beta"] })
    assert copied.len() == 2u64
    assert copied[1] == "beta"
}

test "local shared data evaluates each initializer once" {
    let calls = 10u32
    let first = make_local(mut calls)
    let second = make_local(mut calls)
    assert calls == 12u32
    assert local_value(first) == 11u32
    assert local_value(second) == 12u32
    let borrowed = BorrowedView { record: move first }
    assert field(borrowed) == 11u32
    assert forward(borrowed) == 11u32
    let names: Vec<str> = ["città"]
    assert local_slice(names)[0] == "città"
    assert label("città").text == "città"
    assert Labels_total(LabelsView { values: .Some(1), base: 7 }) == 8
    assert Selected_index(SelectedView { current: .Some(PositionView { index: .Some(4) }) }).unwrap_or(0) == 4
}

test "transparent immutable arc struct and hash key match rust oracle" {
    let wrapper = Wrapper { shared: Inner { x: 42u32 } }
    assert read_direct(wrapper) == 42u32
    assert clone_inner(wrapper).x == 42u32
    let table: Map<str, u32> = Map.new()
    table.insert("year", 7u32)
    table.insert("month", 3u32)
    let names = NameTable_new(move table)
    assert lookup(names, "year") == .Some(7u32)
    assert lookup(names, "month") == .Some(3u32)
    assert lookup(names, "day") == .None
}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            if os.environ.get("BLOOD_CC"):
                env["BLOOD_CC"] = os.environ["BLOOD_CC"]
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=4 passed=4", tested.stdout)


if __name__ == "__main__":
    unittest.main()
