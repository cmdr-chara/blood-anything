"""A host-provided length is valid only for one proven collection read."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::cell::{Ref, RefCell};
use std::rc::Rc;

struct Bag<T> { entries: Vec<T> }
type Shared<T> = Rc<RefCell<Bag<T>>>;
struct Handle(Shared<i32>);
#[derive(Debug, PartialEq)]
enum Issue { Locked, Missing }

fn count<T>(input: &Shared<T>) -> usize { input.borrow().entries.len() }
fn forward_counter(input: &Shared<i32>) -> usize { count(input) }
fn forward_checked(handle: &Handle) -> Result<usize, Issue> { handle.checked() }
impl Handle {
    fn empty(&self) -> bool { self.0.borrow().entries.is_empty() }
    fn inspect(&self) -> Result<Ref<'_, Bag<i32>>, Issue> {
        self.0.try_borrow().map_err(|_| Issue::Locked)
    }
    fn checked(&self) -> Result<usize, Issue> { Ok(self.inspect()?.entries.len()) }
    fn checked_empty(&self) -> Result<bool, Issue> { Ok(self.inspect()?.entries.is_empty()) }
    fn effectful_ctor(&self) -> Result<usize, Issue> {
        ({ println!("effect"); Ok })(self.inspect()?.entries.len())
    }
    fn noisy(&self) -> Result<Ref<'_, Bag<i32>>, Issue> {
        self.0.try_borrow().map_err(|_| { println!("effect"); Issue::Missing })
    }
    fn side_effect(&self) -> Result<usize, Issue> { Ok(self.noisy()?.entries.len()) }
}
struct Pair { a: Vec<i32>, b: Vec<i32> }
fn ambiguous(s: &Rc<RefCell<Pair>>) -> usize { s.borrow().a.len() }
struct Fake(Vec<i32>);
impl Fake { fn len(&self) -> usize { panic!("effect") } }
struct Mixed { first: Vec<i32>, other: Fake }
fn impostor(s: &Rc<RefCell<Mixed>>) -> usize { s.borrow().other.len() }
"""

ORACLE = r"""
fn main() {
    let shared = Rc::new(RefCell::new(Bag { entries: Vec::new() }));
    let alias = Handle(shared.clone());
    println!("namespace baport");
    for n in 0..16 {
        shared.borrow_mut().entries.resize(n, 4);
        let guard = shared.borrow();
        let len = guard.entries.len();
        println!("test \"length {n}\" {{");
        println!("    let snapshot: Option<u64> = .Some({len}u64)");
        println!("    assert count<i32>(snapshot) == {}u64", count(&shared));
        println!("    assert Handle_empty(snapshot) == {}", alias.empty());
        println!("    let value = Handle_checked(snapshot) catch {{ _ => 999u64 }}");
        println!("    assert value == {}u64", alias.checked().unwrap());
        println!("    let empty = Handle_checked_empty(snapshot) catch {{ _ => {{ assert false }} }}");
        println!("    assert empty == {}\n}}", alias.checked_empty().unwrap());
    }
    let _writer = shared.borrow_mut();
    assert_eq!(alias.checked(), Err(Issue::Locked));
    assert_eq!(alias.checked_empty(), Err(Issue::Locked));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| alias.empty())).is_err());
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CollectionReads(unittest.TestCase):
    def test_lengths_and_conflicts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "bag.rs"
            port = root / "out"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("count", "Handle_empty", "Handle_checked", "Handle_checked_empty"):
                self.assertIsNone(todos[name], name)
            for name in ("Handle_side_effect", "Handle_effectful_ctor", "ambiguous", "impostor",
                         "forward_counter", "forward_checked"):
                self.assertIsNotNone(todos[name], name)
            source.write_text(SOURCE + ORACLE)
            exe = root / ("oracle.exe" if sys.platform == "win32" else "oracle")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", source, "-o", exe], check=True)
            tests = subprocess.check_output([exe], text=True, stderr=subprocess.PIPE)
            fixture = port / "bag_test.blood"
            fixture.write_text(tests + """
test "conflict returns the mapped error" {
    let s: Option<u64> = .None
    let locked = try { Handle_checked(s)?; false } catch {
        BaError0 { value: .Locked } => true, _ => false
    }
    assert locked
}
""")
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
            fixture.write_text("""namespace baport
test "conflicting infallible read" {
    let s: Option<u64> = .None
    let ignored = Handle_empty(s)
}
""")
            trap = subprocess.run(["blood", "test", "--engine", "native"], cwd=port,
                                  text=True, capture_output=True)
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("blood trap:", trap.stdout + trap.stderr)
