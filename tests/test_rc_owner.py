"""Fresh and retained shared cursors cross a live Rust allocation boundary."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from native_ffi_host import run_host
from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};

type Shared<T> = Rc<RefCell<T>>;
pub struct Handle<T> { cell: Shared<T> }

pub fn share<I: IntoIterator>(seq: I) -> Handle<I::IntoIter> {
    Handle { cell: Rc::new(RefCell::new(seq.into_iter())) }
}
impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self { Self { cell: self.cell.clone() } }
}
impl<A, T: Iterator<Item = A>> Iterator for Handle<T> {
    type Item = A;
    fn next(&mut self) -> Option<Self::Item> { self.cell.borrow_mut().next() }
    fn size_hint(&self) -> (usize, Option<usize>) { (0, self.cell.borrow().size_hint().1) }
}
impl<T: Iterator> IntoIterator for &Handle<T> {
    type Item = T::Item;
    type IntoIter = Handle<T>;
    fn into_iter(self) -> Handle<T> { self.clone() }
}
"""

REJECTED = """
struct Alternative;
impl Alternative {
    fn new<T>(_: RefCell<T>) -> Shared<T> { panic!() }
}
fn fake<I: IntoIterator>(arg: I) -> Handle<I::IntoIter> {
    Handle { cell: Alternative::new(RefCell::new(arg.into_iter())) }
}
fn effects<I: IntoIterator>(arg: I) -> Handle<I::IntoIter> {
    Handle { cell: Rc::new(RefCell::new({ println!("effect"); arg }.into_iter())) }
}
fn borrowed<'a, T: Iterator + 'a, I: IntoIterator<IntoIter = &'a mut T>>(arg: I) -> Handle<&'a mut T> {
    Handle { cell: Rc::new(RefCell::new(arg.into_iter())) }
}
struct Finalized<T> { cell: Shared<T> }
impl<T> Drop for Finalized<T> { fn drop(&mut self) { println!("drop"); } }
fn dropped<I: IntoIterator>(arg: I) -> Finalized<I::IntoIter> {
    Finalized { cell: Rc::new(RefCell::new(arg.into_iter())) }
}
struct Distinct<T> { cell: Shared<T> }
impl<T: Clone> Clone for Distinct<T> {
    fn clone(&self) -> Self { Self { cell: Rc::new(RefCell::new(self.cell.borrow().clone())) } }
}
fn detached<T: Clone>(x: &Distinct<T>) -> Distinct<T> { x.clone() }
struct Checked<T> { cell: Shared<T> }
impl<T> Clone for Checked<T> {
    fn clone(&self) -> Self {
        let _writer = self.cell.borrow_mut();
        Self { cell: self.cell.clone() }
    }
}
fn checked<T>(x: &Checked<T>) -> Checked<T> { x.clone() }
struct Pretend<T> { cell: Shared<T> }
impl<T> Pretend<T> {
    fn clone(&self) -> Self { panic!() }
}
fn inherent<T>(x: &Pretend<T>) -> Pretend<T> { x.clone() }
fn shadow<BaOwnedRcCell>(x: &Handle<BaOwnedRcCell>) -> Handle<BaOwnedRcCell> { x.clone() }
"""

