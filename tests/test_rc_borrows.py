import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::{cell::Cell, rc::Rc};

struct Guard(Rc<Cell<u32>>);
impl Drop for Guard {
    fn drop(&mut self) { self.0.set(self.0.get() + 1); }
}
struct Entry<T> { count: T, step: u32, guard: Guard, flags: Vec<Cell<u32>> }
struct Pair { x: u32, y: u32 }
fn value<T: Copy>(entry: &Rc<Entry<T>>) -> T { entry.count }
fn sum(a: &Rc<Pair>, b: &Rc<Pair>) -> u32 { a.x.wrapping_add(b.y) }
impl<T> Entry<T> {
    fn step(self: &Rc<Self>) -> u32 { self.step }
}
"""

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for (i, (x, y)) in [(3, 7), (u32::MAX, 1), (0, u32::MAX)].into_iter().enumerate() {
        let drops = Rc::new(Cell::new(0));
        let e = Rc::new(Entry {
            count: x, step: y, guard: Guard(drops.clone()), flags: vec![Cell::new(17)],
        });
        let other = e.clone();
        let p = Rc::new(Pair { x, y });
        println!("test \"Rc input {i}\" {{");
        println!("    let p = Pair {{ x: {x}, y: {y} }}");
        println!("    let e = EntryView<u32> {{ count: {x}, step: {y} }}");
        println!("    assert sum(p, p) == {}", sum(&p, &p));
        println!("    assert value<u32>(e) == {}", value(&e));
        println!("    assert Entry_T__step<u32>(e) == {}", other.step());
        println!("}}");
        assert_eq!(Rc::strong_count(&e), 2);
        assert_eq!(e.flags[0].get(), 17);
        drop(other);
        assert_eq!(drops.get(), 0);
        drop(e);
        assert_eq!(drops.get(), 1);
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RcBorrows(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "out"

    def translate(self, code):
        path = self.root / "inputs.rs"
        path.write_text(code)
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def compare(self, code, main):
        oracle = self.root / "oracle.rs"
        oracle.write_text(code + main)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = subprocess.check_output([binary], text=True)
        (self.port / "rc_test.blood").write_text(tests)
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_shared_input_matches_rust(self):
        todos = self.translate(SOURCE)
        for name in ("value", "sum", "Entry_T__step"):
            self.assertIsNone(todos[name], name)
        self.compare(SOURCE, ORACLE)

    def test_reject_handle_observation_and_escape(self):
        todos = self.translate(SOURCE + """
fn identity(a: &Rc<Pair>, b: &Rc<Pair>) -> bool { Rc::ptr_eq(a, b) }
fn count(a: &Rc<Pair>) -> usize { Rc::strong_count(a) }
fn weak(a: &Rc<Pair>) -> usize { Rc::weak_count(a) }
fn pointer(a: &Rc<Pair>) -> *const Pair { Rc::as_ptr(a) }
fn copy_handle(a: &Rc<Pair>) -> u32 { let b = a.clone(); b.x }
fn consume(a: Rc<Pair>) -> u32 { a.x }
fn unique(a: &mut Rc<Pair>) -> u32 { a.x }
fn full(a: &Rc<Pair>) -> &Pair { a }
fn escape(a: &Rc<Pair>) -> &u32 { &a.x }
fn store<'a>(a: &'a Rc<Pair>, out: &mut Option<&'a u32>) { *out = Some(&a.x); }
fn guard(a: &Rc<Entry<u32>>) -> u32 { a.guard.0.get() }
fn interior(a: &Rc<Entry<u32>>) { a.flags[0].set(9); }
fn dropped(a: &Rc<Guard>) -> u32 { a.0.get() }
""")
        for name in ("identity", "count", "weak", "pointer", "copy_handle", "consume",
                     "unique", "full", "escape", "store", "guard", "interior", "dropped"):
            self.assertTrue(todos[name], name)
        self.assertIn("Entry.guard", todos["guard"])
        self.assertIn("Entry.flags", todos["interior"])
        self.assertIn("borrowed result", todos["escape"])
        self.assertIn("borrowed writeback", todos["store"])
