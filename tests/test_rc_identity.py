import json
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};

type Slot<T> = Rc<RefCell<T>>;
struct Handle(Slot<u32>);
struct Named<T> { owner: Slot<T> }

impl Handle {
    fn same(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    fn label(&self) -> &'static str { "slot" }
}

fn direct<T>(a: &Slot<T>, b: &Slot<T>) -> bool { Rc::ptr_eq(a, b) }
fn differs<T>(a: &Named<T>, b: &Slot<T>) -> bool { !Rc::ptr_eq(&(*a).owner, &*b) }
fn either(a: &Slot<u32>, b: &Handle, c: &Handle) -> bool {
    Rc::ptr_eq(a, &b.0) || Rc::ptr_eq(a, &c.0)
}
fn forwarded<T>(a: &Slot<T>, b: &Slot<T>) -> bool { !direct(&*b, a) }
impl<T> Named<T> {
    fn different(&self, b: &Self) -> bool { forwarded(&self.owner, &b.owner) }
}
fn chain<T>(a: &Named<T>, b: &Named<T>) -> bool { a.different(b) }
fn route(a: &Handle, b: &Handle, c: &Handle) -> bool {
    a.same(b) && !Handle::same(&*a, c) && either(&b.0, c, a)
}
fn counted(count: &mut u32, a: &Slot<u32>, b: &Slot<u32>) -> bool {
    *count += 1;
    direct(a, b)
}
fn short(a: &Handle, b: &Handle, count: &mut u32) -> bool {
    a.same(b) && counted(count, &b.0, &a.0)
}
"""

ORACLE = r'''
fn compare(stage: &str, a: &Handle, alias: &Handle, other: &Handle) {
    println!("test \"identity {stage}\" {{");
    // Both handles to the same live allocation receive token 7. The other
    // allocation has identical contents and an independent token.
    println!("    let a = BaOpaqueRcIdentity {{ token: 7 }}");
    println!("    let alias = BaOpaqueRcIdentity {{ token: 7 }}");
    println!("    let other = BaOpaqueRcIdentity {{ token: {} }}", u64::MAX);
    let named = Named { owner: a.0.clone() };
    for (name, b) in [("a", a), ("alias", alias), ("other", other)] {
        let second = Named { owner: b.0.clone() };
        println!("    assert forwarded<u32>(a, {name}) == {}", forwarded(&a.0, &b.0));
        println!("    assert chain<u32>(a, {name}) == {}", chain(&named, &second));
        println!("    assert route(a, {name}, other) == {}", route(a, b, other));
        let mut count = 0;
        println!("    let hits_{name}: u32 = 0");
        println!("    assert short(a, {name}, mut hits_{name}) == {}", short(a, b, &mut count));
        println!("    assert hits_{name} == {count}");
        println!("    assert direct<u32>(a, {name}) == {}", direct(&a.0, &b.0));
        println!("    assert Handle_same(a, {name}) == {}", a.same(b));
        println!("    assert Handle_label({name}) == {:?}", b.label());
        println!("    assert differs<u32>(a, {name}) == {}", differs(&named, &b.0));
        println!("    assert either(a, other, {name}) == {}", either(&a.0, other, b));
    }
    println!("}}");
}

fn main() {
    let a = Handle(Rc::new(RefCell::new(12)));
    let alias = Handle(a.0.clone());
    let other = Handle(Rc::new(RefCell::new(12)));
    let weak = Rc::downgrade(&a.0);
    println!("namespace baport");
    compare("free", &a, &alias, &other);
    {
        let _read = a.0.borrow();
        assert!(alias.0.try_borrow_mut().is_err());
        compare("read", &a, &alias, &other);
    }
    {
        let _write = alias.0.borrow_mut();
        assert!(a.0.try_borrow().is_err());
        compare("write", &a, &alias, &other);
    }
    assert!(a.0.try_borrow_mut().is_ok());
    assert_eq!(Rc::strong_count(&a.0), 2);
    assert_eq!(Rc::weak_count(&a.0), 1);
    drop(a);
    assert!(weak.upgrade().is_some());
    drop(alias);
    assert!(weak.upgrade().is_none());
}
'''

ADDRESS = """
fn address(a: &Handle) -> usize { Rc::as_ptr(&a.0) as usize }
fn address_of<T>(a: &Slot<T>) -> usize { Rc::as_ptr(a) as *const () as usize }
fn wide(a: &Slot<[u8]>) -> usize { Rc::as_ptr(a) as *const () as usize }
fn proxy(a: &Handle) -> usize { address_of(&a.0) }
fn further(a: &Handle) -> usize { proxy(a) }
fn checked(a: &Handle, b: &Handle) -> Result<usize, u8> {
    if Rc::ptr_eq(&a.0, &b.0) { return Err(42); }
    Ok(further(a))
}
fn require_distinct(a: &Handle, b: &Handle) -> usize {
    assert!(!Rc::ptr_eq(&a.0, &b.0));
    address(a)
}
"""

ADDRESS_BRIDGE = r"""
namespace baport
extern service Host { fn lookup(token: u64) -> u64 = "lookup" }
layer Address: BaRcAddress needs { Host } {
    fn expose(token: u64) -> u64 { Host.lookup(token) }
}
@export("resolve")
pub fn resolve(first: u64, second: u64, mode: i32) -> u64 {
    let a = BaOpaqueRcIdentity { token: first }
    let b = BaOpaqueRcIdentity { token: second }
    provide { Host } {
        provide { Address } {
            if mode == 0 { return address(a) }
            if mode == 1 { return address_of<u32>(a) }
            if mode == 2 { return address_of__u32(a) }
            if mode == 3 { return further(a) }
            if mode == 4 { return wide(a) }
            if mode == 5 { return checked(a, b) catch { e => e.value.to_u64() } }
            require_distinct(a, b)
        }
    }
}
"""

PROJECTED = """
struct Pair {
    left: Slot<u32>,
    right: Slot<u32>,
    key: usize,
}
struct Rows { entries: Vec<Pair>, owners: Vec<Slot<u32>> }
fn crossed(a: &Pair, b: &Pair) -> bool { Rc::ptr_eq(&a.left, &b.right) }
fn selected(a: &Pair, b: &Pair) -> bool {
    Rc::ptr_eq(&a.right, &b.right) && a.key == b.key
}
fn expose(a: &Pair) -> usize { Rc::as_ptr(&a.left) as usize }
fn find<T: Copy>(rows: &Rows, target: &Slot<u32>, _tag: T) -> Option<usize> {
    rows.entries.iter().position(|entry| Rc::ptr_eq(&entry.right, target))
}
fn first_lookup(rows: &Rows, target: &Slot<u32>) -> Option<usize> { find(rows, target, 1u8) }
fn second_lookup(rows: &Rows, target: &Slot<u32>) -> Option<usize> { first_lookup(rows, target) }
fn contains(rows: &Rows, target: &Slot<u32>) -> bool {
    rows.owners.iter().any(|item| Rc::ptr_eq(item, target))
}
fn bad_predicate(rows: &Rows, target: &Slot<u32>) -> bool {
    rows.owners.iter().any(|item| { *item.borrow_mut() += 1; Rc::ptr_eq(item, target) })
}
fn bad_capture(rows: &Rows, target: &Slot<u32>, n: usize) -> bool {
    rows.entries.iter().any(|item| Rc::ptr_eq(&item.left, target) && item.key == n)
}
fn wrong_base(rows: &Rows, _target: &Slot<u32>) -> bool {
    rows.entries.iter().any(|entry| Rc::ptr_eq(&entry.left, &entry.right))
}
struct Via(Pair);
impl std::ops::Deref for Via {
    type Target = Pair;
    fn deref(&self) -> &Pair { panic!() }
}
fn through_deref(a: &Via, b: &Pair) -> bool { Rc::ptr_eq(&a.left, &b.left) }
fn through_effect(a: &Pair, b: &Pair) -> bool {
    Rc::ptr_eq(&a.left, &{ *b.right.borrow_mut() += 1; b }.right)
}
fn indirect_pair(a: &Pair, b: &Pair) -> bool { crossed(b, a) }
struct Fake;
impl Fake {
    fn ptr_eq(_: &Slot<u32>, _: &Slot<u32>) -> bool { panic!() }
}
fn fake_pair(a: &Pair, b: &Pair) -> bool { Fake::ptr_eq(&a.left, &b.right) }
"""

PROJECTION_BRIDGE = r"""
    let xs: [u64; 3] = [13, 7, 13]
    let rows = ENTRIES { tokens: xs }
    let needle = BaOpaqueRcIdentity { token: first }
    if mode == 7 { return find<u8>(rows, needle, 1u8).unwrap_or(99u64) }
    if mode == 8 { return find__u8(rows, needle, 1u8).unwrap_or(99u64) }
    if mode == 9 { return first_lookup(rows, needle).unwrap_or(99u64) }
    if mode == 10 { return second_lookup(rows, needle).unwrap_or(99u64) }
    if mode == 11 { return if contains(OWNERS { tokens: xs }, needle) { 1u64 } else { 0u64 } }
    let left = LEFT { token: first }
    if mode == 12 { return if crossed(left, RIGHT { token: second }) { 1u64 } else { 0u64 } }
    if mode == 13 || mode == 14 {
        let index: u64 = if mode == 13 { 3u64 } else { 5u64 }
        return if selected(KEYED { token: first, key: 3 }, KEYED { token: second, key: index }) { 1u64 } else { 0u64 }
    }
    if mode == 15 { provide { Host } { provide { Address } { return expose(left) } } }
    if mode == 16 {
        assert !crossed(left, RIGHT { token: second })
        return 0u64
    }
"""

REJECTED = """
fn raw(a: &Handle) -> *const RefCell<u32> { Rc::as_ptr(&a.0) }
fn truncated(a: &Handle) -> u8 { Rc::as_ptr(&a.0) as u8 }
fn prep(a: &Handle, n: &mut u8) -> usize { ({ *n += 1; Rc::as_ptr })(&a.0) as usize }
fn side(a: &Handle, n: &mut u8) -> usize { Rc::as_ptr({ *n += 1; &a.0 }) as usize }
fn clone_address(a: &Handle) -> usize { Rc::as_ptr(&a.0.clone()) as usize }
fn capture_address(a: &Handle, n: Option<u8>) -> Option<usize> {
    n.map(|_| Rc::as_ptr(&a.0) as usize)
}
fn false_address(a: &Handle) -> usize { Decoy::as_ptr(&a.0) as usize }
fn deref_address(a: &Redirect) -> usize { Rc::as_ptr(&a.owner) as usize }
impl Decoy { fn as_ptr(_: &Slot<u32>) -> *const () { panic!() } }
fn count(a: &Slot<u32>) -> usize { Rc::strong_count(a) }
fn clone_handle(a: &Slot<u32>) -> bool { Rc::ptr_eq(a, &Rc::clone(a)) }
fn read(a: &Handle) -> bool { Rc::ptr_eq(&a.0, &a.0) && *a.0.borrow() == 12 }
fn write(a: &Slot<u32>) { *a.borrow_mut() = 7; }
fn leak(a: &Handle) -> &Slot<u32> { &a.0 }
fn raw_slot(a: &Handle) -> *const Slot<u32> { leak(a) }
fn take(a: Handle, b: &Handle) -> bool { Rc::ptr_eq(&a.0, &b.0) }
fn mutable(a: &mut Slot<u32>) -> bool { Rc::ptr_eq(a, a) }
fn indirect(a: &Slot<u32>, n: &mut u32) -> bool {
    ({ *n += 1; Rc::ptr_eq })(a, a)
}
fn effect(a: &Slot<u32>, n: &mut u32) -> bool {
    Rc::ptr_eq({ *n += 1; a }, a)
}
struct Redirect(Slot<u32>);
impl std::ops::Deref for Redirect {
    type Target = Named<u32>;
    fn deref(&self) -> &Self::Target { panic!() }
}
fn implicit(a: &Redirect) -> bool { Rc::ptr_eq(&a.owner, &a.0) }
fn explicit(a: &Redirect) -> bool { Rc::ptr_eq(&(**a).owner, &a.0) }
struct Decoy;
impl std::ops::Deref for Decoy {
    type Target = Handle;
    fn deref(&self) -> &Handle { panic!() }
}
fn through_method(a: &Decoy) -> bool { a.same(a) }
fn through_call(a: &Decoy) -> bool { Handle::same(a, a) }
impl Decoy {
    fn ptr_eq(_: &Slot<u32>, _: &Slot<u32>) -> bool { false }
}
fn impostor(a: &Slot<u32>) -> bool { Decoy::ptr_eq(a, a) }
fn shadow<BaOpaqueRcIdentity>(x: &Slot<BaOpaqueRcIdentity>) -> bool { Rc::ptr_eq(x, x) }
struct Coerced(Slot<u32>);
impl std::ops::Deref for Coerced {
    type Target = Slot<u32>;
    fn deref(&self) -> &Self::Target { panic!() }
}
fn coerce(a: &Coerced) -> bool { Rc::ptr_eq(a, &a.0) }
fn captured(a: &Handle) -> bool {
    let read = || a.0.try_borrow().is_ok();
    Rc::ptr_eq(&a.0, &a.0) && read()
}
struct State { value: u32 }
fn snapshot(s: &Slot<State>) -> u32 { s.borrow().value }
fn to_snapshot(s: &Slot<State>) -> u32 { snapshot(s) }
fn mixed(s: &Slot<State>, other: &Slot<State>) -> bool {
    direct(s, other) && snapshot(s) > 0
}
fn bad_argument(s: &Slot<u32>) -> bool { direct(s, &s.clone()) }
fn bad_callee(a: &Handle) -> bool { read(a) }
fn effectful_arg(a: &Handle, n: &mut u32) -> bool {
    a.same({ *n += 1; a })
}
fn coercion(a: &Coerced) -> bool { direct(a, &a.0) }
fn redirected(a: &Redirect, b: &Named<u32>) -> bool { a.different(b) }
fn redirected_field(a: &Redirect) -> bool { direct(&a.owner, &a.0) }
impl AsRef<Slot<u32>> for Handle {
    fn as_ref(&self) -> &Slot<u32> { panic!() }
}
fn converted(a: &Handle) -> bool { direct(a.as_ref(), &a.0) }
fn computed(a: &Handle, n: &mut u32) -> bool { ({ *n += 1; Handle::same })(a, a) }
fn closure(a: &Handle, n: Option<u32>) -> Option<bool> { n.map(|_| a.same(a)) }
fn ignore<T>(_input: &T) -> bool { true }
fn erased(a: &Handle) -> bool { ignore(a) }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RcIdentity(unittest.TestCase):
    def translate(self, extra=""):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        source = self.root / "identity.rs"
        source.write_text(SOURCE + extra)
        self.port = self.root / "port"
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_expose_address(self):
        todos = self.translate(PROJECTED + ADDRESS)
        for name in ("address", "address_of", "wide", "proxy", "further", "checked", "require_distinct"):
            self.assertIsNone(todos[name], name)
        for name in ("crossed", "selected", "expose", "find", "first_lookup", "second_lookup", "contains"):
            self.assertIsNone(todos[name], (name, todos[name]))
        for name in ("bad_predicate", "bad_capture", "wrong_base", "through_deref",
                     "through_effect", "indirect_pair", "fake_pair"):
            self.assertTrue(todos[name], name)
        code = (self.port / "port.blood").read_text()
        self.assertIn("fn find__u8", code)
        left, right = re.search(r"fn crossed\(a: (\w+), b: (\w+)", code).groups()
        self.assertNotEqual(left, right)
        substitutions = {
            "LEFT": left,
            "RIGHT": right,
            "KEYED": re.search(r"fn selected\(a: (\w+)", code)[1],
            "ENTRIES": re.search(r"fn find__u8\(rows: (\w+)", code)[1],
            "OWNERS": re.search(r"fn contains\(rows: (\w+)", code)[1],
        }
        bridge = PROJECTION_BRIDGE
        for label, name in substitutions.items():
            bridge = bridge.replace(label, name)
        self.run_host(ADDRESS_BRIDGE.replace("    let a =", bridge + "    let a ="))

