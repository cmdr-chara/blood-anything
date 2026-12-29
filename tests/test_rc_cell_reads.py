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
struct Reading<T> { tag: T, enabled: bool, weight: f32 }
type Sensor<T> = Rc<RefCell<Reading<T>>>;
struct Switch(Sensor<u32>);

fn read<T: Copy>(state: &Shared<T>) -> T { state.borrow().value }
fn clone_value(s: &Shared<String>) -> String { s.borrow().value.clone() }
fn first(pair: &Rc<RefCell<Pair>>) -> i32 { pair.borrow().x }
impl Handle {
    fn get(&self) -> u32 { self.0.borrow().value }
}
impl Switch {
    fn disabled(&self) -> bool { !self.0.borrow().enabled }
}
fn remaining<T: Copy>(s: &Sensor<T>) -> f32 { 50.0f32 - s.borrow().weight }
fn negative<T: Copy>(s: &Sensor<T>) -> bool { s.borrow().weight < 0.0 }
fn saturate<T: Copy>(s: &Sensor<T>) -> i32 { s.borrow().weight as i32 }
fn at_limit(s: &Shared<u32>) -> bool { 4_294_967_295u32 == s.borrow().value }
fn high_bit(s: &Shared<u32>) -> bool { (s.borrow().value as u8) >= 128 }
fn flipped(s: &Shared<u32>) -> u32 { !s.borrow().value }
fn zero(s: &Shared<u32>) -> bool { 0 == s.borrow().value }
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
        println!("    assert high_bit(s) == {}", high_bit(&state));
        println!("    assert flipped(s) == {}u32", flipped(&state));
        println!("    assert zero(s) == {}", zero(&state));
        println!("    assert at_limit(s) == {}", at_limit(&state));
        println!("    let p: Option<Pair> = .Some(Pair {{ x: {}, y: 99 }})", n as i32);
        println!("    assert first(p) == {}\n}}", first(&pair));
        assert_eq!(guard.value, n);
        assert_eq!(Rc::strong_count(&state), 2);
    }
    let sensor = Rc::new(RefCell::new(Reading { tag: 7u32, enabled: false, weight: 0.0 }));
    let switch = Switch(sensor.clone());
    for (i, weight) in [-0.0, 50.0, 50.25, -3.5, 2147483648.0, -2147483648.0,
                        f32::NEG_INFINITY, f32::INFINITY, f32::NAN].into_iter().enumerate() {
        let enabled = i % 2 == 0;
        *sensor.borrow_mut() = Reading { tag: 7, enabled, weight };
        let guard = sensor.try_borrow().unwrap();
        println!("test \"expression {i}\" {{");
        println!("    let s: Option<Reading<u32>> = .Some(Reading<u32> {{ tag: 7u32, enabled: {enabled}, weight: f32.from_bits({}u32) }})", guard.weight.to_bits());
        println!("    assert Switch_disabled(s) == {}", switch.disabled());
        println!("    assert negative<u32>(s) == {}", negative::<u32>(&sensor));
        println!("    assert saturate<u32>(s) == {}i32", saturate::<u32>(&sensor));
        let value = remaining::<u32>(&sensor);
        if value.is_nan() {
            println!("    let result = remaining<u32>(s)");
            println!("    assert result != result");
        } else {
            println!("    assert remaining<u32>(s).to_bits() == {}u32", value.to_bits());
        }
        println!("}}");
    }
    let text = Rc::new(RefCell::new(State {
        value: String::new(), ticket: Ticket(Rc::new(Cell::new(0)))
    }));
    let text_alias = text.clone();
    for (i, value) in ["", "水é", "updated"].into_iter().enumerate() {
        text_alias.borrow_mut().value = value.into();
        let copy = clone_value(&text);
        text_alias.borrow_mut().value.push('!');
        assert_eq!(copy, value);
        println!("test \"independent string {i}\" {{");
        println!("    let s: Option<StateView<str>> = .Some(StateView<str> {{ value: {value:?} }})");
        println!("    let copy = clone_value(s)");
        println!("    assert copy == {copy:?} && clone_value(s) == {copy:?}\n}}");
    }
    let writer = alias.0.borrow_mut();
    assert!(state.try_borrow().is_err());
    std::panic::set_hook(Box::new(|_| {}));
    let text_writer = text_alias.borrow_mut();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| clone_value(&text))).is_err());
    drop(text_writer);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&state))).is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| alias.get())).is_err());
    let sensor_writer = sensor.borrow_mut();
    assert!(sensor.try_borrow().is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| switch.disabled())).is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| remaining::<u32>(&sensor))).is_err());
    drop(sensor_writer);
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
        subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / "check.db"],
            cwd=self.port, check=True, stdout=subprocess.DEVNULL,
        )
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_shared_reads_and_borrow_conflict(self):
        todos = self.translate(SOURCE)
        for name in ("read", "clone_value", "first", "Handle_get", "Switch_disabled", "remaining",
                     "negative", "saturate", "at_limit", "high_bit", "flipped", "zero"):
            self.assertIsNone(todos[name], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = subprocess.check_output([binary], text=True)
        path = self.port / "read_test.blood"
        path.write_text(tests)
        native = ["blood", "test", "--engine", "native", "--db"]
        subprocess.run([*native, self.root / "reads.db"], cwd=self.port, check=True)
        path.write_text("""namespace baport
test "clone conflict" {
    let s: Option<StateView<str>> = .None
    let ignored = clone_value(s)
}
test "direct conflict" {
    let s: Option<StateView<u32>> = .None
    let ignored = read<u32>(s)
}
test "wrapper conflict" {
    let s: Option<StateView<u32>> = .None
    let ignored = Handle_get(s)
}
test "negated conflict" {
    let s: Option<Reading<u32>> = .None
    let ignored = Switch_disabled(s)
}
test "right operand conflict" {
    let s: Option<Reading<u32>> = .None
    let ignored = remaining<u32>(s)
}
""")
        result = subprocess.run(
            [*native, self.root / "conflict.db"], cwd=self.port, capture_output=True, text=True
        )
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=0 failed=5", output, output)
        self.assertIn("assertion_failed", output, output)

    def test_local_guard_and_alias_writeback(self):
        source = """
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
struct State { ready: bool, prior: bool, value: i32, hidden: Rc<u8> }
type Shared = Rc<RefCell<State>>;
struct Control<T> { state: Shared, marker: T }
impl<T> Control<T> {
    fn update(&self, value: i32, ready: bool) {
        let mut row = self.state.borrow_mut();
        let old = row.ready;
        row.ready = ready;
        if old && !ready {
            row.prior = true;
        }
        row.value = value;
    }
}
fn read(s: &Shared) -> bool {
    let row = s.borrow();
    row.prior || row.ready
}
fn mark(s: &Shared) { s.borrow_mut().ready = true; }
fn caller(s: &Control<u8>) { s.update(9, true); }
"""
        todos = self.translate(source)
        for name in ("Control_T__update", "read", "mark"):
            self.assertIsNone(todos[name], name)
        # A call inside Blood has no host guard to supply.
        self.assertIn("unrepresented borrowed call argument", todos["caller"])
        oracle = self.root / "loan.rs"
        oracle.write_text(source + r"""
fn main() {
    let hidden = Rc::new(7);
    let s = Rc::new(RefCell::new(State {
        ready: false, prior: false, value: 5, hidden: hidden.clone()
    }));
    let alias = Control { state: s.clone(), marker: 0u8 };
    println!("namespace baport\ntest \"one live allocation\" {{");
    println!("    let s: Option<StateView> = .Some(StateView {{ ready: false, prior: false, value: 5 }})");
    println!("    let concrete = s.clone()");
    for (value, ready) in [(4, false), (-7, true), (11, false), (0, true)] {
        alias.update(value, ready);
        let guard = s.try_borrow().unwrap();
        assert!(Rc::ptr_eq(&hidden, &guard.hidden));
        assert!(Rc::ptr_eq(&s, &alias.state));
        println!("    Control_T__update<u8>(mut s, {value}, {ready})");
        println!("    Control_T__update__u8(mut concrete, {value}, {ready})");
        for slot in ["s", "concrete"] {
            println!("    assert match {slot} {{ .Some(t) => t.value == {} && t.ready == {} && t.prior == {}, .None => false }}",
                     guard.value, guard.ready, guard.prior);
        }
        println!("    assert read(s) == {}", read(&s));
    }
    mark(&s);
    println!("    mark(mut s)\n    assert read(s) == {}\n}}", read(&s));
    std::panic::set_hook(Box::new(|_| {}));
    let reader = alias.state.borrow();
    assert!(s.try_borrow_mut().is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| alias.update(9, false))).is_err());
    assert_eq!(reader.value, 0);
    drop(reader);
    let writer = s.borrow_mut();
    assert!(alias.state.try_borrow().is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&alias.state))).is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mark(&s))).is_err());
    drop(writer);
    assert_eq!(Rc::strong_count(&s), 2);
}
""")
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        path = self.port / "loan_test.blood"
        path.write_text(subprocess.check_output([binary], text=True))
        native = ["blood", "test", "--engine", "native", "--db"]
        subprocess.run([*native, self.root / "loan.db"], cwd=self.port, check=True)
        path.write_text("""namespace baport
test "reader blocks update" {
    let s: Option<StateView> = .None
    Control_T__update<u8>(mut s, 9, false)
}
test "writer blocks read" {
    let s: Option<StateView> = .None
    let ignored = read(s)
}
test "writer blocks write" {
    let s: Option<StateView> = .None
    mark(mut s)
}
""")
        result = subprocess.run([*native, self.root / "conflicts.db"], cwd=self.port,
                                capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=0 failed=3", output, output)
        self.assertIn("assertion_failed", output, output)

    def test_reject_unproven_local_guards(self):
        todos = self.translate("""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
struct State { ready: bool, name: String }
type Slot = Rc<RefCell<State>>;
fn observe(_: bool) -> bool { panic!("side effect") }
fn before(s: &Slot) { s.borrow_mut().ready = observe(true); }
fn after(s: &Slot) { let mut g = s.borrow_mut(); g.ready = false; observe(true); }
fn early(s: &Slot) { let mut g = s.borrow_mut(); if g.ready { return; } g.ready = true; }
fn reenter(s: &Slot) { let mut g = s.borrow_mut(); g.ready = s.borrow().ready; }
fn leak(s: &Slot) { let mut g = s.borrow_mut(); g.ready = true; std::mem::forget(g); }
fn retry(s: &Slot) { let mut g = s.try_borrow_mut().unwrap(); g.ready = true; }
fn other(s: &Slot, t: &Slot) { let mut g = s.borrow_mut(); g.ready = t.borrow().ready; }
fn twice(s: &Slot) { s.borrow_mut().ready = true; s.borrow_mut().ready = false; }
struct Two { a: Slot, b: Slot }
fn ambiguous(s: &Two) { s.a.borrow_mut().ready = true; }
struct Indirect(State);
impl std::ops::Deref for Indirect {
    type Target = State;
    fn deref(&self) -> &State { panic!("custom") }
}
fn indirect(s: &Rc<RefCell<Indirect>>) -> bool { let g = s.borrow(); g.ready }
mod fake {
    use super::{Slot, State};
    trait Fake { fn borrow_mut(&self) -> State; }
    impl Fake for Slot { fn borrow_mut(&self) -> State { panic!("custom") } }
    fn impostor(s: &Slot) { s.borrow_mut().ready = true; }
}
struct Custom;
impl Clone for Custom { fn clone(&self) -> Self { panic!("clone") } }
struct Data { val: Option<Custom> }
struct Owner { inner: Rc<RefCell<Data>>, n: i32 }
fn custom_clone(s: &Owner) -> Option<Custom> { s.inner.borrow().val.clone() }
""")
        for name in ("before", "after", "early", "reenter", "leak", "retry", "other", "twice",
                     "indirect", "impostor", "custom_clone"):
            self.assertTrue(todos[name], name)

        self.assertIsNone(todos["ambiguous"])
        code = (self.port / "port.blood").read_text()
        self.assertIn("// Two::a. Hold value across borrow_mut", code)
        self.assertIn("// Assign to State::ready under the guard", code)

    def test_reject_overflowing_snapshot_literals(self):
        todos = self.translate(SOURCE + """
#[allow(overflowing_literals, unused_comparisons)]
mod overflow {
    use super::*;
    pub fn unsigned(s: &Shared<u64>) -> bool { s.borrow().value == 18446744073709551616u64 }
    pub fn signed(s: &Shared<i8>) -> bool { 128i8 == s.borrow().value }
    pub fn single(s: &Shared<f32>) -> bool { s.borrow().value == 3.4028236e38f32 }
    pub fn double(s: &Shared<f64>) -> f64 { 1e309f64 - s.borrow().value }
}
""")
        for name in ("unsigned", "signed", "single", "double"):
            self.assertTrue(todos[name], name)

    def test_reject_unchecked_access(self):
        todos = self.translate(SOURCE + """
fn take(s: Shared<u32>) -> u32 { s.borrow().value }
fn exclusive(s: &mut Shared<u32>) -> u32 { s.borrow().value }
fn write(s: &Shared<u32>) -> u32 { s.borrow_mut().value }
fn escape(s: &Shared<u32>) -> std::cell::Ref<'_, State<u32>> { s.borrow() }
struct Custom(String);
impl Clone for Custom {
    fn clone(&self) -> Self { panic!("observable") }
}
fn clone_custom(s: &Shared<Custom>) -> Custom { s.borrow().value.clone() }
fn clone_generic<T: Clone>(s: &Shared<T>) -> T { s.borrow().value.clone() }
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
fn custom_receiver(s: &Proxy) -> bool { s.0.borrow().value != 0 }
fn custom_payload(s: &Rc<RefCell<Proxy>>) -> bool { s.borrow().0.borrow().value != 0 }
struct Indirect(Reading<u32>);
impl std::ops::Deref for Indirect {
    type Target = Reading<u32>;
    fn deref(&self) -> &Self::Target { panic!("effect") }
}
fn implicit(s: &Rc<RefCell<Indirect>>) -> bool { !s.borrow().enabled }
#[derive(Clone, Copy)]
struct Flag(bool);
impl std::ops::Not for Flag {
    type Output = bool;
    fn not(self) -> bool { panic!("effect") }
}
fn overloaded(s: &Shared<Flag>) -> bool { !s.borrow().value }
fn changed(s: &Sensor<u32>) -> bool { !s.borrow_mut().enabled }
fn skipped(s: &Sensor<u32>) -> bool { false && s.borrow().enabled }
fn before(s: &Sensor<u32>) -> f32 { ({ s.borrow_mut().weight = 0.0; 50.0 }) - s.borrow().weight }
fn after(s: &Sensor<u32>) -> bool { s.borrow().weight == { s.borrow_mut().weight = 0.0; 1.0 } }
fn twice(s: &Sensor<u32>) -> bool { s.borrow().weight == s.borrow().weight }
fn ambiguous(s: &TwoCells) -> bool { s.left.borrow().value > 0 }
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
        for name in ("take", "exclusive", "write", "escape", "clone_custom", "clone_generic", "reference",
                     "duplicate", "alias", "effect", "indirect",
                     "custom_deref", "custom_receiver", "custom_payload", "implicit", "overloaded",
                     "changed", "skipped", "before", "after", "twice", "ambiguous", "custom"):
            self.assertTrue(todos[name], name)
        self.assertIsNone(todos["other"])
        self.assertIn("Fake_borrow(s).x", (self.port / "port.blood").read_text())
        report = json.loads((self.port / "translation.json").read_text())
        services = {f["name"]: f["needs"] for f in report["functions"]}
        for name in ("left", "right"):
            self.assertIsNone(todos[name])
            service, = services[name]
            self.assertIn(f"// TwoCells::{name}.", (self.port / "port.blood").read_text())
            self.assertTrue(service.startswith("BaSharedRead"))
        self.assertNotEqual(services["left"], services["right"])
