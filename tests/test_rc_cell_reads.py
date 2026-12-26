import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Ticket(Rc<Cell<u32>>);
impl Drop for Ticket {
    fn drop(&mut self) { self.0.set(self.0.get() + 1); }
}
struct State<T> { value: T, ticket: Ticket }
type Shared<T> = Rc<RefCell<State<T>>>;
struct Handle(Shared<u32>);
struct Pair { x: i32, y: i32 }

fn read<T: Copy>(state: &Shared<T>) -> T { state.borrow().value }
fn first(pair: &Rc<RefCell<Pair>>) -> i32 { pair.borrow().x }
impl Handle {
    fn get(&self) -> u32 { self.0.borrow().value }
}
"""


ORACLE = r"""
fn main() {
    let drops = Rc::new(Cell::new(0));
    let state = Rc::new(RefCell::new(State { value: 0, ticket: Ticket(drops.clone()) }));
    let alias = Handle(state.clone());
    println!("namespace baport");
    for (i, n) in [0, 17, u32::MAX].into_iter().enumerate() {
        alias.0.borrow_mut().value = n;
        let guard = state.borrow();
        let value = alias.0.try_borrow().unwrap().value;
        let pair = Rc::new(RefCell::new(Pair { x: n as i32, y: 99 }));
        println!("test \"shared read {i}\" {{");
        println!("    let s: Option<StateView<u32>> = .Some(StateView<u32> {{ value: {value} }})");
        println!("    assert read<u32>(s) == {}", read(&state));
        println!("    assert Handle_get(s) == {}", alias.get());
        println!("    let p: Option<Pair> = .Some(Pair {{ x: {}, y: 99 }})", n as i32);
        println!("    assert first(p) == {}\n}}", first(&pair));
        assert_eq!(guard.value, n);
        assert_eq!(Rc::strong_count(&state), 2);
    }
    let writer = alias.0.borrow_mut();
    assert!(state.try_borrow().is_err());
    std::panic::set_hook(Box::new(|_| {}));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&state))).is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| alias.get())).is_err());
    drop(writer);
    assert_eq!(read(&state), u32::MAX);
    drop(state);
    assert_eq!(drops.get(), 0);
    drop(alias);
    assert_eq!(drops.get(), 1);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RcCellReads(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "out"

    def translate(self, source):
        path = self.root / "read.rs"
        path.write_text(source)
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_shared_reads_and_borrow_conflict(self):
        todos = self.translate(SOURCE)
        for name in ("read", "first", "Handle_get"):
            self.assertIsNone(todos[name], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = subprocess.check_output([binary], text=True)
        path = self.port / "read_test.blood"
        path.write_text(tests)
        subprocess.run(["blood", "test"], cwd=self.port, check=True)
        path.write_text("""namespace baport
test "direct conflict" {
    let s: Option<StateView<u32>> = .None
    let ignored = read<u32>(s)
}
test "wrapper conflict" {
    let s: Option<StateView<u32>> = .None
    let ignored = Handle_get(s)
}
""")
        result = subprocess.run(["blood", "test"], cwd=self.port, capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=0 failed=2", output, output)
        self.assertIn("assertion_failed", output, output)

    def test_reject_unchecked_access(self):
        todos = self.translate(SOURCE + """
fn take(s: Shared<u32>) -> u32 { s.borrow().value }
fn exclusive(s: &mut Shared<u32>) -> u32 { s.borrow().value }
fn write(s: &Shared<u32>) -> u32 { s.borrow_mut().value }
fn escape(s: &Shared<u32>) -> std::cell::Ref<'_, State<u32>> { s.borrow() }
fn clone_value(s: &Shared<String>) -> String { s.borrow().value.clone() }
fn reference(s: &Shared<&'static u32>) -> &'static u32 { s.borrow().value }
fn duplicate(s: &Shared<u32>) -> u32 { s.borrow().value + s.borrow().value }
fn alias(s: &Shared<u32>) -> u32 { let other = s.clone(); other.borrow().value }
fn effect(s: &Shared<u32>) -> u32 { s.borrow_mut().value = 2; s.borrow().value }
fn indirect(s: &Shared<u32>) -> u32 { read(s) }
struct TwoCells { left: Shared<u32>, right: Shared<u32> }
fn left(s: &TwoCells) -> u32 { s.left.borrow().value }
fn right(s: &TwoCells) -> u32 { s.right.borrow().value }
struct Proxy { inner: Handle }
impl std::ops::Deref for Proxy {
    type Target = Handle;
    fn deref(&self) -> &Handle { panic!("effect") }
}
fn custom_deref(s: &Proxy) -> u32 { s.0.borrow().value }
struct Fake;
impl Fake { fn borrow(&self) -> Pair { Pair { x: 3, y: 4 } } }
fn other(s: &Rc<Fake>) -> i32 { s.borrow().x }
mod shadow {
    use super::*;
    trait Borrow { fn borrow(&self) -> Pair; }
    impl Borrow for Shared<u32> { fn borrow(&self) -> Pair { panic!("effect") } }
    pub fn custom(s: &Shared<u32>) -> i32 { s.borrow().x }
}
""")
        for name in ("take", "exclusive", "write", "escape", "clone_value", "reference",
                     "duplicate", "alias", "effect", "indirect", "left", "right",
                     "custom_deref", "custom"):
            self.assertTrue(todos[name], name)
        self.assertIsNone(todos["other"])
        self.assertIn("Fake_borrow(s).x", (self.port / "port.blood").read_text())