    def test_borrowed_identity(self):
        todos = self.translate()
        for name in (
            "Handle_same", "Handle_label", "direct", "differs", "either",
            "forwarded", "chain", "route", "short", "counted",
        ):
            self.assertIsNone(todos[name], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        (self.port / "identity_test.blood").write_bytes(subprocess.check_output([binary]))
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
                       cwd=self.port, check=True)

    def run_host(self, bridge):
        package = self.port / "package.blood"
        package.write_text(package.read_text().replace(
            "\n}", '\n    ffi: Ffi { symbols: ["lookup", "resolve"] }\n}'))
        (self.port / "bridge.blood").write_text(bridge)
        subprocess.run(["blood", "build", "baport", "--db", self.root / "ffi.db", "--release",
                        "--emit", "staticlib", "-o", self.root / "libaddress.a"],
                       cwd=self.port, check=True)
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ADDRESS + PROJECTED + Path(__file__).with_name("rc_address_host.rs").read_text())
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-L", self.root, "-o", binary], check=True)
        subprocess.run([binary], check=True)

    def test_reject_other_uses_and_effectful_projections(self):
        todos = self.translate(REJECTED)
        self.assertIsNone(todos["snapshot"])
        self.assertIsNone(todos["leak"])
        code = (self.port / "port.blood").read_text()
        self.assertRegex(code, r"fn leak\(a: BaSharedInput\w+\) -> BaRcFieldSlot\w+ needs")
        for name in (
            "raw", "truncated", "prep", "side", "clone_address", "false_address", "deref_address",
            "capture_address",
            "count", "clone_handle", "read", "write", "raw_slot", "take", "mutable",
            "indirect", "effect", "implicit", "explicit", "through_method", "through_call", "impostor",
            "shadow", "coerce", "captured",
            "to_snapshot", "mixed", "bad_argument", "bad_callee", "effectful_arg",
            "coercion", "redirected", "redirected_field", "converted", "computed", "closure", "erased",
        ):
            self.assertTrue(todos[name], name)