BRIDGE = """
namespace baport

struct Seed { n: u64 }
struct Counter { left: u64 }
impl BaTrait_std_iter_IntoIterator<u64, Counter> for Seed {
    fn into_iter(move arg0: Self) -> Counter { Counter { left: arg0.n + 3u64 } }
}
impl BaTrait_std_iter_Iterator<u64> for Counter {
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.left == 0u64 { return .None }
        arg0.left = arg0.left - 1u64
        .Some(arg0.left)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) { (arg0.left, .Some(arg0.left)) }
}

extern service Host {
    fn retain_slot(token: u64) = "retain_slot"
    fn install(left: u64) -> u64 = "install"
}
layer Owners: BaRcOwners needs { Host } {
    fn retain(token: u64) { Host.retain_slot(token) }
}
@export("fresh")
pub fn fresh(n: u64) -> u64 {
    let init_result = share<u64, Counter, Seed>(move Seed { n: n })
    let BaFreshRcCell { value: cursor } = move init_result
    provide { Host } { Host.install(cursor.left) }
}
@export("alias")
pub fn alias(token: u64, mode: i32) -> u64 {
    provide { Host } {
        provide { Owners } {
            let input = BaOwnedRcCell { token: token }
            let copy = if mode == 0 { Handle_T__clone<Counter>(input) }
                       else { _Handle_T__into_iter<Counter>(input) }
            let BaOwnedRcCell { token: original } = move input
            let BaOwnedRcCell { token: out } = move copy
            assert original == token
            out
        }
    }
}
@export("poll_slot")
pub fn poll_slot(left: u64) -> u64 {
    let loan: Option<Counter> = .Some(Counter { left: left })
    let hint = Handle_T__size_hint<u64, Counter>(loan)
    assert hint.0 == 0u64 && hint.1.unwrap_or(999u64) == left
    let item = Handle_T__next<u64, Counter>(mut loan)
    match move loan {
        .Some(cursor) => cursor.left * 1000u64 + item.unwrap_or(999u64),
        .None => { assert false },
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RcOwner(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        source = self.root / "shared.rs"
        source.write_text(code)
        self.port = self.root / "port"
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f for f in report["functions"] + report["derived"]}

    def test_retained_identity_and_loans(self):
        rows = self.translate(SOURCE)
        for name in ("share", "Handle_T__clone", "_Handle_T__into_iter",
                     "Handle_T__next", "Handle_T__size_hint"):
            self.assertIsNone(rows[name]["todo"], name)
        for name in ("Handle_T__clone", "_Handle_T__into_iter"):
            self.assertEqual(rows[name]["needs"], ["BaRcOwners"])
        package = self.port / "package.blood"
        package.write_text(package.read_text().replace(
            "\n}", '\n    ffi: Ffi { symbols: ["fresh", "alias", "poll_slot", "retain_slot", "install"] }\n}'))
        (self.port / "bridge.blood").write_text(BRIDGE)
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + Path(__file__).with_name("rc_owner_host.rs").read_text())
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        run_host(self.port, self.root, "rc_owner", oracle,
                 ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-L", self.root, "-o", binary],
                 binary, self.root / "ffi.db")

    def test_reject_effects_drop_and_custom_clone(self):
        rows = self.translate(SOURCE + REJECTED)
        for name in ("fake", "effects", "borrowed", "dropped", "Distinct_T__clone", "detached",
                     "Checked_T__clone", "checked", "inherent", "shadow"):
            self.assertTrue(rows[name]["todo"], name)

    def test_derived_debug_observes_the_live_loan(self):
        source = """
#![allow(dead_code)]
use std::{cell::RefCell,rc::Rc};
#[derive(Debug)]
struct View<T> { cursor: Rc<RefCell<T>> }
struct Custom<T> { cursor: Rc<RefCell<T>> }
impl<T: std::fmt::Debug> std::fmt::Debug for Custom<T> {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        let _guard = self.cursor.borrow_mut();
        out.debug_struct("Custom").field("cursor", &self.cursor).finish()
    }
}
"""
        rows = self.translate(source)
        self.assertIsNone(rows["View_T__fmt_debug"]["todo"])
        self.assertTrue(rows["Custom_T__fmt_debug"]["todo"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    let v = View { cursor: Rc::new(RefCell::new(42u64)) };
    println!("namespace baport\ntest \"shared Debug\" {{");
    let _read = v.cursor.borrow();
    println!("    assert View_T__fmt_debug<u64>(.Some(42u64)) == {:?}", format!("{v:?}"));
    drop(_read);
    let _write = v.cursor.borrow_mut();
    println!("    assert View_T__fmt_debug<u64>(.None) == {:?}", format!("{v:?}"));
    println!("}}");
}
""")
        exe = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", exe], check=True)
        (self.port / "view_test.blood").write_bytes(subprocess.check_output([exe]))
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "view.db"],
                       cwd=self.port, check=True)
