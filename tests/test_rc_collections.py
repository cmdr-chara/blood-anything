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

struct Slots {
    tag: u32,
    items: RefCell<Vec<Rc<i32>>>,
    current: RefCell<Option<Rc<i32>>>,
}
impl Slots {
    fn len(&self) -> usize { self.items.borrow().len() }
    fn empty(&self) -> bool { self.len() == 0 }
    fn absent(&self) -> bool { self.current.borrow().is_none() }
    fn has(&self) -> bool { self.current.borrow().is_some() }
    fn get(&self) -> Option<Rc<i32>> { self.current.borrow().clone() }
    fn altered(&self) -> usize { self.items.borrow_mut().len() }
}
struct Retired { values: Vec<Rc<i32>> }
impl Retired {
    fn count(&self) -> usize { self.values.len() }
    fn empty(&self) -> bool { self.values.is_empty() }
}
struct State { number: i32, hidden: Rc<i32> }
struct Group<T> {
    tag: T,
    left: Rc<RefCell<State>>,
    right: RefCell<State>,
    proxy: Proxy,
}
struct Proxy(RefCell<State>);
impl std::ops::Deref for Proxy {
    type Target = RefCell<State>;
    fn deref(&self) -> &Self::Target { panic!("effect") }
}
impl<T> Group<T> {
    fn left(&self) -> i32 { self.left.borrow().number }
    fn right(&self) -> i32 { self.right.borrow().number }
    fn proxy(&self) -> i32 { self.proxy.borrow().number }
    fn effect(&self) -> i32 { println!("effect"); self.left.borrow().number }
    fn hidden(&self) -> Rc<i32> { self.left.borrow().hidden.clone() }
}
"""

ORACLE = r"""
fn main() {
    let shared = Rc::new(RefCell::new(Bag { entries: Vec::new() }));
    let alias = Handle(shared.clone());
    println!("namespace baport");
    let slots = Slots { tag: 1, items: RefCell::default(), current: RefCell::default() };
    let state = |number| RefCell::new(State { number, hidden: Rc::new(1) });
    let group = Group { tag: 0, left: Rc::new(state(7)), right: state(29), proxy: Proxy(state(51)) };
    println!("test \"separate shared and inline state\" {{");
    println!("    let group = GroupView<i32> {{ tag: 0, proxy: ProxyView {{ field0: .None }}, left: .Some(StateView {{ number: 7 }}), right: .Some(StateView {{ number: 29 }}) }}");
    println!("    assert Group_T__left<i32>(group) == {}", group.left());
    println!("    assert Group_T__right<i32>(group) == {}\n}}", group.right());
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

        let retired = Retired { values: vec![Rc::new(7); n] };
        println!("test \"independent fields {n}\" {{");
        println!("    let retired = RetiredView {{ values: {n}u64 }}");
        println!("    assert Retired_count(retired) == {}u64", retired.count());
        println!("    assert Retired_empty(retired) == {}", retired.empty());
        let mut items = slots.items.borrow_mut();
        items.clone_from(&retired.values);
        *slots.current.borrow_mut() = items.first().cloned();
        let present = slots.current.try_borrow().unwrap().is_some();
        println!("    let a = SlotsView {{ tag: 1u32, items: .None, current: .Some({present}) }}");
        println!("    assert Slots_has(a) == {}", slots.has());
        println!("    assert Slots_absent(a) == {}", slots.absent());
        drop(items);
        let _changing = slots.current.borrow_mut();
        println!("    let b = SlotsView {{ tag: 1u32, items: .Some({n}u64), current: .None }}");
        println!("    assert Slots_len(b) == {}u64", slots.len());
        println!("    assert Slots_empty(b) == {}\n}}", slots.empty());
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
                         "forward_counter", "forward_checked", "Slots_altered",
                         "Group_T__proxy", "Group_T__effect", "Group_T__hidden"):
                self.assertIsNotNone(todos[name], name)
            self.assertIsNone(todos["Slots_get"])
            self.assertIn("-> Option<BaSharedOwner", (port / "port.blood").read_text())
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
