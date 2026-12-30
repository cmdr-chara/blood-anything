import json
from pathlib import Path
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]


SOURCE = r'''
use std::cell::Cell;
const SALT: u32 = 3;
thread_local! {
    static MASK: u32 = const { 0x805a + SALT };
    static WORD: Cell<u32> = const { Cell::new(u32::MAX - SALT) };
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static DELTA: Cell<i32> = const { Cell::new(-321) };
    static NEG: i32 = const { -41 };
    static FLAG: bool = const { true };
    static DELIMITER: char = const { '界' };
}
pub fn read_word() -> u32 { WORD.get() }
pub fn read_again(x: u32) -> u32 { WORD.get().wrapping_add(x) }
pub fn enabled() -> bool { ENABLED.get() }
pub fn delta() -> i32 { DELTA.get() }
pub fn inner() -> u32 {
    thread_local! { static LOCAL: Cell<u32> = const { Cell::new(777) }; }
    LOCAL.get()
}
pub fn mask(x: u32) -> u32 { MASK.with(move |m| x ^ *m) }
pub fn signed(x:i32) -> i32 { NEG.with(|&n| n.wrapping_add(x)) }
pub fn choose(x:bool) -> bool {FLAG.with(|b| if *b { !x } else { x })}
pub fn delim(c:char) -> bool { DELIMITER.with(|sep| *sep == c) }
pub fn next(x:u32) -> u32 { MASK.with(|m| m.wrapping_add(x)) }
pub fn inside() -> u32 { thread_local!{static LOCAL: u32 = const { 123 };} LOCAL.with(|x| *x) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for (i, x) in [0u32, 1, 32768, 0x80000000, u32::MAX].into_iter().enumerate() {
        let (m, n) = std::thread::spawn(move || (mask(x), next(x))).join().unwrap();
        assert_eq!((m, n), (mask(x), next(x)));
        println!("test \"scalar key {i}\" {{");
        println!("    assert mask({x}u32) == {m}u32");
        println!("    assert next({x}u32) == {n}u32");
        println!("    assert signed({i}) == ({})", signed(i as i32));
        println!("    assert choose({}) == {}", i == 1, choose(i == 1));
        let word = std::thread::spawn(read_word).join().unwrap();
        assert_eq!(word, read_word());
        println!("    assert read_word() == {word}u32");
        println!("    assert read_again({x}u32) == {}u32", read_again(x));
        println!("    assert enabled() == {}", enabled());
        println!("    assert delta() == ({})", delta());
        println!("    assert inner() == {}", inner());
        println!("    assert inside() == {}", inside());
        for c in ['界', 'x'] {
            println!("    assert delim({}) == {}", c as u32, delim(c));
        }
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class ThreadLocal(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=5 failed=0 skipped=0 refused=0", result)

    def test_refcell_field_isolation(self):
        report = self.translate(r'''
use std::cell::RefCell;
#[derive(Default)]
pub struct State { x: i32, y: i32, name: String }
thread_local! {
    static A: RefCell<State> = RefCell::default();
    static B: RefCell<State> = RefCell::default();
}
pub fn read() -> i32 { A.with(|c| c.borrow().x) }
pub fn other() -> i32 { B.with(|c| c.borrow().x) }
pub fn sibling() -> i32 { A.with(|c| c.borrow().y) }
pub fn write(v: i32) { A.with(|c| c.borrow_mut().x = v) }
pub fn exclusive() -> i32 { A.with(|c| c.borrow_mut().x) }
pub fn effect(i: &mut i32) { A.with(|c| c.borrow_mut().x = { *i += 1; *i }) }
pub fn captured(d: &RefCell<State>) -> i32 { A.with(|_| d.borrow().x) }
pub fn owned(v: String) { A.with(|c| c.borrow_mut().name = v) }
''')
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertEqual(
            {name for name in blocked if not name.startswith("__rust_std_internal_init_fn")},
            {"effect", "captured", "owned"},
        )
        code = (self.port / "port.blood").read_text()
        services = dict(re.findall(r"fn (\w+)\(.*?needs \{ (BaThreadField\d+At\d+) \}", code))
        self.assertEqual(services["read"], services["write"])
        self.assertEqual(len({services[k] for k in ("read", "other", "sibling")}), 3)
        self.assertRegex(code, r"fn exclusive\(\).*needs \{ BaThreadExclusive\d+At0Read \}")

    def test_refcell_record_snapshot(self):
        report = self.translate(r'''
use std::cell::RefCell;
#[derive(Clone, Default)]
pub struct State { x: i32, button: Option<usize> }
#[derive(Default)]
pub struct Manual { x: i32 }
impl Clone for Manual {
    fn clone(&self) -> Self { Self { x: self.x + 1 } }
}
thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static MANUAL: RefCell<Manual> = RefCell::default();
}
pub fn read() -> State { STATE.with(|c| c.borrow().clone()) }
pub fn write(x: State) { STATE.with(|c| *c.borrow_mut() = x) }
pub fn button() -> Option<usize> { STATE.with(|c| c.borrow().button) }
pub fn manual() -> Manual { MANUAL.with(|c| c.borrow().clone()) }
pub fn exclusive() -> State { STATE.with(|c| c.borrow_mut().clone()) }
pub fn effect(n: &mut i32) {
    STATE.with(|c| *c.borrow_mut() = { *n += 1; State::default() })
}
''')
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertTrue({"manual", "exclusive", "effect"} <= blocked)
        self.assertTrue({"read", "write", "button"}.isdisjoint(blocked))
        code = (self.port / "port.blood").read_text()
        services = dict(re.findall(r"fn (\w+)\(.*?needs \{ (BaThreadRecord\d+) \}", code))
        self.assertEqual(services["read"], services["write"])

    def test_cell_record_service(self):
        source = r'''
use std::cell::{Cell, RefCell};
struct Record { counter: Cell<i64> }
struct Other { counter: RefCell<i64> }
thread_local! {
    static VALUE: Record = Record { counter: Cell::new(7) };
    static OTHER: Other = Other { counter: RefCell::new(4) };
}
impl Record {
    fn add(&self, n: i64) -> i64 {
        let old = self.counter.get();
        self.counter.set(old.wrapping_add(n));
        old
    }
    fn reenter(&self) -> i64 { bump(4) }
    fn view(&self) -> &Cell<i64> { &self.counter }
}
impl Other {
    fn add(&self, n: i64) -> i64 { self.counter.replace(n) }
}
pub fn bump(n: i64) -> i64 { VALUE.with(|r| r.add(n)) }
pub fn nested() -> i64 { VALUE.with(|r| r.reenter()) }
pub fn effect(x: &mut i64) -> i64 { VALUE.with(|r| r.add({ *x += 1; *x })) }
pub fn unsupported() -> i64 { OTHER.with(|r| r.add(2)) }
pub fn borrow() -> i64 { VALUE.with(|r| r.view().get()) }
'''
        report = self.translate(source)
        functions = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(functions["bump"])
        for name in ["nested", "effect", "unsupported", "borrow"]:
            self.assertIsNotNone(functions[name], name)
        code = (self.port / "port.blood").read_text()
        service = re.search(r"fn bump\(.*?needs \{ (BaThreadState\d+) \}", code)[1]
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for value in [5, -13, i64::MAX, 28, 0] {
        println!("        assert bump({value}) == ({})", bump(value));
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "record_test.blood").write_text(r'''
namespace baport
layer LocalRecord: StateService {
    let state: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(7)
    fn access(f: (mut Record) -> ()) {
        let value = Record { counter: state.load(.Acquire) }
        f(mut value)
        state.store(value.counter, .Release)
    }
}
test "consecutive draws access the same state" {
    provide { LocalRecord } {
CHECKS
    }
}
'''.replace("StateService", service).replace("CHECKS", checks))
        subprocess.run(["blood", "check", "--all-errors", "--json", "--db", self.root / "check.db"],
                       cwd=self.port, check=True, stdout=subprocess.DEVNULL)
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_cell_service(self):
        source = r'''
use std::cell::Cell;
thread_local! {
    static CURRENT: Cell<i64> = const { Cell::new(-5) };
    static OTHER: Cell<i64> = Cell::new(1);
}
pub fn read() -> i64 { CURRENT.with(|c| c.get()) }
pub fn fetch() -> i64 { CURRENT.with(Cell::get) }
pub fn other() -> i64 { OTHER.with(Cell::get) }
pub fn write(x: i64) { CURRENT.with(|c| c.set(x)) }
pub fn update(x: i64) -> i64 { let old = read(); write(x); old }
pub fn effect(hits: &mut i64) { CURRENT.with(|c| c.set({ *hits += 1; *hits })) }
pub fn replace() -> i64 { CURRENT.with(|c| c.replace(4)) }
pub fn replace_effect(hits: &mut i64) -> i64 {
    CURRENT.with(|c| c.replace({ *hits += 1; *hits }))
}
'''
        report = self.translate(source)
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertEqual(blocked, {"effect", "replace_effect"})
        port = (self.port / "port.blood").read_text()
        service = re.search(r"fn read\(.*?needs \{ (BaThreadCell\d+) \}", port)[1]
        self.assertEqual(len(set(re.findall(r"pub service (BaThreadCell\d+)", port))), 2)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for x in [5, -56, 0, i64::MAX] {
        println!("        assert update({x}) == ({})", update(x));
        println!("        assert fetch() == ({})", fetch());
        println!("        assert replace() == ({})", replace());
        println!("        assert read() == ({})", read());
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "cell_test.blood").write_text(r'''
namespace baport

layer Slot: CellService {
    let state: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(-5)
    fn get() -> i64 { state.load(std.sync.Ordering.Acquire) }
    fn set(value: i64) { state.store(value, std.sync.Ordering.Release) }
}
test "shared access" {
    provide { Slot } {
CHECKS
    }
}
'''.replace("CellService", service).replace("CHECKS", checks))
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_array_copy_and_writeback(self):
        source = r'''
use std::cell::Cell;
thread_local! { static KEY: Cell<[bool; 3]> = const { Cell::new([false; 3]) }; }
pub fn read(i: usize) -> bool { KEY.with(|c| c.get()[i]) }
pub fn edit(i: usize, j: usize, v: bool) {
    KEY.with(|c| {
        let mut a = c.get();
        a[i] = true;
        a[j] = v;
        c.set(a);
    })
}
pub fn indirect(i: usize) -> bool {
    KEY.with(|c| c.get()[{ c.set([true; 3]); i }])
}
pub fn early(i: usize) {
    KEY.with(|c| {
        let mut a = c.get();
        a[if i == 0 { return } else { i }] = true;
        c.set(a);
    })
}
pub fn effect(i: usize) {
    KEY.with(|c| {
        let mut a = c.get();
        a[{ c.set([true; 3]); i }] = false;
        c.set(a);
    })
}
'''
        report = self.translate(source)
        self.assertEqual({f["name"] for f in report["functions"] if f["todo"]},
                         {"indirect", "early", "effect"})
        code = (self.port / "port.blood").read_text()
        service, = re.findall(r"pub service (BaThreadCell\d+)", code)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    assert!(std::panic::catch_unwind(|| edit(0, 3, true)).is_err());
    assert_eq!(KEY.get(), [false; 3]);
    for (i, j, value) in [(0, 2, true), (1, 1, false), (2, 0, false), (0, 2, false)] {
        edit(i, j, value);
        println!("        edit({i}, {j}, {value})");
        for k in 0..3 {
            println!("        assert read({k}) == {}", read(k));
        }
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        oracle_run = subprocess.run([exe], text=True, capture_output=True, check=True)
        self.assertIn("index out of bounds", oracle_run.stderr)
        checks = oracle_run.stdout
        (self.port / "array_test.blood").write_text(r'''
namespace baport
layer Slot: CellService {
    let bits: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    fn get() -> [bool; 3] {
        let n = bits.load(std.sync.Ordering.Acquire)
        [(n & 1) != 0, (n & 2) != 0, (n & 4) != 0]
    }
    fn set(value: [bool; 3]) {
        let n: i64 = 0
        if value[0] { n += 1 }
        if value[1] { n += 2 }
        if value[2] { n += 4 }
        bits.store(n, std.sync.Ordering.Release)
    }
}
test "array copy and writeback" {
    provide { Slot } {
'''.replace("CellService", service) + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=self.port, check=True)
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

        # A premature set would trap in the service before the second index.
        (self.port / "bounds_test.blood").write_text(r'''
namespace baport
layer ReadOnly: CellService {
    fn get() -> [bool; 3] { [false, false, false] }
    fn set(value: [bool; 3]) { assert false }
}
test "failed second index" {
    provide { ReadOnly } { edit(0, 3, true) }
}
'''.replace("CellService", service))
        trap = subprocess.run(
            ["blood", "test", "failed second index", "--engine", "native", "--db",
             self.root / "bounds.db"], cwd=self.port, text=True, capture_output=True,
        )
        self.assertNotEqual(trap.returncode, 0)
        self.assertIn("blood trap: bounds_check in baport:baport.edit", trap.stdout + trap.stderr)

    def test_optional_cell_presence_and_exchange(self):
        source = r'''
use std::cell::Cell;
thread_local! { static SLOT: Cell<Option<i32>> = const { Cell::new(None) }; }
pub fn present() -> bool { SLOT.with(|c| c.get().is_some()) }
pub fn absent() -> bool { SLOT.with(|c| c.get().is_none()) }
pub fn exchange(x: Option<i32>) -> Option<i32> { SLOT.with(|c| c.replace(x)) }
pub fn consume() -> Option<i32> { SLOT.with(Cell::take) }
pub fn effectful() -> bool { SLOT.with(|c| c.take().is_some()) }
pub fn observed(x: &mut i32) -> bool {
    SLOT.with(|c| c.replace({ *x += 1; None }).is_some())
}
'''
        report = self.translate(source)
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertEqual(blocked, {"observed", "effectful"})
        port = (self.port / "port.blood").read_text()
        service, = re.findall(r"pub service (BaThreadCell\d+)", port)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for x in [None, Some(i32::MIN), Some(0), Some(i32::MAX), None] {
        let old = exchange(x);
        let expected = match old {
            Some(n) => format!(".Some(v) => v == {n}i32, .None => false"),
            None => ".Some(_) => false, .None => true".to_owned(),
        };
        println!("        assert match exchange(Option<i32>.{x:?}) {{ {expected} }}");
        println!("        assert present() == {}", present());
        println!("        assert absent() == {}", absent());
        if x == Some(0) {
            assert_eq!(consume(), x);
            assert_eq!(consume(), None);
            println!("        assert match consume() {{ .Some(v) => v == 0, .None => false }}");
            println!("        assert match consume() {{ .Some(_) => false, .None => true }}");
        }
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "presence_test.blood").write_text(r'''
namespace baport
layer Slot: CellService {
    let state: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(2147483648i64)
    fn get() -> Option<i32> {
        let value = state.load(std.sync.Ordering.Acquire)
        if value == 2147483648i64 { .None } else { .Some(value.to_i32()) }
    }
    fn set(value: Option<i32>) {
        let bits = match value { .Some(v) => v.to_i64(), .None => 2147483648i64 }
        state.store(bits, std.sync.Ordering.Release)
    }
}
test "presence and previous contents" {
    provide { Slot } {
'''.replace("CellService", service) + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=self.port, check=True)
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_optional_callback_and_borrow_scope(self):
        report = self.translate(r'''
use std::cell::RefCell;
type Hook = Option<Box<dyn Fn(&str)>>;
thread_local! {
    static HOOK: RefCell<Hook> = const { RefCell::new(None) };
    static OTHER: RefCell<Hook> = RefCell::new(None);
}
#[allow(non_snake_case)]
pub fn emit(baInstalled: &str) {
    HOOK.with(|h| {
        if let Some(f) = h.borrow().as_ref() { f(baInstalled); }
    });
}
pub fn wrapper(n: i32) -> i32 { if n < 0 { emit("negative"); return 0; } n }
pub fn other(msg: &str) {
    OTHER.with(|h| if let Some(f) = h.borrow().as_ref() { f(msg) });
}
pub fn extra(msg: &str) {
    HOOK.with(|h| if let Some(f) = h.borrow().as_ref() { f(msg); f(msg); });
}
pub fn different(msg: &str) {
    HOOK.with(|h| if let Some(f) = h.borrow().as_ref() { f({ emit(msg); msg }) });
}
pub fn writer(msg: &str) {
    HOOK.with(|h| if let Some(f) = h.borrow_mut().as_ref() { f(msg) });
}
pub fn fallback(msg: &str) {
    HOOK.with(|h| if let Some(f) = h.borrow().as_ref() { f(msg) } else { emit(msg) });
}
''')
        translated = {x["name"] for x in report["functions"] if not x["todo"]}
        self.assertEqual(translated, {"emit", "wrapper", "other"})
        port = (self.port / "port.blood").read_text()
        service = re.search(r"fn emit\(.*?needs \{ (BaThreadCallback\d+) \}", port)[1]
        self.assertEqual(len(set(re.findall(r"pub service (BaThreadCallback\d+)", port))), 2)
        (self.port / "callback_test.blood").write_text(r'''
namespace baport
service Inspect { fn verify(); }
layer Trace: CallbackService, Inspect {
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn borrow() -> bool {
        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert n == 0 || n == 2
        n == 2
    }
    fn invoke(message: str) {
        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 3
        assert message == "negative"
    }
    fn release() {
        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert n == 1 || n == 4
    }
    fn verify() { assert seen.load(std.sync.Ordering.Acquire) == 5 }
}
test "optional hook" {
    provide { Trace } {
        assert wrapper(3) == 3
        emit("ignored")
        assert wrapper(-1) == 0
        Inspect.verify()
    }
}
'''.replace("CallbackService", service))
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_copy_cell_aggregates(self):
        source = r'''
use std::cell::Cell;
#[derive(Clone, Copy)]
pub struct Options { pub enabled: bool, pub limit: u32 }
#[derive(Clone, Copy)]
pub struct Borrowed { pub value: &'static u32 }
thread_local! {
    static STATE: Cell<Options> = const { Cell::new(Options { enabled: true, limit: 5 }) };
    static BORROW: Cell<Borrowed> = const { Cell::new(Borrowed { value: &4 }) };
    static PAIR: Cell<(u32, bool)> = const { Cell::new((0, false)) };
}
pub fn state() -> Options { STATE.with(Cell::get) }
pub fn set_state(x: Options) { STATE.with(|slot| slot.set(x)) }
pub fn set_pair(x: u32) { PAIR.with(|slot| slot.set((x, true))) }
pub fn pair() -> (u32, bool) { PAIR.with(|slot| slot.get()) }
pub fn borrowed() -> u32 { *BORROW.with(Cell::get).value }
pub fn effect(xs: &[u32]) { PAIR.with(|slot| slot.set((xs[0], false))) }
'''
        report = self.translate(source)
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertEqual(blocked, {"borrowed", "effect"})
        code = (self.port / "port.blood").read_text()
        state = re.search(r"fn state\(.*?needs \{ (BaThreadCell\d+) \}", code)[1]
        pair = re.search(r"fn pair\(.*?needs \{ (BaThreadCell\d+) \}", code)[1]
        self.assertNotEqual(state, pair)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for x in [5, 0, u32::MAX, 1] {
        let enabled = x % 2 == 0;
        set_state(Options { enabled, limit: x });
        set_pair(!x);
        println!("        set_state(Options {{ enabled: {enabled}, limit: {x}u32 }})");
        println!("        set_pair({}u32)", !x);
        println!("        assert state().enabled == {}", state().enabled);
        println!("        assert state().limit == {}u32", state().limit);
        println!("        assert pair().0 == {}u32", pair().0);
        println!("        assert pair().1 == {}", pair().1);
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "copy_test.blood").write_text(r'''
namespace baport
layer Settings: StateKey {
    let enabled: std.sync.Atomic<bool> = std.sync.Atomic.new<bool>(true)
    let limit: std.sync.Atomic<u32> = std.sync.Atomic.new<u32>(5)
    fn get() -> Options {
        Options { enabled: enabled.load(.Acquire), limit: limit.load(.Acquire) }
    }
    fn set(x: Options) {
        enabled.store(x.enabled, .Release)
        limit.store(x.limit, .Release)
    }
}
layer Pair: PairKey {
    let number: std.sync.Atomic<u32> = std.sync.Atomic.new<u32>(0)
    let flag: std.sync.Atomic<bool> = std.sync.Atomic.new<bool>(false)
    fn get() -> (u32, bool) { (number.load(.Acquire), flag.load(.Acquire)) }
    fn set(x: (u32, bool)) {
        number.store(x.0, .Release)
        flag.store(x.1, .Release)
    }
}
test "separate Copy cells" {
    provide { Settings, Pair } {
'''.replace("StateKey", state).replace("PairKey", pair) + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", self.root / "check"],
                       cwd=self.port, check=True)
        result = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                          self.root / "native"], cwd=self.port, text=True)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_move_thread_local_rc(self):
        source = r"""
use std::{cell::RefCell, rc::Rc};
pub struct Payload(Vec<u8>);
type Handle = Rc<RefCell<Payload>>;
type Callback = Rc<dyn Fn(u8) -> u8>;
thread_local! {
    static SLOT: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static RAW: RefCell<Handle> = RefCell::new(Rc::new(RefCell::new(Payload(vec![]))));
    static CALLBACK: RefCell<Option<Callback>> = const { RefCell::new(None) };
}
pub fn register(cb: Callback) { CALLBACK.with(|slot| *slot.borrow_mut() = Some(cb)); }
pub fn read() -> Option<Handle> { SLOT.with(|slot| slot.borrow().clone()) }
pub fn current() -> Handle { RAW.with(|slot| { slot.borrow().clone() }) }
pub fn get_callback() -> Option<Callback> { CALLBACK.with(|s| s.borrow().clone()) }
pub fn get_tagged<T: Copy>(_tag: T) -> Option<Handle> { read() }
pub fn middle(tag: u8) -> Option<Handle> { get_tagged(tag) }
pub fn outer(tag: u8) -> Option<Handle> { middle(tag) }
pub fn lazy() -> Handle { SLOT.with(|s| s.borrow_mut().get_or_insert_with(Default::default).clone()) }
pub fn canonical() -> Handle { SLOT.with(|s| s.borrow_mut().get_or_insert_default().clone()) }
pub fn lazy_tagged<T: Copy>(_tag: T) -> Handle { lazy() }
pub fn lazy_middle(tag: u8) -> Handle { lazy_tagged(tag) }
pub fn lazy_outer(tag: u8) -> Handle { lazy_middle(tag) }
impl Default for Payload {
    fn default() -> Self {
        SLOT.with(|s| assert!(s.try_borrow().is_err()));
        COUNT.set(COUNT.get() + 1);
        if FAIL.get() { panic!("initializer failed") }
        Payload(vec![255, 0, COUNT.get()])
    }
}
thread_local! {
    static COUNT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn custom_default() -> Handle { FAIL.set(true); Rc::default() }
pub fn custom_init() -> Handle { SLOT.with(|s| s.borrow_mut().get_or_insert_with(custom_default).clone()) }
pub fn capture_init(h: Handle) -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(move || h).clone())
}
pub fn early_init() -> Handle { SLOT.with(|s| s.borrow_mut().get_or_insert(Rc::default()).clone()) }
pub fn effect_init() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with({ set(None); Rc::default }).clone())
}
pub fn discarded() { read(); }
pub fn extra_effect() -> Option<Handle> { SLOT.with(|s| { set(None); s.borrow().clone() }) }
pub fn wrong_borrow() -> Option<Handle> { SLOT.with(|s| s.borrow_mut().clone()) }
pub fn indirect_read() -> Option<Handle> { let key = &SLOT; key.with(|s| s.borrow().clone()) }
pub fn conditional_read(b: bool) -> Option<Handle> { if b { read() } else { None } }
pub fn convert(cb: Rc<fn(u8) -> u8>) { CALLBACK.with(|slot| *slot.borrow_mut() = Some(cb)); }
pub fn install(value: Handle) { SLOT.with(|slot| *slot.borrow_mut() = Some(value)); }
pub fn set(next: Option<Handle>) { SLOT.with(move |cell| { *cell.borrow_mut() = next; }) }
pub fn raw(value: Handle) { RAW.with(|s| *s.borrow_mut() = value) }
pub fn tagged<T: Copy>(h: Handle, tag: T) -> T { install(h); tag }
pub fn call(h: Handle, tag: u8) -> u8 { tagged(h, tag) }
pub fn relay(h: Handle, tag: u8) -> u8 { call(h, tag) }
pub fn checked(h: Handle, tag: u8) -> Result<u8,u8> {
    install(h);
    if tag == 0 { Err(tag) } else { Ok(tag) }
}
pub fn conditional(h: Handle, flag: bool) { if flag { install(h); } }
pub fn effect(h: Handle) { SLOT.with(|s| { set(None); *s.borrow_mut() = Some(h) }); }
pub fn indirect(h: Handle) { let k = &SLOT; k.with(|s| *s.borrow_mut() = Some(h)); }
pub fn cloned(h: Handle) { SLOT.with(|s| *s.borrow_mut() = Some(h.clone())); }
pub fn before(h: Handle) { set(None); install(h) }
pub fn argument(h: Handle) { call(h, { set(None); 5 }); }
pub fn custom(h: Handle) { SLOT.with(|s| *s.borrow_mut() = wrap(h)) }
fn wrap(_: Handle) -> Option<Handle> { None }
pub fn extra(h: Handle, other: Handle) { install(h); drop(other) }
#[allow(unconditional_recursion)]
pub fn recursion(h: Handle) { recursion(h) }
"""
        report = self.translate(source)
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("install", "set", "raw", "tagged", "call", "relay", "checked", "register",
                     "read", "current", "get_callback", "get_tagged", "middle", "outer",
                     "lazy", "canonical", "lazy_tagged", "lazy_middle", "lazy_outer"):
            self.assertIsNone(functions[name], name)
        for name in ("conditional", "effect", "indirect", "cloned", "before", "argument",
                     "custom", "extra", "recursion", "convert", "discarded", "extra_effect",
                     "wrong_borrow", "indirect_read", "conditional_read",
                     "custom_init", "capture_init", "early_init", "effect_init"):
            self.assertTrue(functions[name], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        getter, = [f for f in report["instances"] if f["rust"] == "get_tagged"]
        self.assertIsNone(getter["todo"])
        lazy, = [f for f in report["instances"] if f["rust"] == "lazy_tagged"]
        self.assertIsNone(lazy["todo"])
        code = (self.port / "port.blood").read_text()
        stores = dict(re.findall(r"fn (\w+)\(.*?needs \{ BaThreadStore(\d+) \}", code))
        self.assertNotEqual(stores["raw"], stores["install"])
        for name in ("set", instance["name"], "call", "relay", "checked"):
            self.assertEqual(stores[name], stores["install"])

        # Only a ticket and scalar results cross the ABI. The provider uses
        # the same Rust keys as the original calls and consumes each ticket.
        bridge = r"""
namespace baport
extern service Host {
    fn put(key: i32, value: u64) -> i32 = "put"
    fn read_op(key: i32, op: i32) -> i32 = "read_op"
}
fn unpack(move value: Option<BaOpaqueThreadOwnerSLOT>) -> u64 {
    match move value {
        .None => 0u64,
        .Some(v) => { let BaOpaqueThreadOwnerSLOT { ticket: id } = move v; id },
    }
}
layer Slot: BaThreadStoreSLOT needs { Host } {
    fn replace(move value: Option<BaOpaqueThreadOwnerSLOT>) {
        assert Host.put(0, unpack(move value)) == 1
    }
}
layer Raw: BaThreadStoreRAW needs { Host } {
    fn replace(move value: BaOpaqueThreadOwnerRAW) {
        let BaOpaqueThreadOwnerRAW { ticket: id } = move value
        assert Host.put(1, id) == 1
    }
}
layer CallbackSlot: BaThreadStoreCALLBACK needs { Host } {
    fn replace(move value: Option<BaOpaqueThreadOwnerCALLBACK>) {
        let id: u64 = match move value {
            .None => 0u64,
            .Some(v) => { let BaOpaqueThreadOwnerCALLBACK { ticket: t } = move v; t },
        }
        assert Host.put(2, id) == 1
    }
}
layer Reading: BaThreadLoadSLOT needs { Host } {
    fn borrow() -> bool {
        let state = Host.read_op(0, 0)
        assert state >= 0
        state == 1
    }
    fn retain() -> BaOpaqueThreadOwnerSLOT {
        assert Host.read_op(0, 1) == 1
        BaOpaqueThreadOwnerSLOT { ticket: 329u64 }
    }
    fn release() { assert Host.read_op(0, 2) == 1 }
}
layer ReadingRaw: BaThreadLoadRAW needs { Host } {
    fn borrow() { assert Host.read_op(1, 0) == 1 }
    fn retain() -> BaOpaqueThreadOwnerRAW {
        assert Host.read_op(1, 1) == 1
        BaOpaqueThreadOwnerRAW { ticket: 330u64 }
    }
    fn release() { assert Host.read_op(1, 2) == 1 }
}
layer Initializing: BaThreadDefaultSLOT needs { Host } {
    fn borrow_mut() -> bool {
        let state = Host.read_op(2, 0)
        assert state >= 0
        state == 1
    }
    fn insert_default() -> bool { Host.read_op(2, 3) == 1 }
    fn retain() -> BaOpaqueThreadOwnerSLOT {
        assert Host.read_op(2, 1) == 1
        BaOpaqueThreadOwnerSLOT { ticket: 331u64 }
    }
    fn release() { assert Host.read_op(2, 2) == 1 }
}
fn ticket(move value: BaOpaqueThreadOwnerSLOT) -> u64 {
    let BaOpaqueThreadOwnerSLOT { ticket: id } = move value
    id
}
@export("fetch")
pub fn fetch(mode: i32) -> u64 {
    provide { Host } {
        provide { Reading, ReadingRaw, Initializing } {
            if mode == 5 { return ticket(move lazy()) }
            if mode == 6 { return ticket(move canonical()) }
            if mode == 7 { return ticket(move lazy_tagged<u8>(move 42u8)) }
            if mode == 8 { return ticket(move LAZYINSTANCE(42u8)) }
            if mode == 9 { return ticket(move lazy_outer(42u8)) }
            if mode == 1 { return unpack(move get_tagged<u8>(move 255u8)) }
            if mode == 2 { return unpack(move GETTER(1u8)) }
            if mode == 3 { return unpack(move outer(2u8)) }
            if mode == 4 {
                let BaOpaqueThreadOwnerRAW { ticket: id } = move current()
                return id
            }
            unpack(move read())
        }
    }
}
@export("transfer")
pub fn transfer(id: u64, mode: i32, tag: u8) -> i32 {
    provide { Host } {
        provide { Slot, Raw, CallbackSlot } {
            if mode == 0 {
                set(move .None)
            } else if mode == 1 {
                set(move .Some(move BaOpaqueThreadOwnerSLOT { ticket: id }))
            } else if mode == 2 {
                raw(move BaOpaqueThreadOwnerRAW { ticket: id })
            } else if mode == 8 {
                register(move BaOpaqueThreadOwnerCALLBACK { ticket: id })
            } else {
                let h = BaOpaqueThreadOwnerSLOT { ticket: id }
                if mode == 3 { return tagged<u8>(move h, move tag).to_i32() }
                if mode == 4 { return SPECIALIZED(move h, tag).to_i32() }
                if mode == 5 { return relay(move h, tag).to_i32() }
                if mode == 6 {
                    let v = checked(move h, tag) catch { _ => 253u8 }
                    return v.to_i32()
                }
                install(move h)
            }
        }
    }
    1
}
"""
        bridge = (bridge.replace("SLOT", stores["install"]).replace("RAW", stores["raw"])
                  .replace("CALLBACK", stores["register"]).replace("SPECIALIZED", instance["name"])
                  .replace("GETTER", getter["name"]).replace("LAZYINSTANCE", lazy["name"]))
        self.run_owner_host(source, bridge, "rc_thread_host.rs", ["transfer", "put", "fetch", "read_op"])

    def run_owner_host(self, source, bridge, host, symbols):
        package = self.port / "package.blood"
        package.write_text(package.read_text().replace(
            "\n}", "\n    ffi: Ffi { symbols: " + json.dumps(symbols) + " }\n}"))
        (self.port / "bridge.blood").write_text(bridge)
        subprocess.run(["blood", "build", "baport", "--db", self.root / "ffi.db", "--release",
                        "--emit", "staticlib", "-o", self.root / "libowner.a"],
                       cwd=self.port, check=True)
        oracle = self.root / "host.rs"
        oracle.write_text(source + Path(__file__).with_name(host).read_text())
        exe = self.root / "host"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-L", self.root, "-o", exe], check=True)
        subprocess.run([exe], check=True)

    def test_thread_notification(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::rc::Rc;
pub type Item = Rc<RefCell<i32>>;
pub enum Event<'a> { Item(&'a Item), Other(&'a str) }
type Hook = fn(&Item);
type Handler = for<'a> fn(Event<'a>);
thread_local! {
    static ONE: Cell<Option<Hook>> = const { Cell::new(None) };
    static TWO: Cell<Option<fn(&Item, &'static str)>> = const { Cell::new(None) };
    static MSG: Cell<Option<Handler>> = const { Cell::new(None) };
    static BAD: Cell<Option<Hook>> = panic!("init");
}
pub fn install(value: Option<Hook>) -> Option<Hook> {
    ONE.with(|slot| slot.replace(value))
}
pub fn notify(x: &Item) {
    if let Some(f) = ONE.with(Cell::get) { f(x); }
}
pub fn matched(x: &Item) {
    match ONE.with(Cell::get) { Some(h) => h(x), None => () }
}
pub fn fallback(x: &Item) {
    match ONE.with(Cell::get) { Some(h) => h(x), None => { install(None); } }
}
#[allow(unconditional_recursion)]
pub fn cycle(x: &Item) { cycle(x) }
pub struct Owned(pub String);
thread_local! { static DROP: Cell<Option<fn(Owned)>> = const { Cell::new(None) }; }
pub fn drops(x: Owned) {
    if let Some(f) = DROP.with(Cell::get) { f(x) }
}
pub fn tagged<T: Copy>(x: &Item, _tag: T) {
    if let Some(f) = ONE.with(|cell| cell.get()) { f(x) }
}
pub fn relay(x: &Item, t: u8) { tagged(x, t) }
pub fn outer(x: &Item) { relay(x, 2) }
pub fn two(x: &Item, text: &'static str) {
    let slot = TWO.with(Cell::get);
    if let Some(f) = slot { f(x, text); }
}
pub fn message(event: Event<'_>) {
    if let Ok(Some(f)) = MSG.try_with(Cell::get) { f(event); }
}
pub fn bounce(event: Event<'_>) { message(event) }
pub fn lazy(x: &Item) { if let Some(f) = BAD.with(Cell::get) { f(x); } }
pub fn effect(x: &Item) {
    if let Some(f) = ONE.with(Cell::get) { install(None); f(x); }
}
pub fn transformed(x: &Item) {
    if let Some(f) = ONE.with(Cell::get) { f(&x.clone()); }
}
pub fn wrong(_x: &Item, y: &Item) {
    if let Some(f) = ONE.with(Cell::get) { f(y); }
}
pub fn twice(x: &Item) {
    if let Some(f) = ONE.with(Cell::get) { f(x); f(x); }
}
pub fn custom(x: &Item) {
    if let Some(f) = ONE.with(|slot| slot.replace(None)) { f(x); }
}
#[track_caller]
pub fn tracked(x: &Item) { notify(x); }
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        for name in ("notify", "tagged", "relay", "outer", "two", "message", "bounce", "lazy", "matched"):
            self.assertIsNone(funcs[name]["todo"], (name, funcs[name]["todo"]))
        for name in ("tracked", "effect", "transformed", "wrong", "twice", "custom", "fallback", "drops"):
            self.assertTrue(funcs[name]["todo"], name)
        self.assertFalse(any("Notify" in service for service in funcs["cycle"]["needs"]))
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        for f in (instance, funcs["tagged"], funcs["relay"], funcs["outer"]):
            self.assertIsNone(f["todo"])
            self.assertEqual(f["needs"], funcs["notify"]["needs"])
        self.assertEqual(funcs["message"]["needs"], funcs["bounce"]["needs"])
        bridge = ["""
namespace baport
extern service Host {
    fn select(key: i32) -> u64 = "select_callback"
    fn deliver(key: i32, ticket: u64, arg: u64, text: u64) -> i32 = "deliver_callback"
}
"""]
        events = []
        for i, name in enumerate(("notify", "two", "message", "lazy")):
            service, = funcs[name]["needs"]
            suffix = re.fullmatch(r"BaThread(Try)?Notify(\d+)", service)[2]
            handle = "BaThreadCallback" + suffix
            ty = "BaThreadEvent" + suffix + "_0"
            events.append(ty)
            args = f"a0: {ty}"
            setup = "let arg = a0.token"
            skip = ""
            text = "0u64"
            if name == "two":
                args += f", a1: BaThreadEvent{suffix}_1"
                text = "a1.token"
            if name == "message":
                args = "move " + args
                setup = f"let {ty} {{ token: arg }} = move a0"
                skip = f"""
    fn skip({args}) {{
        {setup}
        assert Host.deliver({i}, 0u64, arg, 0u64) == 1
    }}"""
            bridge.append(f"""
layer Observe{i}: {service} needs {{ Host }} {{
    fn read() -> Option<{handle}> {{
        let ticket = Host.select({i})
        assert ticket < 3u64
        if ticket == 0u64 {{ .None }} else {{ .Some({handle} {{ ticket: ticket }}) }}
    }}
    fn invoke(callback: {handle}, {args}) -> bool {{
        {setup}
        Host.deliver({i}, callback.ticket, arg, {text}) == 1
    }}{skip}
}}
""")
        self.assertEqual(funcs["install"]["needs"], [funcs["notify"]["needs"][0].replace(
            "BaThreadNotify", "BaThreadExchange")])
        bridge.append(f"""
@export("emit")
pub fn emit(mode: i32, arg: u64, text: u64) -> i32 {{
    provide {{ Host }} {{
        provide {{ Observe0, Observe1, Observe2, Observe3 }} {{
            let x = {events[0]} {{ token: arg }}
            if mode == 0 {{ notify(x) }}
            else if mode == 1 {{ tagged<u8>(x, move 2u8) }}
            else if mode == 2 {{ {instance['name']}(x, 2u8) }}
            else if mode == 3 {{ relay(x, 2u8) }}
            else if mode == 4 {{ outer(x) }}
            else if mode == 5 {{ two({events[1]} {{ token: arg }}, {events[1][:-1]}1 {{ token: text }}) }}
            else if mode == 6 {{ message(move {events[2]} {{ token: arg }}) }}
            else if mode == 7 {{ bounce(move {events[2]} {{ token: arg }}) }}
            else if mode == 9 {{ matched(x) }}
            else {{ lazy({events[3]} {{ token: arg }}) }}
            1
        }}
    }}
}}
""")
        self.run_owner_host(source, "".join(bridge), "tls_notify_host.rs",
                            ["select_callback", "deliver_callback", "emit"])

    def test_thread_callback_exchange(self):
        source = r"""
#![allow(dead_code)]
use std::cell::Cell;
pub struct Event<'a>(pub &'a str);
pub type Hook = for<'a> fn(Event<'a>) -> usize;
type Slot = Option<Hook>;
#[derive(Clone, Copy)]
pub struct Hooks { pre: Hook, post: Hook }
thread_local! {
    static A: Cell<Slot> = const { Cell::new(None) };
    static B: Cell<Slot> = const { Cell::new(None) };
    static BAD: Cell<Slot> = panic!("initializing");
    static BOTH: Cell<Option<Hooks>> = const { Cell::new(None) };
}
pub fn swap(x: Slot) -> Slot { A.with(move |slot| slot.replace(x)) }
pub fn second(x: Slot) -> Slot { B.with(|b| { Cell::replace(b, x) }) }
pub fn lazy(x: Slot) -> Slot { BAD.with(|b| b.replace(x)) }
pub fn pair(x: Option<Hooks>) -> Option<Hooks> { BOTH.with(|b| b.replace(x)) }
pub fn tagged<T: Copy>(_tag: T, x: Slot) -> Slot { swap(x) }
pub fn relay(x: Slot, n: u8) -> Slot { tagged(n, x) }
pub fn again(x: Slot) -> Slot { relay(x, 4) }
#[track_caller]
pub fn tracked(x: Slot) -> Slot { swap(x) }
pub fn transformed(x: Slot) -> Slot { swap(x).or(x) }
pub fn wrong(x: Slot) -> Slot { A.with(|_| B.with(|b| b.replace(x))) }
pub fn effect(x: Slot) -> Slot { A.with(|a| { second(None); a.replace(x) }) }
pub fn discarded(x: Slot) -> Slot { swap(x); None }
pub fn indirect(x: Slot) -> Slot { let k = &A; k.with(|a| a.replace(x)) }
pub fn cycle(x: Slot, t: bool) -> Slot { if t { swap(x) } else { second(x) } }
struct Fake(Cell<Slot>);
impl Fake {
    fn replace(&self, x: Slot) -> Slot { self.0.replace(x); x }
}
thread_local! { static FAKE: Fake = const { Fake(Cell::new(None)) }; }
pub fn fake(x: Slot) -> Slot { FAKE.with(|s| s.replace(x)) }
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        for name in ("swap", "second", "lazy", "tagged", "relay", "again", "pair"):
            self.assertIsNone(funcs[name]["todo"], (name, funcs[name]["todo"]))
        for name in ("tracked", "transformed", "wrong", "effect", "discarded", "indirect", "cycle", "fake"):
            self.assertTrue(funcs[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        for f in (instance, funcs["tagged"], funcs["relay"], funcs["again"]):
            self.assertIsNone(f["todo"])
            self.assertEqual(f["needs"], funcs["swap"]["needs"])
        bridge = ["""
namespace baport
extern service Host {
    fn swapSlot(key: i32, value: u64) -> u64 = "exchange_slot"
}
"""]
        handles = []
        for i, name in enumerate(("swap", "second", "lazy", "pair")):
            service, = funcs[name]["needs"]
            handle = service.replace("BaThreadExchange", "BaThreadCallback")
            handles.append(handle)
            bridge.append(f"""
layer Exchange{i}: {service} needs {{ Host }} {{
    fn replace(value: Option<{handle}>) -> Option<{handle}> {{
        let ticket = match value {{ .Some(h) => h.ticket, .None => 0u64 }}
        let old = Host.swapSlot({i}, ticket)
        assert old < 3u64
        if old == 0u64 {{ .None }} else {{ .Some({handle} {{ ticket: old }}) }}
    }}
}}
""")
        self.assertEqual(len(set(handles)), 4)
        cases = []
        for mode, (index, call) in enumerate([
            (0, "swap(x)"), (0, "tagged<u8>(move 4u8, x)"),
            (0, f"{instance['name']}(4u8, x)"), (0, "relay(x, 4u8)"),
            (0, "again(x)"), (1, "second(x)"), (2, "lazy(x)"), (3, "pair(x)")
        ]):
            handle = handles[index]
            cases.append(f"""if mode == {mode} {{
                let x: Option<{handle}> = if ticket == 0u64 {{ .None }}
                    else {{ .Some({handle} {{ ticket: ticket }}) }}
                match {call} {{ .Some(old) => old.ticket, .None => 0u64 }}
            }}""")
        bridge.append(f"""
@export("exchange")
pub fn exchange(mode: i32, ticket: u64, fail: i32) -> u64 {{
    provide {{ Host }} {{
        provide {{ Exchange0, Exchange1, Exchange2, Exchange3 }} {{
            let old = {' else '.join(cases)} else {{ 99u64 }}
            assert fail == 0
            old
        }}
    }}
}}
""")
        self.run_owner_host(source, "".join(bridge), "tls_exchange_host.rs", ["exchange_slot", "exchange"])

    def test_owned_thread_slots(self):
        source = r"""
#![allow(dead_code)]
use std::cell::RefCell;
pub type Hook = Box<dyn Fn(&str) -> usize>;
pub struct Registry {
    bytes: Vec<u8>,
    handler: Hook,
}
thread_local! {
    static EVENTS:RefCell<Option<Hook>>=const{RefCell::new(None)};
    static OTHER:RefCell<Option<Hook>>=const{RefCell::new(None)};
    static HOST:RefCell<Registry>=RefCell::new(init());
    static BUFFER:RefCell<Vec<String>>=const{RefCell::new(Vec::new())};
}
fn init() -> Registry {
    panic!("requires host")
}
pub fn set(hook: Option<Hook>) {
    EVENTS.with(|v| *v.borrow_mut() = hook)
}
pub fn alternate(hook: Option<Hook>) {
    OTHER.with(|v| *v.borrow_mut() = hook)
}
pub fn tagged<T: Copy>(tag: T, hook: Hook) -> T {
    EVENTS.with(|v| *v.borrow_mut() = Some(hook));
    tag
}
pub fn inner(hook: Hook, x: u8) -> u8 {
    tagged(x, hook)
}
pub fn outer(hook: Hook) -> u8 {
    inner(hook, 42)
}
pub fn install(r: Registry) {
    HOST.with(|v| *v.borrow_mut() = r)
}
pub fn buffer(buf: Vec<String>) {
    BUFFER.with(|v| *v.borrow_mut() = buf)
}
pub fn effect(hook: Hook) {
    EVENTS.with(|v| {
        let _previous = v.borrow_mut().take();
        *v.borrow_mut() = Some(hook)
    });
}
pub fn branch(hook: Hook, b: bool) {
    if b {
        tagged(1u8, hook);
    }
}
pub fn indirect(hook: Hook) {
    let key = &EVENTS;
    key.with(|v| *v.borrow_mut() = Some(hook))
}
pub fn unsize(hook: Box<fn(&str) -> usize>) {
    EVENTS.with(|v| *v.borrow_mut() = Some(hook))
}
pub fn wrong(hook: Hook, other: Hook) {
    EVENTS.with(|v| *v.borrow_mut() = Some(other));
    drop(hook);
}
#[track_caller]
pub fn tracked(hook: Option<Hook>) {
    EVENTS.with(|v| *v.borrow_mut() = hook)
}
pub fn converted(hook: Hook) {
    EVENTS.with(|v| *v.borrow_mut() = convert(hook))
}
fn convert(_: Hook) -> Option<Hook> {
    None
}
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        for name in ("set", "tagged", "inner", "outer", "install", "buffer", "alternate"):
            self.assertIsNone(funcs[name]["todo"], name)
        for name in ("effect", "branch", "indirect", "unsize", "wrong", "tracked", "converted"):
            self.assertTrue(funcs[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        for f in (instance, funcs["inner"], funcs["outer"]):
            self.assertEqual(f["needs"], funcs["set"]["needs"])
        bridge = ["""
namespace baport
extern service Host {
    fn store(ticket: u64, key: i32) -> i32 = "replace_owned"
}
"""]
        owners = []
        for i, name in enumerate(("set", "alternate", "install", "buffer")):
            service, = funcs[name]["needs"]
            owner = service.replace("BaThreadStore", "BaOpaqueThreadOwner")
            owners.append(owner)
            if i < 2:
                body = f"""let id: u64 = match move value {{
            .Some(v) => {{ let {owner} {{ ticket: t }} = move v; t }},
            .None => 0u64,
        }}"""
                ty = f"Option<{owner}>"
            else:
                body = f"let {owner} {{ ticket: id }} = move value"
                ty = owner
            bridge.append(f"""
layer Store{i}: {service} needs {{ Host }} {{
    fn replace(move value: {ty}) {{
        {body}
        assert Host.store(id, {i}) == 1
    }}
}}""")
        self.assertEqual(len(set(owners)), 4)
        bridge.append(f"""
@export("change")
pub fn change(ticket: u64, mode: i32, fail: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Store0, Store1, Store2, Store3 }} {{
            let tag = if mode == 0 {{ set(move .None); 42u8 }}
            else if mode == 1 {{ set(move .Some(move {owners[0]} {{ ticket: ticket }})); 42u8 }}
            else if mode == 2 {{ tagged<u8>(move 42u8, move {owners[0]} {{ ticket: ticket }}) }}
            else if mode == 3 {{ {instance['name']}(42u8, move {owners[0]} {{ ticket: ticket }}) }}
            else if mode == 4 {{ inner(move {owners[0]} {{ ticket: ticket }}, 42u8) }}
            else if mode == 5 {{ outer(move {owners[0]} {{ ticket: ticket }}) }}
            else if mode == 6 {{ alternate(move .Some(move {owners[1]} {{ ticket: ticket }})); 42u8 }}
            else if mode == 7 {{ install(move {owners[2]} {{ ticket: ticket }}); 42u8 }}
            else {{ buffer(move {owners[3]} {{ ticket: ticket }}); 42u8 }}
            assert fail == 0
            assert tag == 42u8
            42
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "tls_owned_host.rs", ["change", "replace_owned"])

    def test_direct_thread_local_rc(self):
        source = r"""
use std::{cell::{Cell, RefCell}, rc::Rc};
pub struct Payload(Vec<u8>);
type Handle = Rc<RefCell<Payload>>;
thread_local! {
    static COUNT: Cell<u8> = const { Cell::new(0) };
    static INSTANCE: Handle = {
        COUNT.set(COUNT.get() + 1);
        if COUNT.get() == 1 { panic!("first attempt") }
        Rc::new(RefCell::new(Payload(vec![0, 255, COUNT.get()])))
    };
}
pub fn handle() -> Handle { INSTANCE.with(Rc::clone) }
pub fn by_trait() -> Handle { INSTANCE.with(Clone::clone) }
pub fn by_method() -> Handle { INSTANCE.with(|x| x.clone()) }
pub fn reborrow() -> Handle { INSTANCE.with(|x| { Rc::clone(x) }) }
pub fn tagged<T: Copy>(_tag: T) -> Handle { handle() }
pub fn inner(n: u8) -> Handle { tagged(n) }
pub fn outer(n: u8) -> Handle { inner(n) }
pub fn lost() { handle(); }
fn decoy(value: &Handle) -> Handle { COUNT.set(5); value.clone() }
pub fn custom() -> Handle { INSTANCE.with(decoy) }
pub fn effect() -> Handle { INSTANCE.with({ COUNT.set(9); Rc::clone }) }
pub fn side() -> Handle { INSTANCE.with(|x| { COUNT.set(9); x.clone() }) }
pub fn captured(v: &Handle) -> Handle { INSTANCE.with(|_| Rc::clone(v)) }
pub fn indirect() -> Handle { let key = &INSTANCE; key.with(Rc::clone) }
"""
        report = self.translate(source)
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("handle", "by_trait", "by_method", "reborrow", "tagged", "inner", "outer"):
            self.assertIsNone(functions[name], name)
        for name in ("lost", "custom", "effect", "side", "captured", "indirect"):
            self.assertTrue(functions[name], name)
        getter, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(getter["todo"])
        key, = re.findall(r"pub service BaThreadRetain(\d+)", (self.port / "port.blood").read_text())
        bridge = r"""
namespace baport
extern service Host { fn retain_one() -> u64 = "retain_one" }
layer Local: BaThreadRetainKEY needs { Host } {
    fn retain() -> BaOpaqueThreadOwnerKEY {
        let id = Host.retain_one()
        assert id != 0u64
        BaOpaqueThreadOwnerKEY { ticket: id }
    }
}
fn unpack(move h: BaOpaqueThreadOwnerKEY) -> u64 {
    let BaOpaqueThreadOwnerKEY { ticket: id } = move h
    id
}
@export("fetch")
pub fn fetch(mode: i32) -> u64 {
    provide { Host } {
        provide { Local } {
            if mode == 0 { return unpack(move handle()) }
            if mode == 1 { return unpack(move by_trait()) }
            if mode == 2 { return unpack(move by_method()) }
            if mode == 3 { return unpack(move reborrow()) }
            if mode == 4 { return unpack(move tagged<u8>(move 255u8)) }
            if mode == 5 { return unpack(move GETTER(255u8)) }
            unpack(move outer(255u8))
        }
    }
}
"""
        self.run_owner_host(source, bridge.replace("KEY", key).replace("GETTER", getter["name"]),
                            "rc_direct_host.rs", ["fetch", "retain_one"])

    def test_temporary_rc_field(self):
        source = r"""
use std::{cell::{Cell, RefCell}, rc::Rc};
type Handle = Rc<RefCell<State>>;
#[derive(Default)]
pub struct State { age: i32, debug: bool, bytes: Vec<u8> }
impl State {
    fn seeded() -> Self {
        SLOT.with(|s| assert!(s.try_borrow().is_err()));
        COUNT.set(COUNT.get() + 1);
        if FAIL.get() { panic!("seed failed") }
        Self { age: -742, debug: true, bytes: vec![0,255,COUNT.get()] }
    }
    #[track_caller]
    fn located() -> Self { State::seeded() }
    fn generic<const N: u8>() -> Self { State::seeded() }
}
thread_local! {
    static SLOT: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static COUNT: Cell<u8> = const { Cell::new(0) };
    static FAIL: Cell<bool> = const { Cell::new(false) };
}
pub fn acquire() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(State::seeded()))).clone())
}
pub fn alternate() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| { Rc::new(RefCell::new(State::default())) }).clone())
}
pub fn years() -> i32 { acquire().borrow().age }
pub fn other() -> i32 { alternate().borrow().age }
pub fn flag() -> bool { !acquire().borrow().debug }
pub fn numeric() -> f32 { acquire().borrow().age as f32 }
pub fn tagged<T: Copy>(_value: T) -> i32 { acquire().borrow().age }
pub fn inner(n: u8) -> i32 { tagged(n) }
pub fn outer(n: u8) -> i32 { inner(n) }
pub fn checked(n: u8) -> Result<i32, u8> {
    if n == 0 { return Err(55) }
    Ok(outer(n))
}
struct Decoy;
impl Decoy { fn new(state: State) -> RefCell<State> { COUNT.set(0); RefCell::new(state) } }
pub fn impostor() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| Rc::new(Decoy::new(State::seeded()))).clone())
}
pub fn location() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(State::located()))).clone())
}
pub fn generic_factory() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(State::generic::<9>()))).clone())
}
pub fn sibling() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| {
        COUNT.set(0);
        Rc::new(RefCell::new(State::seeded()))
    }).clone())
}
pub fn writable() -> i32 { acquire().borrow_mut().age }
pub fn ignored() { acquire(); }
pub fn intervening() -> bool { acquire().borrow().age == years() }
pub fn owned() -> Vec<u8> { acquire().borrow().bytes.clone() }
pub fn two_fields() -> bool { acquire().borrow().age == alternate().borrow().age }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("acquire", "alternate", "years", "other", "flag", "numeric",
                     "tagged", "inner", "outer", "checked"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("impostor", "location", "generic_factory", "sibling", "writable",
                     "ignored", "intervening", "owned", "two_fields"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        seeded, = functions["acquire"]["needs"]
        alternate, = functions["alternate"]["needs"]
        self.assertNotEqual(seeded, alternate)
        key = re.fullmatch(r"BaThreadInit\d+_\d+_Key(\d+)", seeded)[1]
        self.assertTrue(alternate.endswith("Key" + key))
        bridge = r"""
namespace baport
extern service Host { fn op(mode: i32, ticket: u64) -> i64 = "op" }
layer Age: BaThreadField0KeyKEY needs { Host } {
    fn read_age(move owner: BaOpaqueThreadOwnerKEY) -> Option<i32> {
        let BaOpaqueThreadOwnerKEY { ticket: id } = move owner
        let result = Host.op(5, id)
        if result == 4294967296i64 { .None } else { .Some(result.to_i32()) }
    }
}
layer DebugFlag: BaThreadField1KeyKEY needs { Host } {
    fn read_debug(move owner: BaOpaqueThreadOwnerKEY) -> Option<bool> {
        let BaOpaqueThreadOwnerKEY { ticket: id } = move owner
        let result = Host.op(6, id)
        if result == 4294967296i64 { .None } else { .Some(result != 0i64) }
    }
}
"""
        for service, method, op in [(seeded, "seeded", 1), (alternate, "default", 2)]:
            bridge += f"""
layer Init{op}: {service} needs {{ Host }} {{
    fn borrow_mut() -> bool {{
        let result = Host.op(0, 0u64)
        assert result >= 0i64
        result == 1i64
    }}
    fn insert_rc_cell_{method}() -> bool {{ Host.op({op}, 0u64) == 1i64 }}
    fn retain() -> BaOpaqueThreadOwnerKEY {{
        BaOpaqueThreadOwnerKEY {{ ticket: Host.op(3, 0u64).to_u64() }}
    }}
    fn release() {{ assert Host.op(4, 0u64) == 0i64 }}
}}
"""
        bridge += r"""
@export("project")
pub fn project(mode: i32) -> i32 {
    provide { Host } {
        provide { Age, DebugFlag, Init1, Init2 } {
            if mode == 0 { return years() }
            if mode == 1 { return other() }
            if mode == 2 { return if flag() { 1 } else { 0 } }
            if mode == 3 { return numeric().to_i32() }
            if mode == 4 { return tagged<u8>(move 255u8) }
            if mode == 5 { return SPECIAL(255u8) }
            if mode == 6 { return outer(255u8) }
            checked(if mode == 7 { 0u8 } else { 1u8 }) catch {
                BaError0 { value: error } => error.to_i32()
            }
        }
    }
}
"""
        self.run_owner_host(source, bridge.replace("KEY", key).replace("SPECIAL", instance["name"]),
                            "rc_field_host.rs", ["project", "op"])

    def test_exclusive_rc_dispatch(self):
        source = r"""
use std::{rc::Rc, cell::RefCell};
pub struct Wrapper(Rc<RefCell<Inner>>);
pub struct Inner { count: i32, bytes: Vec<u8> }
pub enum Error { Zero(&'static str), Negative(i32) }
impl Inner {
    fn adjust(&mut self, delta: i32, data: &mut [u8]) -> Result<i32, Error> {
        self.count += delta;
        self.bytes.extend_from_slice(data);
        data[0] = self.count as u8;
        if delta == -2 { panic!("after mutation") }
        if delta < 0 { return Err(Error::Negative(self.count)) }
        if delta == 0 { return Err(Error::Zero("null")) }
        Ok(self.count)
    }
    fn clear(&mut self) { self.count = 0 }
    #[track_caller]
    fn location(&mut self) -> u32 { std::panic::Location::caller().line() }
    fn owned(&mut self, v: Vec<u8>) { self.bytes = v; }
    fn generic<const N: i32>(&mut self) -> i32 { self.count + N }
}
pub fn plain(w: &mut Wrapper, n: i32, data: &mut [u8]) -> Result<i32, Error> {
    w.0.borrow_mut().adjust(n, data)
}
pub fn tagged<T: Copy>(w: &mut Wrapper, n: i32, data: &mut [u8], _tag: T) -> Result<i32, Error> {
    w.0.borrow_mut().adjust(n, data)
}
pub fn middle(w: &mut Wrapper, n: i32, data: &mut [u8], t: u8) -> Result<i32, Error> {
    tagged(w, n, data, t)
}
pub fn outer(w: &mut Wrapper, n: i32, data: &mut [u8], t: u8) -> Result<i32, Error> {
    middle(w, n, data, t)
}
pub fn recover(w: &mut Wrapper, data: &mut [u8], n: i32) -> i32 {
    w.0.borrow_mut().adjust(n, data).unwrap_or(177)
}
pub fn ignore(w: &mut Wrapper, data: &mut [u8], n: i32) {
    let _ = w.0.borrow_mut().adjust(n, data);
}
pub fn eager(w: &mut Wrapper, data: &mut [u8], n: i32) -> i32 {
    w.0.borrow_mut().adjust(n, data).unwrap_or(w.0.borrow().count)
}
struct Mortal;
impl Drop for Mortal { fn drop(&mut self) { panic!("drop"); } }
impl Inner { fn checked(&mut self) -> Result<i32, Mortal> { Err(Mortal) } }
pub fn dropping(w: &mut Wrapper) { let _ = w.0.borrow_mut().checked(); }
pub fn located(w: &mut Wrapper) -> u32 { w.0.borrow_mut().location() }
pub fn generic(w: &mut Wrapper) -> i32 { w.0.borrow_mut().generic::<7>() }
pub fn owned(w: &mut Wrapper, v: Vec<u8>) { w.0.borrow_mut().owned(v) }
pub fn side(w: &mut Wrapper) { w.0.borrow_mut().clear(); w.0.borrow_mut().clear() }
pub fn arg(w: &mut Wrapper, data: &mut [u8]) -> Result<i32, Error> {
    w.0.borrow_mut().adjust({ w.0.borrow_mut().clear(); 1 }, data)
}
pub fn conditional(w: &mut Wrapper, run: bool) { if run { w.0.borrow_mut().clear() } }
pub fn different(w: &mut Wrapper, b: &mut Wrapper, n: i32, data: &mut [u8]) -> Result<i32, Error> {
    if n == 7 { plain(w, n, data) } else { plain(b, n, data) }
}
struct Pair(Rc<RefCell<Inner>>, Rc<RefCell<Inner>>);
fn ambiguous(w: &mut Pair) { w.1.borrow_mut().clear() }
trait Fake { fn clear(&mut self); }
impl Fake for std::cell::RefMut<'_, Inner> { fn clear(&mut self) { self.count = 9; } }
pub fn shadowed(w: &mut Wrapper) { w.0.borrow_mut().clear() }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("plain", "tagged", "middle", "outer", "recover", "ignore"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["needs"], functions["plain"]["needs"])
        for name in ("located", "generic", "owned", "side", "arg", "conditional",
                     "different", "ambiguous", "shadowed", "eager", "dropping"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        loan, operation = sorted(functions["plain"]["needs"])
        key = re.fullmatch(r"BaRcLoan(\d+)", loan)[1]
        bridge = r"""
namespace baport
extern service Host {
    fn take(token: u64) -> u64 = "acquire_guard"
    fn invoke(id: u64, delta: i32, a: u8, b: u8, c: u8) -> i64 = "execute"
    fn release(id: u64) -> i32 = "release_guard"
}
layer Loan: BaRcLoanKEY needs { Host } {
    fn borrow_mut(token: u64) -> Option<u64> {
        let id = Host.take(token)
        if id == 0u64 { .None } else { .Some(id) }
    }
    fn release(guard: u64) { assert Host.release(guard) == 1 }
}
layer Adjust: OPERATION needs { Host } {
    fn call_adjust(guard: u64, delta: i32, mut bytes: [u8]) -> Option<std.Result<i32, Error>> {
        let result = Host.invoke(guard, delta, bytes[0], bytes[1], bytes[2])
        bytes[0] = (result % 256i64).to_u8()
        let tag = result / 256i64
        if tag == 3i64 { return .None }
        if tag == 2i64 { return .Some(.Err(Error.Zero { field0: "null" })) }
        let count = bytes[0].to_i32()
        if tag == 1i64 { return .Some(.Err(Error.Negative { field0: count })) }
        .Some(.Ok(count))
    }
}
@export("dispatch")
pub fn dispatch(mode: i32, n: i32) -> i32 {
    let w = BaOpaqueRcReceiverKEY { token: 72 }
    let data: [u8; 3] = [1u8, 0u8, 255u8]
    provide { Host } {
        provide { Loan, Adjust } {
            let result = try {
                if mode == 0 { plain(mut w, n, mut data)? }
                else if mode == 1 { tagged<u8>(mut w, n, mut data, move 9u8)? }
                else if mode == 2 { SPECIAL(mut w, n, mut data, 9u8)? }
                else if mode == 4 { recover(mut w, mut data, n) }
                else if mode == 5 { ignore(mut w, mut data, n); 0 }
                else { outer(mut w, n, mut data, 9u8)? }
            } catch {
                BaError0 { value: error } => match error {
                    .Zero { field0: text } => { assert text == "null"; 1024 },
                    .Negative { field0: value } => value + 512
                }
            }
            assert data[1] == 0u8 && data[2] == 255u8
            result * 256 + data[0].to_i32()
        }
    }
}
"""
        bridge = bridge.replace("KEY", key).replace("OPERATION", operation).replace("SPECIAL", instance["name"])
        self.run_owner_host(source, bridge, "rc_dispatch_host.rs",
                            ["dispatch", "acquire_guard", "execute", "release_guard"])

    def test_optional_box_dispatch(self):
        self.check_box_dispatch(workspace=False)

    def test_workspace_box_dispatch(self):
        self.check_box_dispatch(workspace=True)

    def check_box_dispatch(self, workspace):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
pub struct Machine { pub inner: Option<Box<Engine>>, pub index: i32 }
pub struct Engine { log: Rc<RefCell<Vec<i32>>>, count: i32 }
pub enum Problem { Absent(&'static str), Bad(i32) }
impl Engine {
    pub fn step(&mut self, n: i32, buf: &mut [u8]) -> i32 {
        self.count += n;
        buf[0] = self.count as u8;
        self.log.borrow_mut().push(n);
        if n == 13 { panic!("step"); }
        self.count
    }
    pub fn add(&mut self, n: i32) { self.count += n; }
    pub fn process(&mut self, count: i32, data: &[u8]) { self.count += count + data[0] as i32; }
    #[track_caller] pub fn location(&mut self) -> u32 { std::panic::Location::caller().line() }
    pub fn generic<const N: i32>(&mut self) -> i32 { self.count + N }
    pub fn bytes(&mut self) -> &mut i32 { &mut self.count }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.log.borrow_mut().push(200 + self.count);
        if self.count == 77 { panic!("drop") }
    }
}
pub fn present(w: &Machine) -> bool { w.inner.is_some() }
pub fn reset(w: &mut Machine) { w.inner = None; }
pub fn tagged<T: Copy>(w: &mut Machine, n: i32, buf: &mut [u8], _tag: T) -> Result<i32, Problem> {
    let e = match w.inner.as_deref_mut() {
        Some(ptr) => ptr,
        None => return Err(Problem::Absent("missing")),
    };
    Ok(e.step(n, buf))
}
pub fn middle(w: &mut Machine, n: i32, buf: &mut [u8], tag: u8) -> Result<i32, Problem> {
    tagged(w, n, buf, tag)
}
pub fn outer(w: &mut Machine, n: i32, buf: &mut [u8], tag: u8) -> Result<i32, Problem> {
    middle(w, n, buf, tag)
}
pub fn load(w: &mut Machine, n: i32) -> Result<(), Problem> {
    let Some(x) = w.inner.as_deref_mut() else { return Err(Problem::Bad(n)) };
    x.add(n);
    Ok(())
}
pub fn process(w: &mut Machine, bytes: &[u8]) {
    if let Some(p) = w.inner.as_deref_mut() { p.process((bytes.len() / 3) as i32, bytes); }
}
pub fn fallback(w: &mut Machine, n: i32, buf: &mut [u8]) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return -7; };
    e.step(n, buf)
}
pub fn reference(w: &mut Machine) -> &mut i32 {
    let Some(e) = w.inner.as_deref_mut() else { panic!() };
    e.bytes()
}
pub fn generic(w: &mut Machine) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    e.generic::<9>()
}
pub fn tracked(w: &mut Machine) -> u32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    e.location()
}
pub fn fake(w: &mut Machine, flag: bool, buf: &mut [u8]) -> i32 {
    let e = match w.inner.as_deref_mut() {
        Some(ptr) if flag => ptr,
        _ => return 0,
    };
    e.step(1, buf)
}
pub fn effect(w: &mut Machine, data: &mut [u8]) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    e.step({w.index += 3; 9}, data)
}
pub fn alias(w: &mut Machine, data: &mut [u8]) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    let other = e;
    other.step(2, data)
}
pub fn blocked(w: &mut Machine, data: &mut [u8]) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { w.index += 1; return 0 };
    e.step(2, data)
}
pub fn wrong(w: &mut Machine, other: &mut Machine, data: &mut [u8]) -> i32 {
    if w.index < 0 { fallback(other, 3, data) } else { fallback(w, 4, data) }
}
pub struct Proxy(Engine);
impl std::ops::Deref for Proxy {
    type Target = Engine;
    fn deref(&self) -> &Engine { &self.0 }
}
impl std::ops::DerefMut for Proxy {
    fn deref_mut(&mut self) -> &mut Engine { self.0.add(13); &mut self.0 }
}
pub struct Wrapped { pub inner: Option<Box<Proxy>>, pub id: i32 }
pub fn indirect(w: &mut Wrapped, data: &mut [u8]) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    e.step(2, data)
}
pub trait Fake { fn alternate(&mut self) -> i32; }
impl Fake for Engine { fn alternate(&mut self) -> i32 { 10 } }
pub fn via_trait(w: &mut Machine) -> i32 {
    let Some(e) = w.inner.as_deref_mut() else { return 0 };
    e.alternate()
}
"""
        if workspace:
            report = self.box_workspace(source)
            names = ["ba_mid.relay", "ba_top.outer", "ba_mid.concrete"]
            rejected = ["ba_mid.side", "ba_mid.alternate", "ba_mid.tracked", "ba_mid.substitute"]
            generic = "relay"
            prefix = "ba_low."
        else:
            report = self.translate(source)
            names = ["tagged", "middle", "outer"]
            rejected = []
            generic = "tagged"
            prefix = ""
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("present", "reset", "load", "process", "fallback"):
            self.assertIsNone(functions[prefix + name]["todo"], name)
        for name in ("reference", "generic", "tracked", "fake", "effect", "via_trait",
                     "alias", "blocked", "wrong", "indirect"):
            self.assertTrue(functions[prefix + name]["todo"], name)
        for name in rejected:
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == generic]
        self.assertIsNone(instance["todo"])
        state, = functions[prefix + "present"]["needs"]
        field = state.removesuffix("State")
        operation, = set(functions[prefix + "tagged"]["needs"]) - {state}
        for name in names + [prefix + "fallback"]:
            self.assertIsNone(functions[name]["todo"], name)
            qualifier = "" if name.startswith(prefix) else prefix
            self.assertEqual(set(functions[name]["needs"]), {qualifier + state, qualifier + operation})
        if workspace:
            field = prefix + field
            operation = prefix + operation
            method, = [f for f in report["functions"] if f["rust"].endswith("::submit")]
            self.assertIsNone(method["todo"], method)
            self.assertIn("ba_low.Machine_apply", method["calls"])
            self.assertIn("ba_mid.concrete", functions["ba_top.outer"]["calls"])
        bridge = r"""
namespace baport
extern service Host {
    fn check_slot(token: u64) -> i32 = "has_engine"
    fn clear_slot(token: u64) -> i32 = "clear_engine"
    fn invoke(token: u64, n: i32, a: u8, b: u8) -> i64 = "step_engine"
}
layer CheckBox: FIELDState needs { Host } {
    fn present(token: u64) -> bool { Host.check_slot(token) == 1 }
}
layer ClearBox: FIELDReset needs { Host } {
    fn clear(token: u64) -> bool { Host.clear_slot(token) == 1 }
}
layer StepBox: OPERATION needs { Host } {
    fn run(token: u64, n: i32, mut bytes: [u8]) -> Option<i32> {
        let result = Host.invoke(token, n, bytes[0], bytes[1])
        bytes[0] = (result % 256i64).to_u8()
        let value = (result / 256i64).to_i32()
        if value == 9999 { .None } else { .Some(value) }
    }
}
@export("boxed")
pub fn boxed(token: u64, mode: i32, n: i32) -> i32 {
    let w = FIELD { token: token }
    let bytes: [u8; 2] = [128u8, 0u8]
    provide { Host } {
        provide { CheckBox, ClearBox, StepBox } {
            if mode == 4 { if PRESENT(w) { 1 } else { 0 } }
            else if mode == 5 { RESET(mut w); 0 }
            else {
                let value: i32 = try {
                    if mode == 0 { GENERIC<u8>(mut w, n, mut bytes, move 9u8)? }
                    else if mode == 1 { SPECIAL(mut w, n, mut bytes, 9u8)? }
                    else if mode == 2 { OUTER(mut w, n, mut bytes, 9u8)? }
                    else { FALLBACK(mut w, n, mut bytes) }
                } catch {
                    HANDLERS
                }
                assert bytes[1] == 0u8
                value * 256 + bytes[0].to_i32()
            }
        }
    }
}
"""
        handler = r"""ERROR { value: problem } => match problem {
                        .Absent { field0: text } => { assert text == "missing"; -8 },
                        _ => { assert false }
                    }"""
        errors = ["ba_mid.BaError0", "ba_top.BaError0"] if workspace else ["BaError0"]
        symbols = {
            "FIELD": field,
            "OPERATION": operation,
            "SPECIAL": instance["name"],
            "GENERIC": names[0],
            "OUTER": "ba_top.outer" if workspace else "outer",
            "FALLBACK": method["name"] if workspace else "fallback",
            "PRESENT": "ba_top.present" if workspace else "present",
            "RESET": "ba_mid.reset" if workspace else "reset",
            "HANDLERS": "\n".join(handler.replace("ERROR", name) for name in errors),
        }
        for placeholder, value in symbols.items():
            bridge = bridge.replace(placeholder, value)
        self.run_owner_host(source, bridge, "box_dispatch_host.rs",
                            ["boxed", "has_engine", "clear_engine", "step_engine"])

    def box_workspace(self, source):
        low = source + r"""
impl Machine {
    pub fn apply(&mut self, n: i32, buf: &mut [u8]) -> i32 {
        fallback(self, n, buf)
    }
    pub fn checked(&mut self, n: i32, buf: &mut [u8]) -> Result<i32, Problem> {
        middle(self, n, buf, 9u8)
    }
}
"""
        mid = r"""
pub use renamed::{Machine, Problem};
pub trait Control { fn submit(&mut self, n: i32, buf: &mut [u8]) -> i32; }
impl Control for Machine {
    fn submit(&mut self, n: i32, buf: &mut [u8]) -> i32 {
        Machine::apply(self, n, buf)
    }
}
pub fn relay<T: Copy>(w: &mut Machine, n: i32, buf: &mut [u8], _tag: T) -> Result<i32, Problem> {
    w.checked(n, buf)
}
pub fn concrete(w: &mut Machine, n: i32, buf: &mut [u8], tag: u8) -> Result<i32, Problem> {
    relay(w, n, buf, tag)
}
pub fn present(w: &Machine) -> bool { renamed::present(w) }
pub fn reset(w: &mut Machine) { renamed::reset(w) }
pub fn side(w: &mut Machine, b: &mut [u8]) -> i32 { w.apply({println!("side"); 1}, b) }
pub fn alternate(w: &mut Machine, n: i32, b: &mut [u8]) -> i32 { w.submit(n, b) }
#[track_caller]
pub fn tracked(w: &mut Machine, n: i32, b: &mut [u8]) -> i32 { w.apply(n, b) }
pub fn substitute(_: &mut Machine, other: &mut Machine, b: &mut [u8]) -> i32 { other.apply(1, b) }
"""
        top = r"""
use mid::{Machine, Problem};
pub fn outer(w: &mut Machine, n: i32, buf: &mut [u8], tag: u8) -> Result<i32, Problem> {
    mid::concrete(w, n, buf, tag)
}
pub fn present(w: &Machine) -> bool { mid::present(w) }
"""
        return self.three_crates(low, mid, top)

    def test_temporary_rc_method_workspace(self):
        low = r"""
use std::{cell::{Cell, RefCell}, rc::Rc};
type Handle = Rc<RefCell<Model>>;
pub struct Meter { pub number: i32 }
pub struct Model {
    pub id: i32,
    pub left: Meter,
    pub right: Meter,
}
thread_local! {
    static SLOT: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static ACTION: Cell<i32> = const { Cell::new(0) };
    static LOG: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}
impl Model {
    fn new() -> Self {
        LOG.with_borrow_mut(|l| l.push(100));
        SLOT.with(|s| assert!(s.try_borrow().is_err()));
        assert_ne!(ACTION.get(), 1);
        Self { id: 11, left: Meter { number: -7 }, right: Meter { number: 18 } }
    }
    pub fn read(&self) -> i32 { inspect(self.id) }
    #[track_caller]
    pub fn located(&self) -> i32 { 9 }
    pub fn generic<const N: i32>(&self) -> i32 { N }
}
impl Drop for Model {
    fn drop(&mut self) {
        LOG.with_borrow_mut(|l| l.push(-self.id));
        assert_ne!(ACTION.get(), 6);
    }
}
impl Meter {
    pub fn read(&self) -> i32 { inspect(self.number) }
}
fn inspect(n: i32) -> i32 {
    let item = SLOT.with_borrow(|s| s.clone().unwrap());
    assert!(item.try_borrow_mut().is_err());
    LOG.with_borrow_mut(|l| l.extend([n, Rc::strong_count(&item) as i32]));
    if ACTION.get() >= 3 {
        drop(SLOT.replace(Some(Rc::new(RefCell::new(Model {
            id: 91, left: Meter { number: 55 }, right: Meter { number: 51 },
        })))));
    }
    assert_ne!(ACTION.get(), 4);
    n
}
pub fn acquire() -> Handle {
    SLOT.with(|s| s.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(Model::new()))).clone())
}
pub fn local() -> i32 { acquire().borrow().read() }
"""
        mid = r"""
pub use renamed::acquire as load;
pub fn count() -> i32 { load().borrow().id }
pub fn read() -> i32 { load().borrow().read() }
pub fn left() -> i32 { load().borrow().left.read() }
pub fn right() -> i32 { load().borrow().right.read() }
pub fn wider() -> f64 { load().borrow().read() as f64 }
pub fn compare() -> bool { load().borrow().left.read() != 8 }
pub fn tagged<T: Copy>(_t: T) -> i32 { load().borrow().right.read() }
pub fn inner() -> i32 { tagged(255u8) }
pub fn both() -> i32 { load().borrow().read() + read() }
pub fn located() -> i32 { load().borrow().located() }
pub fn generic() -> i32 { load().borrow().generic::<12>() }
pub fn write() -> i32 { load().borrow_mut().read() }
pub fn ignored() { load(); }
pub fn altered() -> i32 { load().borrow().left.read() + load().borrow().right.read() }
pub fn replaced() -> i32 { load().borrow().left.read() + { drop(load()); 4 } }
pub fn impure() -> i32 { println!("called"); load().borrow().read() }
"""
        top = r"""
pub fn outer() -> i32 { mid::inner() }
pub fn again() -> i32 { mid::load().borrow().read() }
pub fn conditional(skip: bool) -> i32 {
    if skip { return -88; }
    outer()
}
"""
        report = self.three_crates(low, mid, top)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("both", "located", "generic", "write", "ignored", "altered", "replaced", "impure"):
            self.assertTrue(functions["ba_mid." + name]["todo"], name)
        init, = functions["ba_low.acquire"]["needs"]
        ticket = "ba_low.BaOpaqueThreadOwner" + init.split("Key")[1]
        bridge = r"""
namespace ba_low
extern service Host { fn op(mode: i32, ticket: u64) -> i64 = "op" }
layer Init: ba_low.INIT needs { Host } {
    fn borrow_mut() -> bool {
        let step = Host.op(0, 0)
        assert step >= 0
        step == 1
    }
    fn insert_rc_cell_new() -> bool { Host.op(1, 0) == 1 }
    fn retain() -> TICKET { TICKET { ticket: Host.op(2, 0).to_u64() } }
    fn release() { assert Host.op(3, 0) == 0 }
}
"""
        providers = ["Init"]
        for i, (name, method, mode) in enumerate([
            ("ba_low.local", "invoke_read", 4), ("ba_mid.count", "read_id", 5),
            ("ba_mid.read", "invoke_read", 4), ("ba_mid.left", "invoke_read", 6),
            ("ba_mid.right", "invoke_read", 7), ("ba_top.again", "invoke_read", 4),
        ]):
            function = functions[name]
            self.assertIsNone(function["todo"], (name, function["todo"]))
            service, = [s for s in function["needs"] if "ThreadInit" not in s]
            providers.append(f"Call{i}")
            bridge += f"""
layer Call{i}: {name.split('.')[0]}.{service} needs {{ Host }} {{
    fn {method}(move owner: TICKET) -> Option<i32> {{
        let TICKET {{ ticket: id }} = move owner
        let result = Host.op({mode}, id)
        if result == 4294967296i64 {{ .None }} else {{ .Some(result.to_i32()) }}
    }}
}}
"""
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        self.assertIsNone(functions["ba_mid.wider"]["todo"])
        self.assertIsNone(functions["ba_top.outer"]["todo"])
        bridge += r"""
@export("project")
pub fn project(mode: i32) -> i32 {
    provide { Host } {
        provide { PROVIDERS } {
            if mode == 0 { return ba_low.local() }
            if mode == 1 { return ba_mid.count() }
            if mode == 2 { return ba_mid.read() }
            if mode == 3 { return ba_mid.left() }
            if mode == 4 { return ba_mid.right() }
            if mode == 5 { return ba_mid.wider().to_i32() }
            if mode == 6 { return ba_mid.tagged<u8>(move 255u8) }
            if mode == 7 { return SPECIAL(255u8) }
            if mode == 8 { return ba_top.outer() }
            if mode == 9 { return ba_top.again() }
            if mode == 12 { return if ba_mid.compare() { 1 } else { 0 } }
            ba_top.conditional(mode == 10)
        }
    }
}
"""
        bridge = bridge.replace("PROVIDERS", ", ".join(providers)).replace("TICKET", ticket)
        bridge = bridge.replace("INIT", init).replace("SPECIAL", instance["name"])
        source = low + "mod mid { " + mid.replace("renamed::", "crate::") + " }\n"
        source += "mod top { use crate::mid; " + top + " }\n"
        self.run_owner_host(source, bridge, "thread_method_host.rs", ["op", "project"])

    def three_crates(self, low, mid, top):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[workspace]\nmembers = ["low", "mid", "top"]\nresolver = "2"\n')
        for name, code, dependency in [
            ("low", low, ""),
            ("mid", mid, 'renamed = { path = "../low", package = "low" }'),
            ("top", top, 'mid = { path = "../mid" }'),
        ]:
            package = self.root / name
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\n'
                f'[dependencies]\n{dependency}\n'
            )
            (package / "src/lib.rs").write_text(code)
        subprocess.run([*CLI, "--workspace", manifest, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_optional_virtual_dispatch(self):
        source = r"""
#![allow(dead_code)]
use std::{rc::Rc, cell::RefCell};
pub trait Hook {
    fn run(&self, node: &Node, ctx: &mut Ctx, x: i32, y: i32) -> i32;
    fn notify(&self, node: &Node, ctx: &mut Ctx) { node.notify_base(ctx) }
    fn default_run(&self, node: &Node, ctx: &mut Ctx, x:i32, y:i32) -> i32 {
        node.base(ctx, y, x)
    }
    fn effectful(&self, node: &Node, ctx: &mut Ctx) {
        node.log.borrow_mut().push(44);
        node.notify_base(ctx)
    }
    fn caller(&self, node: &Node, ctx: &mut Ctx) { node.tracked_base(ctx) }
    #[track_caller]
    fn tracked(&self, node: &Node, ctx: &mut Ctx) -> i32;
}
pub struct Ctx { data: Rc<RefCell<Vec<u8>>>, n: i32 }
impl Drop for Ctx {
    fn drop(&mut self) { self.data.borrow_mut().push(0xfd); }
}
pub struct Node { id: i32, slot: Option<Box<dyn Hook>>, log: Rc<RefCell<Vec<u8>>> }
impl Node {
    pub fn callback(&self) -> Option<&dyn Hook> { self.slot.as_deref() }
    pub fn base(&self, ctx: &mut Ctx, x: i32, y: i32) -> i32 {
        ctx.n += x;
        self.log.borrow_mut().push(y as u8);
        if x == 9 { panic!("base") }
        self.id + ctx.n
    }
    pub fn notify_base(&self, ctx: &mut Ctx) { ctx.data.borrow_mut().push(7); }
    pub fn fallback(&self, ctx: &mut Ctx) -> i32 { ctx.n }
    #[track_caller]
    pub fn tracked_base(&self, ctx: &mut Ctx) { ctx.data.borrow_mut().push(100); }
    pub fn route(&self, ctx: &mut Ctx, x:i32, y:i32) -> i32 {
        match &self.slot {
            Some(hook) => hook.run(self, ctx, x, y),
            None => self.base(ctx, x, y),
        }
    }
    pub fn show(&self, ctx: &mut Ctx) {
        match &self.slot {
            Some(hook) => hook.notify(self, ctx),
            None => self.notify_base(ctx),
        }
    }
}
pub fn select<T: Copy>(node: &Node, ctx: &mut Ctx, x:i32, y:i32, _tag:T) -> i32 {
    match x {
        1 => node.route(ctx, x, y),
        5 => 55,
        9 => { node.notify_base(ctx); node.route(ctx, y, x) }
        _ => node.route(ctx, y, x),
    }
}
pub fn relay(node: &Node, ctx: &mut Ctx, x:i32, y:i32, tag:u8) -> i32 {
    select(node, ctx, x, y, tag)
}
pub fn top(node: &Node, ctx: &mut Ctx, x:i32, y:i32, tag:u8) -> i32 {
    relay(node, ctx, x, y, tag)
}
pub fn mixed(node: &Node, ctx: &mut Ctx, x:i32, y:i32) -> i32 {
    let value = node.route(ctx, x, y);
    node.log.borrow_mut().push(42);
    value
}
pub fn indirect(node: &Node, ctx: &mut Ctx, x:i32, y:i32) -> i32 {
    let alias = node;
    if x > 0 { node.route(ctx, x, y) } else { alias.route(ctx, y, x) }
}
pub fn tagged<T: Copy>(node: &Node, ctx: &mut Ctx, x: i32, y: i32, _tag: T) -> i32 {
    match &node.slot {
        Some(hook) => hook.run(node, ctx, y, x),
        None => node.base(ctx, x, y),
    }
}
pub fn middle(node: &Node, ctx: &mut Ctx, x: i32, y: i32, tag: u8) -> i32 {
    tagged(node, ctx, x, y, tag)
}
pub fn outer(node: &Node, ctx: &mut Ctx, x: i32, y: i32, tag: u8) -> i32 {
    middle(node, ctx, x, y, tag)
}
pub fn tracked(node: &Node, ctx: &mut Ctx) -> i32 {
    match &node.slot {
        Some(hook) => hook.tracked(node, ctx),
        None => node.fallback(ctx),
    }
}
pub fn guarded(node: &Node, ctx: &mut Ctx, x: i32, y: i32) -> i32 {
    match &node.slot {
        Some(hook) if x != 0 => hook.run(node, ctx, x, y),
        _ => node.base(ctx, x, y),
    }
}
pub fn effect(node: &Node, ctx: &mut Ctx, x: i32, y: i32) -> i32 {
    match &node.slot {
        Some(hook) => hook.run(node, ctx, {node.log.borrow_mut().push(6); x}, y),
        None => node.base(ctx, x, y),
    }
}
pub fn wrong(node: &Node, ctx: &mut Ctx, other: &Node, x: i32, y: i32) -> i32 {
    match &node.slot {
        Some(hook) => hook.run(other, ctx, x, y),
        None => node.base(ctx, x, y),
    }
}
pub fn wrong_context(node: &Node, ctx: &mut Ctx, other: &mut Ctx, x: i32, y: i32) -> i32 {
    match &node.slot {
        Some(hook) => hook.run(node, ctx, x, y),
        None => node.base(other, x, y),
    }
}
pub fn other_owner(node: &Node, ctx: &mut Ctx, other: &Node, x: i32, y: i32, tag: u8) -> i32 {
    outer(other, ctx, x, y, tag)
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("tagged", "middle", "outer", "Node_show"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["mut_params"], [1])
        for name in ("tracked", "guarded", "effect", "wrong", "wrong_context", "other_owner"):
            self.assertTrue(functions[name]["todo"], name)
        for name in ("notify", "default_run"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["mut_params"], [2])
        for name in ("select", "relay", "top", "Node_route"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["mut_params"], [1])
        for name in ("indirect", "mixed", "caller", "effectful"):
            self.assertTrue(functions[name]["todo"], name)
        selection, = [f for f in report["instances"] if f["rust"] == "select"]
        self.assertIsNone(selection["todo"])
        self.assertEqual(selection["needs"], functions["top"]["needs"])
        self.assertEqual(set(selection["needs"]), set(functions["notify"]["needs"] + functions["Node_route"]["needs"]))
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        invoke, = functions["tagged"]["needs"]
        notify, = functions["Node_show"]["needs"]
        code = (self.port / "port.blood").read_text()
        owner = re.search(r"pub struct (BaHookOwner\d+)", code)[1]
        context = re.search(r"pub struct (BaHookContext\d+_\d+)", code)[1]
        bridge = r"""
namespace baport
extern service Host {
    fn check_slot(owner: u64) -> i32 = "has_hook"
    fn execute(owner: u64, context: u64, arm: i32, x: i32, y: i32) -> i32 = "invoke_hook"
}
layer Number: INVOKE needs { Host } {
    fn present(owner: u64) -> bool { Host.check_slot(owner) == 1 }
    fn invoke(owner: u64, context: u64, x: i32, y: i32) -> Option<i32> {
        let value = Host.execute(owner, context, 1, x, y)
        if value == -1000 { .None } else { .Some(value) }
    }
    fn fallback(owner: u64, context: u64, x: i32, y: i32) -> Option<i32> {
        let value = Host.execute(owner, context, 0, x, y)
        if value == -1000 { .None } else { .Some(value) }
    }
}
layer Notify: NOTIFY needs { Host } {
    fn present(owner: u64) -> bool { Host.check_slot(owner) == 1 }
    fn invoke(owner: u64, context: u64) -> Option<()> {
        if Host.execute(owner, context, 3, 0, 0) == -1000 { .None } else { .Some(()) }
    }
    fn fallback(owner: u64, context: u64) -> Option<()> {
        if Host.execute(owner, context, 2, 0, 0) == -1000 { .None } else { .Some(()) }
    }
}
struct DefaultHook {}
impl BaTrait_Hook for DefaultHook {}
layer Direct: DIRECT needs { Host } {
    fn invoke(owner:u64, context:u64) -> Option<()> {
        if Host.execute(owner, context, 4, 0, 0) == -1000 { .None } else { .Some(()) }
    }
}
layer Base: DEFAULT_RUN needs { Host } {
    fn invoke(owner:u64, context:u64, x:i32, y:i32) -> Option<i32> {
        let value = Host.execute(owner, context, 6, x, y)
        if value == -1000 { .None } else { .Some(value) }
    }
}
@export("route")
pub fn route(owner: u64, context: u64, mode: i32, x: i32, y: i32) -> i32 {
    let node = OWNER { token: owner }
    let ctx = CONTEXT { token: context }
    provide { Host } {
        provide { Number, Notify, Direct, Base } {
            if mode == 0 { tagged<u8>(node, mut ctx, x, y, move 2u8) }
            else if mode == 1 { SPECIAL(node, mut ctx, x, y, 2u8) }
            else if mode == 2 { outer(node, mut ctx, x, y, 2u8) }
            else if mode == 3 { Node_show(node, mut ctx); 0 }
            else if mode == 4 { select<u8>(node, mut ctx, x, y, move 2u8) }
            else if mode == 5 { SELECTED(node, mut ctx, x, y, 2u8) }
            else if mode == 6 { relay(node, mut ctx, x, y, 2u8) }
            else if mode == 7 { top(node, mut ctx, x, y, 2u8) }
            else if mode == 8 { notify<DefaultHook>(DefaultHook {}, node, mut ctx); 0 }
            else { default_run<DefaultHook>(DefaultHook {}, node, mut ctx, x, y) }
        }
    }
}
"""
        bridge = bridge.replace("OWNER", owner).replace("CONTEXT", context)
        bridge = bridge.replace("INVOKE", invoke).replace("NOTIFY", notify).replace("SPECIAL", instance["name"])
        bridge = bridge.replace("DIRECT", functions["notify"]["needs"][0])
        bridge = bridge.replace("DEFAULT_RUN", functions["default_run"]["needs"][0])
        bridge = bridge.replace("SELECTED", selection["name"])
        self.run_owner_host(source, bridge, "hook_dispatch_host.rs", ["route", "has_hook", "invoke_hook"])
        # A same-typed accessor with an observable effect cannot prove the projection.
        for invalid in (
            source.replace("self.slot.as_deref()", "self.log.borrow_mut().push(7); self.slot.as_deref()"),
            source.replace("slot: Option", "second: Option<Box<dyn Hook>>, slot: Option")
                  .replace("self.slot.as_deref()", "self.second.as_deref()"),
        ):
            report = self.translate(invalid)
            functions = {f["name"]: f for f in report["functions"]}
            for name in ("tagged", "middle", "outer", "Node_show"):
                self.assertTrue(functions[name]["todo"], name)

    def test_shared_write(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
type Events = Rc<RefCell<Vec<(u8, bool, bool)>>>;
pub struct Value {
    id: u8,
    trace: Events,
    cell: std::rc::Weak<RefCell<State>>,
    fail: bool,
}
impl Drop for Value {
    fn drop(&mut self) {
        let held = self.cell.upgrade().is_some_and(|c| c.try_borrow().is_err());
        self.trace
            .borrow_mut()
            .push((self.id, held, std::thread::panicking()));
        if self.fail {
            panic!("old value")
        }
    }
}
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Gear { Reverse = -1, Forward = 4 }
struct State {
    value: Option<Rc<Value>>,
    ready: bool,
    gear: Gear,
}
pub struct Store {
    first: Rc<RefCell<State>>,
    second: Rc<RefCell<State>>,
    cached: RefCell<Option<Rc<Value>>>,
}
impl Store {
    fn edit(&self) -> std::cell::RefMut<'_, State> { self.first.borrow_mut() }
    pub fn shift(&self, gear: Gear) { self.edit().gear = gear; }
    pub fn put(&self, v: Option<Rc<Value>>) { self.edit().value = v; }
    pub fn relay(&self, v: Option<Rc<Value>>) { self.put(v); }
    pub fn again(&self, v: Option<Rc<Value>>) { self.relay(v); }
    fn observed(&self) -> std::cell::RefMut<'_, State> {
        println!("edit");
        self.first.borrow_mut()
    }
}
pub fn observed(s: &Store, v: Option<Rc<Value>>) {
    s.observed().value = v;
}
pub fn tagged<T: Copy>(s: &Store, v: Option<Rc<Value>>, _tag: T) {
    s.first.borrow_mut().value = v;
}
pub fn middle(s: &Store, v: Option<Rc<Value>>) {
    tagged(s, v, 9u8)
}
pub fn outer(s: &Store, v: Option<Rc<Value>>) {
    middle(s, v);
}
pub fn replace(s: &Store, v: Rc<Value>) {
    s.second.borrow_mut().value = Some(v);
}
pub fn replace_all(s: &Store, v: Option<Rc<Value>>) {
    *s.cached.borrow_mut() = v;
}
pub fn mark(s: &Store) {
    s.first.borrow_mut().ready = true;
}
pub fn flag(s: &Store, v: bool) {
    s.second.borrow_mut().ready = v;
}
fn effect(s: &Store, v: Rc<Value>) {
    s.first.borrow_mut().value = Some(v.clone());
}
fn skip(s: &Store, v: Rc<Value>, b: bool) {
    if b {
        replace(s, v)
    }
}
fn changed(s: &Store, v: Option<Rc<Value>>) {
    middle(s, v.clone())
}
fn other(_s: &Store, t: &Store, v: Option<Rc<Value>>) {
    middle(t, v)
}
fn double(s: &Store, v: Option<Rc<Value>>) {
    s.first.borrow_mut().value = v;
    s.first.borrow_mut().ready = true;
}
fn discarded(s: &Store, v: Option<Rc<Value>>, extra: String) {
    drop(extra);
    middle(s, v)
}
fn indirect(s: &Store, v: Option<Rc<Value>>, f: fn(&Store, Option<Rc<Value>>)) {
    f(s, v)
}
struct Fake;
impl Fake {
    fn borrow_mut(&self) -> State {
        panic!("fake")
    }
}
struct Wrapper(Fake);
fn decoy(s: &Wrapper, v: Option<Rc<Value>>) {
    s.0.borrow_mut().value = v;
}
struct Proxy(Store);
impl std::ops::Deref for Proxy {
    type Target = Store;
    fn deref(&self) -> &Store {
        panic!("proxy")
    }
}
fn custom(p: &Proxy, v: Option<Rc<Value>>) {
    p.first.borrow_mut().value = v;
}
struct Borrowed<'a>(RefCell<&'a str>);
fn escaped<'a>(s: &Borrowed<'a>, v: &'a str) {
    *s.0.borrow_mut() = v;
}
trait Hook {}
impl Hook for Value {}
struct Callbacks {
    hook: RefCell<Option<Rc<dyn Hook>>>,
}
struct Panel(Rc<Callbacks>);
fn install(p: &Panel, callback: Rc<dyn Hook>) {
    *p.0.hook.borrow_mut() = Some(callback);
}
fn installed(p: &Panel) -> Option<Rc<dyn Hook>> {
    p.0.hook.borrow().clone()
}
fn coerce(p: &Panel, callback: Rc<Value>) {
    *p.0.hook.borrow_mut() = Some(callback);
}
struct Scoped<'a>(RefCell<Rc<dyn Hook + 'a>>);
fn retained<'a>(p: &Scoped<'a>, callback: Rc<dyn Hook + 'a>) {
    *p.0.borrow_mut() = callback;
}
struct Masked(Proxy);
fn hidden(s: &Masked, v: Option<Rc<Value>>) {
    s.0.first.borrow_mut().value = v;
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("tagged", "middle", "outer", "replace", "replace_all", "mark", "flag"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("Store_put", "Store_relay", "Store_again"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["needs"], functions["tagged"]["needs"])
        self.assertRegex(functions["install"]["needs"][0], r"^BaSharedWrite\w+Via\w+Wrap")
        self.assertRegex(functions["installed"]["needs"][0], r"^BaSharedRead\w+Via\w+Clone")
        for name in ("observed", "effect", "skip", "changed", "other", "double", "discarded",
                     "indirect", "decoy", "custom", "escaped", "coerce", "retained", "hidden"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        store = re.search(r"fn mark\(s: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn start_write(token: u64, op: i32, ticket: u64) -> i32 = "start_write"
    fn finish_write(token: u64) -> i32 = "finish_write"
}
"""]
        layers = []
        values = {}
        for op, name in enumerate(("tagged", "replace", "replace_all", "mark", "flag", "Store_shift")):
            service, = functions[name]["needs"]
            lease = service + "Lease"
            layer = f"Assign{op}"
            layers.append(layer)
            if op < 3:
                param = f"move value: {service}Value"
                take = f"let {service}Value {{ ticket: id }} = move value"
                values[name] = f"move {service}Value {{ ticket: 73u64 }}"
            elif name == "Store_shift":
                param = "value: Gear"
                take = "let id = match value { .Reverse => 0u64, .Forward => 1u64 }"
            else:
                param = "value: bool"
                take = "let id = if value { 1u64 } else { 0u64 }"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn begin(token: u64, {param}) -> Option<{lease}> {{
        {take}
        if Host.start_write(token, {op}, id) == 0 {{ .None }}
        else {{ .Some(move {lease} {{ ticket: token }}) }}
    }}
    fn store(move guard: {lease}) {{
        let {lease} {{ ticket: token }} = move guard
        assert Host.finish_write(token) == 1
    }}
}}""")
        bridge.append(f"""
@export("shared_write")
pub fn shared_write(token: u64, mode: i32) {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {store} {{ token: token }}
            if mode == 0 {{ tagged<u8>(s, {values["tagged"]}, move 9u8) }}
            else if mode == 1 {{ {instance['name']}(s, {values["tagged"]}, 9u8) }}
            else if mode == 2 {{ middle(s, {values["tagged"]}) }}
            else if mode == 3 {{ outer(s, {values["tagged"]}) }}
            else if mode == 4 {{ replace(s, {values["replace"]}) }}
            else if mode == 5 {{ replace_all(s, {values["replace_all"]}) }}
            else if mode == 6 {{ mark(s) }}
            else if mode == 9 {{ Store_put(s, {values["tagged"]}) }}
            else if mode == 10 {{ Store_relay(s, {values["tagged"]}) }}
            else if mode == 11 {{ Store_again(s, {values["tagged"]}) }}
            else if mode == 12 {{ Store_shift(s, Gear.Reverse) }}
            else if mode == 13 {{ Store_shift(s, Gear.Forward) }}
            else {{ flag(s, mode == 7) }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "shared_write_host.rs",
                            ["shared_write", "start_write", "finish_write"])

    def test_guarded_text_write(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{RefCell, RefMut};
struct State { title: String, label: String }
pub struct Store {
    state: RefCell<State>,
    note: RefCell<Option<String>>,
}
impl Store {
    fn write(&self) -> RefMut<'_, State> { self.state.borrow_mut() }
    #[track_caller]
    fn tracked(&self) -> RefMut<'_, State> { self.state.borrow_mut() }
}
pub fn title<T: Copy>(s: &Store, v: &str, _tag: T) {
    s.write().title = v.to_string();
}
pub fn inner(s: &Store, v: &str) { title(s, v, 7u8) }
pub fn outer(s: &Store, v: &str) { inner(s, v) }
pub fn label(s: &Store, v: Option<&str>) {
    s.write().label = v.unwrap_or("未\0").to_string();
}
pub fn note(s: &Store, v: Option<&str>) {
    *s.note.borrow_mut() = v.map(str::to_string);
}
fn custom(v: &str) -> String { panic!("{v}") }
pub fn bad_map(s: &Store, v: Option<&str>) { *s.note.borrow_mut() = v.map(custom); }
pub fn side(s: &Store, v: Option<&str>) {
    s.write().title = v.unwrap_or({ println!("side"); "" }).to_string();
}
pub fn tracked(s: &Store, v: &str) { s.tracked().title = v.to_string(); }
pub struct Pretend;
impl Pretend {
    fn to_string(&self) -> String { panic!("not str") }
}
pub fn fake(s: &Store, v: &Pretend) { s.write().title = v.to_string(); }
"""
        report = self.translate(source)
        fs = {f["name"]: f for f in report["functions"]}
        for name in ("title", "inner", "outer", "label", "note"):
            self.assertIsNone(fs[name]["todo"], name)
        for name in ("bad_map", "side", "tracked", "fake"):
            self.assertTrue(fs[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "title"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        store = re.search(r"fn outer\(s: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn emit(token: u64, b: u8) = "text_byte"
    fn start(token: u64, op: i32, present: bool) -> bool = "text_start"
    fn finish(token: u64) = "text_finish"
}
fn send(token: u64, text: str) -> bool needs { Host } {
    let bytes: [u8] = text
    for b in bytes { Host.emit(token, b) }
    true
}
"""]
        for op, name in enumerate(("title", "label", "note")):
            service, = fs[name]["needs"]
            self.assertRegex(service, r"^BaSharedWrite\w+Text$")
            typ = "Option<str>" if name == "note" else "str"
            present = ("match v { .None => false, .Some(s) => send(token, s) }"
                       if name == "note" else "send(token, v)")
            bridge.append(f"""
layer Write{op}: {service} needs {{ Host }} {{
    fn begin(token: u64, v: {typ}) -> Option<{service}Lease> {{
        let present = {present}
        if Host.start(token, {op}, present) {{
            .Some(move {service}Lease {{ ticket: token }})
        }} else {{ .None }}
    }}
    fn store(move guard: {service}Lease) {{
        let {service}Lease {{ ticket: id }} = move guard
        Host.finish(id)
    }}
}}""")
        bridge.append(r"""
@export("text_write")
pub fn text_write(token: u64, mode: i32, arg: i32) {
    provide { Host } {
        provide { Write0, Write1, Write2 } {
            let s = STORE { token: token }
            let v: str = if arg == 2 { "界\u{0}β" } else { "" }
            let opt: Option<str> = if arg == 0 { .None } else { .Some(v.clone()) }
            if mode == 0 { title<u8>(s, v, move 7u8) }
            else if mode == 1 { INSTANCE(s, v, 7u8) }
            else if mode == 2 { inner(s, v) }
            else if mode == 3 { outer(s, v) }
            else if mode == 4 { label(s, opt) }
            else { note(s, opt) }
        }
    }
}
""".replace("STORE", store).replace("INSTANCE", instance["name"]))
        self.run_owner_host(source, "\n".join(bridge), "guarded_text_host.rs",
                            ["text_write", "text_byte", "text_start", "text_finish"])

    def test_owned_vector_transfer(self):
        source = r"""
#![allow(dead_code)]
use std::{any::Any, cell::RefCell, rc::Rc};
type Bytes = Rc<RefCell<Vec<u8>>>;
pub struct Item {
    id: u8,
    log: Bytes,
    data: Vec<u8>,
    fail: bool,
}
impl Drop for Item {
    fn drop(&mut self) {
        self.log.borrow_mut().push(self.id);
        assert!(!self.fail);
    }
}
pub struct Wrapped {
    item: Item,
}
pub struct Slots {
    entries: Vec<Item>,
    other: Vec<Item>,
    wrapped: Vec<Wrapped>,
    hidden: Vec<Rc<dyn Any>>,
}
pub struct Sink {
    slots: Slots,
    marker: u8,
}
pub fn put<T: Copy>(sink: &mut Sink, item: Item, _tag: T) {
    sink.slots.entries.push(item);
}
pub fn inner(sink: &mut Sink, item: Item) {
    put(sink, item, 7u8);
}
pub fn outer(sink: &mut Sink, item: Item) {
    inner(sink, item);
}
pub fn second(sink: &mut Sink, item: Item) {
    sink.slots.other.push(item);
}
pub fn wrap(sink: &mut Sink, item: Item) {
    sink.slots.wrapped.push(Wrapped { item });
}
pub fn hidden(sink: &mut Sink, item: Rc<dyn Any>) {
    sink.slots.hidden.push(item);
}
pub fn coerce(sink: &mut Sink, item: Rc<Item>) {
    sink.slots.hidden.push(item);
}
pub fn effect(sink: &mut Sink, item: Item) {
    sink.marker = 17;
    sink.slots.entries.push(item);
}
pub fn alias(sink: &mut Sink, item: Item) {
    let slot = &mut sink.slots.entries;
    slot.push(item);
}
pub fn wrong(sink: &mut Sink, item: Item, other: Item) {
    sink.slots.entries.push(other);
}
#[track_caller]
pub fn tracked(sink: &mut Sink, item: Item) {
    sink.slots.entries.push(item);
}
pub struct Buf(Vec<Item>);
impl std::ops::Deref for Buf {
    type Target = Vec<Item>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Buf {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
pub struct Proxy {
    v: Buf,
}
pub fn adjusted(p: &mut Proxy, item: Item) {
    p.v.push(item);
}
pub struct Custom {
    v: Vec<Item>,
}
impl Custom {
    pub fn push(&mut self, item: Item) {
        self.v.insert(0, item);
    }
}
pub struct Store {
    v: Custom,
}
pub fn custom(p: &mut Store, item: Item) {
    p.v.push(item);
}
pub struct Ref<'a> {
    r: &'a Bytes,
}
pub struct Refs<'a> {
    v: Vec<Ref<'a>>,
}
pub fn borrowed<'a>(p: &mut Refs<'a>, item: Ref<'a>) {
    p.v.push(item);
}
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        for name in ("put", "inner", "outer", "second", "wrap", "hidden"):
            self.assertIsNone(funcs[name]["todo"], name)
            self.assertEqual(funcs[name]["mut_params"], [0])
        for name in ("coerce", "effect", "wrong", "alias", "tracked", "adjusted", "custom", "borrowed"):
            self.assertTrue(funcs[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "put"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], funcs["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        sink = re.search(r"fn put<.*?mut sink: (BaSharedInput\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn put_item(token: u64, ticket: u64, slot: i32) -> i32 = "store_item"
}
"""]
        services = []
        for i, (name, field) in enumerate(zip(
                ("put", "second", "wrap", "hidden"), ("entries", "other", "wrapped", "hidden"))):
            service, = funcs[name]["needs"]
            services.append(service)
            self.assertIn(f"service {service} {{\n    // Sink::slots -> Slots::{field}.", code)
            bridge.append(f"""
layer Push{i}: {service} needs {{ Host }} {{
    fn push(token: u64, move value: {service}Value) -> bool {{
        let {service}Value {{ ticket: ticket }} = move value
        Host.put_item(token, ticket, {i}) == 1
    }}
}}""")
        self.assertEqual(len(set(services)), 4)
        self.assertIn("Construct Wrapped::item", code)
        bridge.append(f"""
@export("deposit")
pub fn deposit(token: u64, ticket: u64, mode: i32, fail: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Push0, Push1, Push2, Push3 }} {{
            let s = {sink} {{ token: token }}
            if mode == 0 {{ put<u8>(mut s, move {services[0]}Value {{ ticket: ticket }}, move 7u8) }}
            else if mode == 1 {{ {instance["name"]}(mut s, move {services[0]}Value {{ ticket: ticket }}, 7u8) }}
            else if mode == 2 {{ inner(mut s, move {services[0]}Value {{ ticket: ticket }}) }}
            else if mode == 3 {{ outer(mut s, move {services[0]}Value {{ ticket: ticket }}) }}
            else if mode == 4 {{ second(mut s, move {services[1]}Value {{ ticket: ticket }}) }}
            else if mode == 5 {{ wrap(mut s, move {services[2]}Value {{ ticket: ticket }}) }}
            else {{ hidden(mut s, move {services[3]}Value {{ ticket: ticket }}) }}
            assert s.token == token
            assert fail == 0
            19
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "vec_push_host.rs", ["deposit", "store_item"])

    def test_borrowed_field_arguments(self):
        source = r"""
#![allow(dead_code)]
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
type Handle = Rc<RefCell<Vec<u8>>>;
pub struct Element {
    bytes: Handle,
    clicks: Cell<i32>,
}
pub struct Context {
    bytes: Handle,
    calls: u32,
}
pub struct Handler {
    enabled: Cell<bool>,
    history: Handle,
}
pub struct Panel {
    left: Handler,
    right: Handler,
}
impl Handler {
    pub fn event(&self, el: &Element, ctx: &mut Context, n: i32) -> bool {
        if !self.enabled.get() {
            return false;
        }
        ctx.calls += 1;
        ctx.bytes.borrow_mut().extend(n.to_le_bytes());
        let mut trace = self.history.borrow_mut();
        trace.push(17);
        el.bytes.borrow_mut().push(254);
        el.clicks.set(el.clicks.get() + 1);
        assert!(n != 13);
        n < 0
    }
    #[track_caller]
    pub fn tracked(&self, ctx: &mut Context) -> bool {
        ctx.calls > 0
    }
    pub fn take<'a>(&self, ctx: &'a mut Context) -> &'a mut Handle {
        &mut ctx.bytes
    }
}
pub fn event<T: Copy>(s: &Panel, el: &Element, ctx: &mut Context, n: i32, _tag: T) -> bool {
    s.left.event(el, ctx, n)
}
pub fn other(s: &Panel, el: &Element, ctx: &mut Context, n: i32) -> bool {
    s.right.event(el, ctx, n)
}
pub fn middle(s: &Panel, el: &Element, ctx: &mut Context, n: i32) -> bool {
    event(s, el, ctx, n, 3u8)
}
pub fn outer(s: &Panel, el: &Element, ctx: &mut Context, n: i32) -> bool {
    middle(s, el, ctx, n)
}
pub fn wrong(_s: &Panel, s: &Panel, el: &Element, ctx: &mut Context, n: i32) -> bool {
    middle(s, el, ctx, n)
}
pub fn tracked(s: &Panel, ctx: &mut Context) -> bool {
    s.left.tracked(ctx)
}
pub fn extra(s: &Panel, el: &Element, ctx: &mut Context, n: i32) -> bool {
    ctx.calls += 1;
    s.left.event(el, ctx, n)
}
pub fn effect(s: &Panel, el: &Element, ctx: &mut Context) -> bool {
    s.left.event(el, ctx, el.clicks.replace(2))
}
pub fn take<'a>(s: &Panel, ctx: &'a mut Context) -> &'a mut Handle {
    s.left.take(ctx)
}
pub struct Proxy(Handler);
impl std::ops::Deref for Proxy {
    type Target = Handler;
    fn deref(&self) -> &Handler {
        panic!("deref")
    }
}
pub struct Other {
    proxy: Proxy,
}
pub fn custom(s: &Other, el: &Element, ctx: &mut Context, n: i32) -> bool {
    s.proxy.event(el, ctx, n)
}
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("event", "other", "middle", "outer"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["mut_params"], [2])
        for name in ("wrong", "tracked", "extra", "effect", "take", "custom"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "event"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], functions["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        panel, element, context = re.search(
            r"fn middle\(s: (\w+), el: (BaArgumentShared\w+), mut ctx: (BaArgumentMut\w+)",
            code).groups()
        lease, = re.findall(r"pub linear struct (BaObjectShared\w+)", code)
        bridge = ["""
namespace baport
extern service Host {
    fn select(token: u64, slot: i32) -> u64 = "select_handler"
    fn call(ticket: u64, el: u64, ctx: u64, n: i32) -> i32 = "call_handler"
}
"""]
        methods = set()
        for i, name in enumerate(("event", "other")):
            method, project = sorted(functions[name]["needs"])
            methods.add(method)
            field = ("left", "right")[i]
            self.assertIn(f"service {project} {{\n    // Reborrow Panel::{field} ", code)
            bridge.append(f"""
layer Field{i}: {project} needs {{ Host }} {{
    fn borrow(token: u64) -> {lease} {{
        {lease} {{ ticket: Host.select(token, {i}) }}
    }}
}}""")
        method, = methods
        bridge.append(f"""
layer Invoke: {method} needs {{ Host }} {{
    fn invoke(move loan: {lease}, arg0: {element}, mut arg1: {context}, arg2: i32) -> bool {{
        let {lease} {{ ticket: ticket }} = move loan
        let result = Host.call(ticket, arg0.token, arg1.token, arg2)
        assert result >= 0
        result != 0
    }}
}}
@export("relay_event")
pub fn relay_event(token: u64, el: u64, ctx: u64, mode: i32, n: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Field0, Field1, Invoke }} {{
            let p = {panel} {{ token: token }}
            let e = {element} {{ token: el }}
            let c = {context} {{ token: ctx }}
            let result = if mode == 0 {{ event<u8>(p, e, mut c, n, move 3u8) }}
                else if mode == 1 {{ {instance["name"]}(p, e, mut c, n, 3u8) }}
                else if mode == 2 {{ middle(p, e, mut c, n) }}
                else if mode == 3 {{ outer(p, e, mut c, n) }}
                else {{ other(p, e, mut c, n) }}
            assert c.token == ctx
            if result {{ 1 }} else {{ 0 }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "borrowed_arguments_host.rs",
                            ["relay_event", "select_handler", "call_handler"])

    def test_field_dispatch_distinguishes_iterator_traits(self):
        report = self.translate(r"""
use std::collections::btree_map::ValuesMut;
pub struct Cursor<'a>(ValuesMut<'a, u32, u32>);
pub fn hint(c: &Cursor<'_>) -> (usize, Option<usize>) { c.0.size_hint() }
pub fn remaining(c: &Cursor<'_>) -> usize { c.0.len() }
pub fn again(c: &Cursor<'_>) -> usize { c.0.len() }
""")
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("hint", "remaining", "again"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["needs"], [])
        (self.port / "cursor_test.blood").write_text("""namespace baport
test "a partly consumed cursor reports the rows left" {
    let rows: Vec<(u32, u32)> = [(1u32, 10u32), (2u32, 20u32), (3u32, 30u32)]
    let c = Cursor { field0: BaRowCursor<(u32, u32)> { rows: rows, front: 1u64, back: 3u64 } }
    let (low, high) = hint(c)
    assert low == 2u64 && (high ?? 0u64) == 2u64
    assert remaining(c) == 2u64 && again(c) == 2u64
}
""")
        run = subprocess.run(["blood", "test", "--json", "--db", self.port.parent / "cursor.db"],
                             cwd=self.port, capture_output=True, text=True,
                             env=os.environ | {"BLOOD_NO_VERDICT_CACHE": "1"})
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn('"executed":1', run.stdout.replace(" ", ""))

    def test_field_dispatch(self):
        source = r"""
#![allow(dead_code)]
use std::cell::Cell;
pub trait Device {
    fn change(&mut self, x: i32, y: i32) -> Result<i32, u8>;
    fn read(&self, x: i32) -> Option<i32>;
    #[track_caller]
    fn tracked(&self) -> Result<i32, u8> { Ok(3) }
}
pub struct Panel<'a> {
    pub left: &'a mut dyn Device,
    pub right: &'a mut dyn Device,
}
pub fn apply<T: Copy>(p: &mut Panel<'_>, x: i32, y: i32, _tag: T) -> Result<i32, u8> {
    p.left.change(y, x)
}
pub fn middle(p: &mut Panel<'_>, x: i32, y: i32) -> Result<i32, u8> {
    apply(p, y, x, 2u8)
}
pub fn outer(p: &mut Panel<'_>, x: i32, y: i32) -> Result<i32, u8> {
    middle(p, x, y)
}
pub fn second(p: &mut Panel<'_>, x: i32, y: i32) -> Result<i32, u8> {
    p.right.change(x, y)
}
pub struct Part(pub Cell<i32>, pub std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
struct Finish(i32);
impl Drop for Finish {
    fn drop(&mut self) { assert_ne!(self.0, -7, "drop after mutation"); }
}
impl Device for Part {
    fn change(&mut self, x: i32, y: i32) -> Result<i32, u8> {
        let mut bytes = self.1.borrow_mut();
        let _finish = Finish(y);
        bytes.extend_from_slice(&x.to_le_bytes());
        self.0.set(self.0.get().wrapping_add(x));
        if y == 9 { return Err(253); }
        if y == -4 { panic!("after mutation"); }
        Ok(self.0.get().wrapping_sub(y))
    }
    fn read(&self, x: i32) -> Option<i32> {
        let _bytes = self.1.borrow();
        (x != 17).then(|| self.0.get().wrapping_add(x))
    }
}
pub struct Fixed(pub Part);
impl Drop for Fixed {
    fn drop(&mut self) { self.0.0.set(0); }
}
pub fn fixed(p: &Fixed, x: i32) -> Option<i32> { p.0.read(x) }
pub fn direct(p: &mut Fixed, x: i32, y: i32) -> Result<i32, u8> { p.0.change(x, y) }
pub fn use_tracked(p: &Fixed) -> Result<i32, u8> { p.0.tracked() }
pub fn effect(p: &mut Fixed, x: i32, y: i32) -> Result<i32, u8> {
    p.0.0.set(x);
    p.0.change(x, y)
}
pub fn arg(p: &mut Fixed, x: i32) -> Result<i32, u8> {
    p.0.change(x, p.0.0.replace(2))
}
pub fn altered(p: &mut Fixed, x: i32, y: i32) -> Result<i32, u8> {
    p.0.change(x, y).map_err(|_| 11)
}
pub fn leak(p: &Fixed) -> &Part { &p.0 }
pub fn other(_p: &mut Fixed, p: &mut Fixed) -> Result<i32, u8> { direct(p, 3, 4) }
pub fn indirect(p: &mut Fixed, x: i32, y: i32) -> Result<i32, u8> {
    let f = direct;
    f(p, x, y)
}
pub struct Proxy(Part);
impl std::ops::Deref for Proxy {
    type Target = Part;
    fn deref(&self) -> &Part { panic!("custom deref") }
}
pub struct Hidden(Proxy);
impl Drop for Hidden { fn drop(&mut self) {} }
pub fn adjusted(p: &Hidden, x: i32) -> Option<i32> { p.0.read(x) }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("apply", "middle", "outer", "second", "fixed", "direct"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIsNone(functions["leak"]["todo"])
        self.assertRegex(functions["leak"]["needs"][0], r"^BaGetFieldLoan")
        for name in ("use_tracked", "effect", "arg", "altered", "other", "adjusted", "indirect"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "apply"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        panel = re.search(r"fn apply<.*?mut p: (BaTraitHolder\w+)", code)[1]
        fixed = re.search(r"fn fixed\(p: (BaTraitHolder\w+)", code)[1]
        mutable, = re.findall(r"pub linear struct (BaTraitMut\w+)", code)
        shared, = re.findall(r"pub linear struct (BaTraitShared\w+)", code)
        bridge = ["""
namespace baport
extern service Host {
    fn select(token: u64, index: i32) -> u64 = "select_field"
    fn run(token: u64, x: i32, y: i32) -> i64 = "run_field"
}
"""]
        methods = []
        projections = set()
        for i, name in enumerate(("apply", "second", "direct", "fixed")):
            project, invoke = sorted(functions[name]["needs"])
            methods.append(invoke)
            projections.add(project)
            lease = shared if name == "fixed" else mutable
            bridge.append(f"""
layer Field{i}: {project} needs {{ Host }} {{
    fn borrow(token: u64) -> {lease} {{
        {lease} {{ ticket: Host.select(token, {i}) }}
    }}
}}""")
        self.assertEqual(len(projections), 4)
        self.assertEqual(len(set(methods[:3])), 1)
        bridge.append(f"""
layer Change: {methods[0]} needs {{ Host }} {{
    fn invoke(move loan: {mutable}, arg0: i32, arg1: i32) -> std.Result<i32, u8> {{
        let {mutable} {{ ticket: token }} = move loan
        let result = Host.run(token, arg0, arg1)
        assert result != 4294967296i64
        if result > 2147483647i64 {{ .Err((result - 2147483648i64).to_u8()) }}
        else {{ .Ok(result.to_i32()) }}
    }}
}}
layer Read: {methods[3]} needs {{ Host }} {{
    fn invoke(move loan: {shared}, arg0: i32) -> Option<i32> {{
        let {shared} {{ ticket: token }} = move loan
        let result = Host.run(token, arg0, 0)
        assert result != 4294967296i64
        if result == 2147483648i64 {{ .None }} else {{ .Some(result.to_i32()) }}
    }}
}}
@export("relay")
pub fn relay(token: u64, mode: i32, x: i32, y: i32) -> i64 {{
    provide {{ Host }} {{
        provide {{ Field0, Field1, Field2, Field3, Change, Read }} {{
            let p = {panel} {{ token: token }}
            let f = {fixed} {{ token: token }}
            if mode == 6 {{
                match fixed(f, x) {{ .Some(v) => v.to_i64(), .None => 2147483648i64 }}
            }} else {{
                let result = if mode == 0 {{ apply<u8>(mut p, x, y, move 2u8) }}
                    else if mode == 1 {{ {instance["name"]}(mut p, x, y, 2u8) }}
                    else if mode == 2 {{ middle(mut p, x, y) }}
                    else if mode == 3 {{ outer(mut p, x, y) }}
                    else if mode == 4 {{ second(mut p, x, y) }}
                    else {{ direct(mut f, x, y) }}
                match result {{ .Ok(v) => v.to_i64(), .Err(e) => 2147483648i64 + e.to_i64() }}
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "field_dispatch_host.rs",
                            ["relay", "select_field", "run_field"])

    def test_temporary_decode(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
type Events = Rc<RefCell<Vec<u8>>>;
pub struct Frame { pub mode: u8, pool: Events }
pub struct Temp { mode: u8, pool: Events }
pub struct Fault { code: i32, pool: Events }
impl Drop for Fault {
    fn drop(&mut self) { self.pool.borrow_mut().push(255); }
}
impl Frame {
    pub fn get(&self, i: usize) -> Temp {
        self.pool.borrow_mut().push(i as u8);
        if self.mode == 4 { panic!("get") }
        Temp { mode: self.mode, pool:self.pool.clone() }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        self.pool.borrow_mut().push(128);
        if self.mode == 7 { panic!("temporary") }
    }
}
#[derive(Copy,Clone,PartialEq,Eq)]
pub enum Key { Unit, Pair(i32,i32), Single(u32) }
fn decode(v: &Temp) -> Result<Key,Fault> {
    v.pool.borrow_mut().push(17);
    match v.mode {
        0 => Ok(Key::Pair(-37, 5)),
        1 => Ok(Key::Single(4_000_000_000)),
        2 | 6 => Ok(Key::Unit),
        5 => panic!("decode"),
        _ => Err(Fault { code: 127, pool:v.pool.clone() }),
    }
}
fn wrong(f: &Frame, at: usize, label: &str) -> Fault {
    f.pool.borrow_mut().extend([29, at as u8, Rc::strong_count(&f.pool) as u8]);
    f.pool.borrow_mut().extend(label.bytes());
    if f.mode == 6 { panic!("wrong") }
    Fault { code: label.len() as i32, pool:f.pool.clone() }
}
pub fn coord<T: Copy>(f: &Frame, i: usize, _tag: T) -> Result<(i32,i32),Fault> {
    match decode(&f.get(i))? {
        Key::Pair(x,y) => Ok((x,y)),
        _ => Err(wrong(f,i,"Pair")),
    }
}
pub fn inner(f: &Frame, i: usize) -> Result<(i32,i32),Fault> { coord(f,i,1u8) }
pub fn outer(f: &Frame) -> Result<(i32,i32),Fault> { inner(f,0) }
pub fn single(f:&Frame) -> Result<usize,Fault> {
    match decode(&f.get(1))? {
        Key::Single(i) => Ok(i as usize),
        _ => Err(wrong(f,1,"Single")),
    }
}
pub fn unit(f:&Frame) -> Result<(),Fault> {
    match decode(&f.get(2))? {
        Key::Unit => Ok(()),
        _ => Err(wrong(f,2,"Unit")),
    }
}
const SENTINEL: Key = Key::Unit;
pub fn by_constant(f:&Frame) -> Result<(),Fault> {
    match decode(&f.get(2))? {
        SENTINEL => Ok(()),
        _ => Err(wrong(f,2,"Unit")),
    }
}
pub fn guard(f: &Frame) -> Result<(),Fault> {
    match decode(&f.get(2))? {
        Key::Unit if f.mode == 2 => Ok(()),
        _ => Err(wrong(f,2,"guarded")),
    }
}
pub fn wrong_input(f:&Frame, other:&Frame) -> Result<usize,Fault> {
    match decode(&f.get(1))? {
        Key::Single(i) => Ok(i as usize),
        _ => Err(wrong(other,1,"Single")),
    }
}
#[track_caller]
fn checked(v:&Temp) -> Result<Key,Fault> { decode(v) }
pub fn tracked(f:&Frame) -> Result<(),Fault> {
    match checked(&f.get(2))? {
        Key::Unit => Ok(()),
        _ => Err(wrong(f,2,"Unit")),
    }
}
pub fn early(f:&Frame) -> Result<(),Fault> {
    f.pool.borrow_mut().clear();
    unit(f)
}
pub fn side_effect(f:&Frame) -> Result<usize,Fault> {
    match decode(&f.get(1))? {
        Key::Single(i) => Ok({f.pool.borrow_mut().clear(); i as usize}),
        _ => Err(wrong(f,1,"Single")),
    }
}
pub struct Other(Fault);
impl From<Fault> for Other { fn from(f:Fault)->Self { Self(f) } }
pub fn convert(f:&Frame) -> Result<(), Other> {
    match decode(&f.get(2))? {
        Key::Unit => Ok(()),
        _ => Err(Other(wrong(f,2,"Unit"))),
    }
}
"""
        report = self.translate(source)
        by_name = {entry["rust"]: entry for entry in report["functions"]}
        for name in ("coord", "inner", "outer", "single", "unit"):
            self.assertIsNone(by_name[name]["todo"], name)
        for name in ("guard", "wrong_input", "tracked", "early", "side_effect", "convert",
                     "by_constant"):
            self.assertTrue(by_name[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "coord"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        service, = by_name["coord"]["needs"]
        lease = service + "Lease"
        failure = re.search(r"pub linear struct (BaDynamicError\w+)", code)[1]
        frame = re.search(r"fn outer\(f: (\w+)", code)[1]
        bridge = f"""
namespace baport
extern service Host {{
    fn get(token: u64, index: u64) -> bool = "get_temp"
    fn decode(token: u64) -> i32 = "decode_temp"
    fn wrong(token: u64, index: u64, label: i32) -> bool = "wrong_temp"
    fn release(token: u64) -> bool = "drop_temp"
}}
layer TempAccess: {service} needs {{ Host }} {{
    fn get(token: u64, index: u64) -> {lease} {{
        assert Host.get(token, index)
        move {lease} {{ ticket: token }}
    }}
    fn decode(ticket: u64) -> std.Result<Key, {failure}> {{
        let mode = Host.decode(ticket)
        assert mode >= 0
        if mode == 3 {{ .Err(move {failure} {{ ticket: ticket }}) }}
        else if mode == 0 {{ .Ok(Key.Pair {{ field0: -37, field1: 5 }}) }}
        else if mode == 1 {{ .Ok(Key.Single {{ field0: 4000000000u32 }}) }}
        else {{ .Ok(Key.Unit) }}
    }}
    fn failure(token: u64, index: u64, label: str) -> {failure} {{
        let op: i32 = if label == "Pair" {{ 0 }} else if label == "Single" {{ 1 }}
            else {{ assert label == "Unit"; 2 }}
        assert Host.wrong(token, index, op)
        move {failure} {{ ticket: token }}
    }}
    fn release(move value: {lease}) {{
        let {lease} {{ ticket: ticket }} = move value
        assert Host.release(ticket)
    }}
}}
"""
        for mode, call in enumerate(["coord<u8>(f, 9, move 11u8)", instance["name"] + "(f, 9, 11)",
                                     "inner(f, 9)", "outer(f)", "single(f)", "unit(f)"]):
            success = ("let (x, y) = v; (x + y).to_i64()" if mode < 4
                       else "v.to_i64()" if mode == 4 else "42i64")
            bridge += f"""
@export("invoke{mode}")
pub fn invoke{mode}(token: u64) -> i64 {{
    provide {{ Host }} {{
        provide {{ TempAccess }} {{
            let f = {frame} {{ token: token }}
            match move {call} {{
                .Ok(v) => {{ {success} }},
                .Err(e) => {{
                    let {failure} {{ ticket: id }} = move e
                    assert id == token
                    -1i64
                }}
            }}
        }}
    }}
}}
"""
        self.run_owner_host(source, bridge, "temporary_decode_host.rs",
                            [f"invoke{i}" for i in range(6)] +
                            ["get_temp", "decode_temp", "wrong_temp", "drop_temp"])

    def test_guard_scope(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{RefCell, Ref, RefMut};
use std::rc::Rc;
pub struct Frame { x: f32, y: f64, update: bool, bytes: Vec<u8>, count: i32 }
pub struct Panel { inner: Rc<RefCell<Frame>>, other: Rc<RefCell<Frame>> }
impl Panel {
    pub fn view(&self) -> Ref<'_, Frame> { self.inner.borrow() }
    pub fn edit(&self) -> RefMut<'_, Frame> { self.inner.borrow_mut() }
    #[track_caller]
    pub fn tracked(&self) -> RefMut<'_, Frame> { self.inner.borrow_mut() }
    pub fn noisy(&self) -> RefMut<'_, Frame> {
        self.inner.borrow_mut().bytes.push(5);
        self.inner.borrow_mut()
    }
}
pub fn dims(s: &Panel) -> (f32, f64) { let f = s.view(); (f.x, f.y) }
pub fn over(s: &Panel, x: f64, y: f64) -> bool {
    let f = s.view();
    x >= f.x as f64 && y < f.y
}
pub fn resize<T: Copy>(s: &Panel, w: f64, _tag: T) {
    let mut f = s.edit();
    if f.x as f64 != w { f.update = true; }
    f.y = f.x as f64;
    f.x = w as f32;
}
pub fn inner(s: &Panel, w: f64) { resize(s, w, 7u8) }
pub fn outer(s: &Panel, w: f64) { inner(s, w) }
pub fn partial(s: &Panel, w: f64, n: i32) -> i32 {
    let mut f = s.edit();
    f.y = w;
    if n < 0 { return f.count; }
    f.count = 42 / n;
    f.count
}
pub fn other(s: &Panel) -> bool { let f = s.other.borrow(); f.update }
pub fn nested(s: &Panel) { let mut f = s.edit(); f.x = s.view().x; }
pub fn effect(s: &Panel) { let mut f = s.noisy(); f.x = 1.0; }
pub fn trace(s: &Panel) { let mut f = s.tracked(); f.x = 1.0; }
pub fn escape(s: &Panel) -> *const f32 { let f = s.view(); &f.x }
pub fn bytes(s: &Panel) -> Vec<u8> { let f = s.view(); f.bytes.clone() }
pub fn moved(s: &Panel) { let f = s.edit(); drop(f); s.edit().x = 1.0; }
pub fn shadow(s: &Panel) -> f64 { let _f = s.view(); let _f = s.other.borrow(); _f.y }
pub fn wrong(_s: &Panel, t: &Panel, w: f64) { outer(t, w) }
pub struct Indirect(Frame);
impl std::ops::Deref for Indirect {
    type Target = Frame;
    fn deref(&self) -> &Frame { assert!(self.0.update); &self.0 }
}
pub struct Custom(RefCell<Indirect>);
pub fn indirect(s: &Custom) -> f32 { let f = s.0.borrow(); f.x }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("dims", "over", "resize", "inner", "outer", "partial", "other"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("nested", "effect", "trace", "escape", "bytes", "moved", "shadow", "wrong",
                     "indirect"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "resize"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        panel = re.search(r"fn dims\(s: (\w+)", code)[1]
        layers = []
        fields = {"x": (0, "f32"), "y": (1, "f64"), "update": (2, "bool"), "count": (3, "i32")}
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(token: u64, mode: i32) -> bool = "lock_frame"
    fn read(ticket: u64, field: i32) -> f64 = "read_frame"
    fn put(ticket: u64, field: i32, value: f64) = "write_frame"
    fn release(ticket: u64) = "unlock_frame"
}
"""]
        for service, decl in re.findall(r"pub service (Ba\w+) \{([^}]*)\}", code):
            layer = f"Bind{service}"
            layers.append(layer)
            if service.startswith("BaGetCellGuard"):
                lease = re.search(r"Option<(\w+)>", decl)[1]
                op = 2 if "Panel::other" in decl else int("Mut" in lease)
                body = f"""
    fn acquire(token: u64) -> Option<{lease}> {{
        if Host.acquire(token, {op}) {{ .Some(move {lease} {{ ticket: token }}) }} else {{ .None }}
    }}
    fn release(move guard: {lease}) {{
        let {lease} {{ ticket: ticket }} = move guard
        Host.release(ticket)
    }}"""
            else:
                field = re.search(r"Frame::(\w+)", decl)[1]
                op, ty = fields[field]
                if "fn read" in decl:
                    result = {"f32": "v.to_f32()", "f64": "v", "bool": "v != 0.0f64",
                              "i32": "v.to_i32()"}[ty]
                    body = f"""
    fn read(ticket: u64) -> {ty} {{
        let v = Host.read(ticket, {op})
        {result}
    }}"""
                else:
                    value = {"f32": "v.to_f64()", "f64": "v", "bool": "if v { 1.0f64 } else { 0.0f64 }",
                             "i32": "v.to_f64()"}[ty]
                    body = f"""
    fn put(ticket: u64, v: {ty}) {{ Host.put(ticket, {op}, {value}) }}"""
            bridge.append(f"layer {layer}: {service} needs {{ Host }} {{{body}\n}}")
        bridge.append(f"""
@export("scoped")
pub fn scoped(token: u64, mode: i32, w: f64, n: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {panel} {{ token: token }}
            if mode == 0 {{ resize<u8>(s, w, move 3u8); 0 }}
            else if mode == 1 {{ {instance["name"]}(s, w, 7u8); 0 }}
            else if mode == 2 {{ inner(s, w); 0 }}
            else if mode == 3 {{ outer(s, w); 0 }}
            else if mode == 4 {{ partial(s, w, n) }}
            else if mode == 5 {{ if over(s, w, n.to_f64()) {{ 1 }} else {{ 0 }} }}
            else if mode == 6 {{ if other(s) {{ 1 }} else {{ 0 }} }}
            else {{
                let (a, b) = dims(s)
                if a == 1.5f32 && b == 7.5f64 {{ 1 }} else {{ 0 }}
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "guard_scope_host.rs",
                            ["scoped", "lock_frame", "read_frame", "write_frame", "unlock_frame"])

    def test_field_take(self):
        source = r"""
#![allow(dead_code)]
use std::{rc::Rc, cell::RefCell};
type Handle = Rc<RefCell<Vec<u8>>>;
pub struct Wrap(Handle);
impl Drop for Wrap {
    fn drop(&mut self) { self.0.borrow_mut().push(9); }
}
pub struct Bin {
    a: Option<Handle>,
    b: Option<Handle>,
    v: Vec<Handle>,
    w: Option<Wrap>,
    ready: Vec<u8>,
    id: usize,
}
pub fn ready(s: &mut Bin) -> Vec<u8> { std::mem::take(&mut s.ready) }
pub fn forward_ready(s: &mut Bin) -> Vec<u8> { ready(s) }
pub fn hidden(s: &mut Bin) -> impl std::any::Any { (s.a.take(), s.b.take()) }
pub fn take<T: Copy>(s: &mut Bin, _tag: T) -> Option<Handle> { s.a.take() }
pub fn inner(s: &mut Bin) -> Option<Handle> { take(s, 42u16) }
pub fn outer(s: &mut Bin) -> Option<Handle> { inner(s) }
pub fn both(s: &mut Bin) -> (Option<Handle>, Option<Handle>) { (s.b.take(), s.a.take()) }
pub fn twice(s: &mut Bin) -> (Option<Handle>, Option<Handle>) { (s.a.take(), s.a.take()) }
pub fn mix(s: &mut Bin) -> (Vec<Handle>, Option<Handle>) {
    (std::mem::take(&mut s.v), std::mem::take(&mut s.b))
}
pub fn wrapped(s: &mut Bin) -> Option<Wrap> { s.w.take() }
pub struct Group { data: Bin }
pub fn nested(s: &mut Group) -> Option<Handle> { s.data.a.take() }
pub fn effect(s: &mut Bin) -> Option<Handle> { s.id += 1; s.a.take() }
pub fn wrong(_s: &mut Bin, t: &mut Bin) -> Option<Handle> { t.a.take() }
pub fn alias(s: &mut Bin) -> Option<Handle> { let r = &mut s.a; r.take() }
pub fn lost(s: &mut Bin) { drop(s.a.take()); }
pub fn changed(s: &mut Bin) -> Option<Handle> { s.a.replace(Rc::default()) }
pub fn with_drop(s: &mut Bin, _token: Wrap) -> Option<Handle> { s.a.take() }
#[track_caller]
pub fn tracked(s: &mut Bin) -> Option<Handle> { s.a.take() }
pub fn tracking(s: &mut Bin) -> Option<Handle> { tracked(s) }
pub struct Fake(Handle);
impl Fake { fn take(&mut self) -> Option<Handle> { panic!("custom") } }
impl Default for Fake { fn default() -> Self { panic!("effectful") } }
pub struct Test { fake: Fake }
pub fn custom(s: &mut Test) -> Option<Handle> { s.fake.take() }
pub fn custom_default(s: &mut Test) -> Fake { std::mem::take(&mut s.fake) }
pub struct Proxy(Bin);
impl std::ops::Deref for Proxy { type Target = Bin; fn deref(&self) -> &Bin { &self.0 } }
impl std::ops::DerefMut for Proxy {
    fn deref_mut(&mut self) -> &mut Bin { panic!("redirect") }
}
pub fn redirect(s: &mut Proxy) -> Option<Handle> { s.a.take() }
pub struct Source<'a> { data: Option<Rc<&'a str>> }
pub fn lifetime<'a>(s: &mut Source<'a>) -> Option<Rc<&'a str>> { s.data.take() }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("take", "inner", "outer", "both", "twice", "mix", "wrapped", "nested"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("effect", "wrong", "alias", "lost", "changed", "with_drop", "tracking",
                     "custom", "custom_default", "redirect", "lifetime", "hidden"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "take"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        holder = re.search(r"fn outer\(mut s: (\w+)", code)[1]
        self.assertIn("fn ready(mut s: BinView) -> Vec<u8>", code)
        self.assertIn("fn forward_ready(mut s: BinView) -> Vec<u8>", code)
        self.assertIn("// Group::data -> Bin::a", code)
        bridge = ["""
namespace baport
extern service Host {
    fn take(token: u64, op: i32) -> u64 = "take_field"
    fn release(token: u64, op: i32) -> i32 = "release_field"
}
"""]
        services = {}
        for op, field in enumerate("abvw"):
            service = re.search(r"pub service (\w+) \{\s*// Bin::" + field + r"\n", code)[1]
            services[field] = service
            owner = re.search(r"fn release\(move value: (\w+)\)",
                              code.split(f"pub service {service} {{")[1])[1]
            result = owner
            value = f"move {owner} {{ ticket: ticket }}"
            if field != "v":
                result = f"Option<{owner}>"
                value = f"if ticket == 0u64 {{ .None }} else {{ .Some({value}) }}"
            bridge.append(f"""
layer Layer{op}: {service} needs {{ Host }} {{
    fn take(token: u64) -> {result} {{
        let ticket = Host.take(token, {op})
        {value}
    }}
    fn release(move value: {owner}) {{
        let {owner} {{ ticket: ticket }} = move value
        assert Host.release(ticket, {op}) == 0
    }}
}}""")

        def release(field, binding):
            if field == "v":
                return f"{services[field]}.release(move {binding})"
            return f"""match move {binding} {{
                .Some(v) => {{ {services[field]}.release(move v) }},
                .None => {{}}
            }}"""

        cases = []
        for call, fields in [
            ("take<u16>(mut s, move 42u16)", "a"), (instance["name"] + "(mut s, 42u16)", "a"),
            ("inner(mut s)", "a"), ("outer(mut s)", "a"), ("both(mut s)", "ba"),
            ("twice(mut s)", "aa"), ("mix(mut s)", "vb"), ("wrapped(mut s)", "w"),
            ("both(mut s)", "ba"), ("wrapped(mut s)", "w"),
        ]:
            pattern = "first" if len(fields) == 1 else "(first, second)"
            releases = "\n".join(release(f, v) for f, v in zip(fields, ["first", "second"]))
            cases.append(f"""{{
                let {pattern} = move {call}
                assert mode < 8
                {releases}
            }}""")
        branches = "".join(f"if mode == {i} {case} else " for i, case in enumerate(cases[:-1]))
        bridge.append(f"""
@export("extract")
pub fn extract(token: u64, mode: i32) {{
    provide {{ Host }} {{
        provide {{ Layer0, Layer1, Layer2, Layer3 }} {{
            let s = {holder} {{ token: token }}
            {branches}{cases[-1]}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "field_take_host.rs",
                            ["extract", "take_field", "release_field"])

    def test_opaque_field_loan(self):
        source = r"""
#![allow(dead_code)]
use std::rc::Rc;
use std::cell::RefCell;
pub struct Node(Rc<RefCell<Vec<u8>>>);
pub struct Store {
    pub first: Node,
    pub selected: Option<Node>,
    pub list: Vec<Node>,
    pub metadata: Vec<u8>,
}
pub fn first<T: Copy>(s: &Store, _arg:T) -> &Node { &s.first }
pub fn inner(s: &Store) -> &Node { first(s, 2u8) }
pub fn outer(s: &Store) -> &Node { inner(s) }
pub fn maybe(s: &Store) -> Option<&Node> { s.selected.as_ref() }
pub fn cell(s: &Store) -> &Option<Node> { &s.selected }
pub fn list<T: Copy>(s: &Store, _arg:T) -> &[Node] { &s.list }
pub fn middle(s: &Store) -> &[Node] { list(s, 3u16) }
pub fn end(s: &Store) -> &[Node] { middle(s) }
pub fn meta(s: &Store) -> &[u8] { &s.metadata }
pub fn bad(s:&Store) -> &Node { s.first.0.borrow_mut().push(5); &s.first }
pub fn wrong<'a>(_s: &'a Store, o: &'a Store) -> &'a Node { &o.first }
pub struct Wrapper(Vec<Node>);
impl std::ops::Deref for Wrapper { type Target=[Node]; fn deref(&self)->&[Node] { panic!("fake") } }
pub struct Custom { data: Wrapper }
pub fn custom(s:&Custom) -> &[Node] { &s.data }
pub struct Value<'a>{ x: &'a Node }
pub struct Nest<'a>{ item: Value<'a> }
pub fn unrelated<'a,'b>(s:&'a Nest<'b>) -> &'a Value<'b>{ &s.item }
pub struct Parent { pub child: Store, pub extra: Node }
pub fn child(s: &Parent) -> &Store { &s.child }
pub fn sub(s: &Store) -> &[Node] { &s.list[1..] }
pub fn moved(s: &Store, _extra: Node) -> &Node { &s.first }
pub fn custom_ref(s: &Store) -> Option<&Node> { s.first.as_ref() }
impl Node { fn as_ref(&self) -> Option<&Node> { panic!("custom") } }
#[track_caller]
pub fn tracked(s:&Store) -> &[Node] { &s.list }
pub fn tracked_call(s:&Store) -> &[Node] { tracked(s) }
pub fn choose(s:&Store, x:bool) -> &Node { if x { &s.first } else { &s.list[0] } }
pub fn alias(s:&Store) -> &[Node] { let other = s; &other.list }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        accessors = ("first", "list", "maybe", "cell")
        for name in (*accessors, "inner", "outer", "middle", "end", "meta"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("bad", "wrong", "custom", "unrelated", "sub", "moved",
                     "custom_ref", "tracked_call", "choose", "alias"):
            self.assertTrue(functions[name]["todo"], name)
        instances = {f["rust"]: f for f in report["instances"]}
        for name in ("first", "list"):
            self.assertIsNone(instances[name]["todo"])
        code = (self.port / "port.blood").read_text()
        self.assertIn("fn child(s: ParentView) -> StoreView", code)
        self.assertIn("fn meta(s: StoreView) -> [u8] from { s }", code)
        holder = re.search(r"fn outer\(s: (\w+)", code)[1]
        layers = []
        bridge = ["""
namespace baport
extern service Host {
    fn lend(token: u64, op: i32) -> u64 = "lend_field"
    fn release(ticket: u64) = "release_field"
}
"""]
        for op, name in enumerate(accessors):
            service, = functions[name]["needs"]
            layer = f"LoanLayer{op}"
            layers.append(layer)
            ticket = re.search(r"fn release\(move value: (\w+)\)",
                               code.split(f"pub service {service} {{")[1])[1]
            result = ticket
            value = f"move {ticket} {{ ticket: ticket }}"
            if name == "maybe":
                result = f"Option<{ticket}>"
                value = f"if ticket == 0u64 {{ .None }} else {{ .Some({value}) }}"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn borrow(token: u64) -> {result} {{
        let ticket = Host.lend(token, {op})
        {value}
    }}
    fn release(move value: {ticket}) {{
        let {ticket} {{ ticket: ticket }} = move value
        Host.release(ticket)
    }}
}}""")
        calls = [
            ("first", "first<u8>(s, move 2u8)"), ("first", instances["first"]["name"] + "(s, 2u8)"),
            ("inner", "inner(s)"), ("outer", "outer(s)"),
            ("list", "list<u16>(s, move 3u16)"), ("list", instances["list"]["name"] + "(s, 3u16)"),
            ("middle", "middle(s)"), ("end", "end(s)"),
            ("maybe", "maybe(s)"), ("cell", "cell(s)"),
            ("outer", "outer(s)"), ("end", "end(s)"),
        ]
        cases = []
        for name, call in calls:
            service, = functions[name]["needs"]
            if name == "maybe":
                cases.append(f"""match move {call} {{
                    .None => 0,
                    .Some(v) => {{ {service}.release(move v); 1 }}
                }}""")
            else:
                cases.append(f"""{{
                    let live = move {call}
                    assert mode < 10
                    {service}.release(move live)
                    1
                }}""")
        branches = "".join(f"if mode == {i} {{ {case} }} else " for i, case in enumerate(cases[:-1]))
        bridge.append(f"""
@export("loan")
pub fn loan(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {holder} {{ token: token }}
            {branches}{{ {cases[-1]} }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "opaque_field_host.rs",
                            ["loan", "lend_field", "release_field"])

    def test_thread_local_owned_clone(self):
        source = r"""
use std::{cell::{Cell, RefCell}, rc::Rc};
pub struct Payload {
    data: Vec<u8>,
    shared: Rc<Cell<i32>>,
    copy: bool,
}
impl Clone for Payload {
    fn clone(&self) -> Self {
        let busy = RAW.with(|r| r.try_borrow_mut().is_err());
        let other = MAYBE.with(|r| r.try_borrow_mut().is_err());
        EVENTS.with_borrow_mut(|e| e.push((1, busy, other)));
        self.shared.set(self.shared.get() + 1);
        if FAIL.get() == 1 { panic!("clone") }
        let mut data = self.data.clone();
        data.push(255);
        Self { data, shared: self.shared.clone(), copy: true }
    }
}
impl Drop for Payload {
    fn drop(&mut self) {
        if self.copy {
            let busy = RAW.with(|r| r.try_borrow_mut().is_err());
            let other = MAYBE.with(|r| r.try_borrow_mut().is_err());
            EVENTS.with_borrow_mut(|e| e.push((2, busy, other)));
            if FAIL.get() == 2 { panic!("drop") }
        }
    }
}
pub struct Decoy(Vec<u8>);
impl Decoy { fn clone(&self) -> Self { panic!("decoy") } }
thread_local! {
    static EVENTS: RefCell<Vec<(u8,bool,bool)>> = const { RefCell::new(Vec::new()) };
    static FAIL: Cell<i32> = const { Cell::new(0) };
    static RAW: RefCell<Payload> = RefCell::new(Payload {
        data: vec![0, 41], shared: Rc::new(Cell::new(0)), copy: false
    });
    static MAYBE: RefCell<Option<Payload>> = const { RefCell::new(None) };
    static OTHER: RefCell<Decoy> = RefCell::new(Decoy(vec![]));
}
pub fn direct<T: Copy>(_tag: T) -> Payload { RAW.with(|r| r.borrow().clone()) }
pub fn first() -> Payload { direct(1u8) }
pub fn second() -> Payload { first() }
pub fn optional() -> Option<Payload> { MAYBE.with(|r| r.borrow().clone()) }
pub fn custom() -> Decoy { OTHER.with(|r| r.borrow().clone()) }
pub fn external(p: &RefCell<Payload>) -> Payload { RAW.with(|_| p.borrow().clone()) }
pub fn exclusive() -> Payload { RAW.with(|r| r.borrow_mut().clone()) }
pub fn effect() -> Payload { RAW.with(|r| { FAIL.set(1); r.borrow().clone() }) }
pub fn discarded() { drop(second()); }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("direct", "first", "second", "optional"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("custom", "exclusive", "external", "effect", "discarded"):
            self.assertTrue(functions[name]["todo"], name)
        direct, = (f for f in report["instances"] if f["rust"] == "direct")
        self.assertIsNone(direct["todo"])
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(op: i32) -> u64 = "acquire_clone"
    fn release(token: u64) -> bool = "release_clone"
}
"""]
        raw, = functions["direct"]["needs"]
        optional, = functions["optional"]["needs"]
        for index, service in enumerate((raw, optional)):
            owner = service.replace("BaThreadClone", "BaOpaqueThreadOwner")
            result = f"Option<{owner}>" if index else owner
            wrap = f"move {owner} {{ ticket: token }}"
            if index:
                wrap = f"if token == 0u64 {{ .None }} else {{ .Some({wrap}) }}"
            bridge.append(f"""
layer Read{index}: {service} needs {{ Host }} {{
    fn clone_owned() -> Option<{result}> {{
        let token = Host.acquire({index})
        if token == 1u64 {{ return .None }}
        let v: {result} = {wrap}
        .Some(move v)
    }}
    fn release(move value: {owner}) -> bool {{
        let {owner} {{ ticket: token }} = move value
        Host.release(token)
    }}
}}""")
        bridge.append(f"""
@export("clone_read")
pub fn clone_read(mode: i32, fail: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Read0, Read1 }} {{
            if mode == 4 {{
                match move optional() {{
                    .Some(v) => {{ assert fail == 0; assert {optional}.release(move v); 1 }},
                    .None => 0
                }}
            }} else {{
                let v = if mode == 0 {{ direct<u8>(move 1u8) }}
                    else if mode == 1 {{ {direct["name"]}(1u8) }}
                    else if mode == 2 {{ first() }} else {{ second() }}
                assert fail == 0
                assert {raw}.release(move v)
                1
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "clone_tls_host.rs",
                            ["clone_read", "acquire_clone", "release_clone"])

    def test_thread_local_weak_read(self):
        source = r"""
use std::{cell::RefCell,rc::{Rc,Weak}};
pub struct Item(Vec<u8>);
pub struct Other(Weak<Item>);
impl Other { fn upgrade(&self) -> Option<Rc<Item>> { panic!("custom") } }
thread_local! {
    static DIRECT: RefCell<Weak<Item>> = RefCell::new(Weak::new());
    static OPTIONAL: RefCell<Option<Weak<Item>>> = const { RefCell::new(None) };
    static WRONG: RefCell<Other> = RefCell::new(Other(Weak::new()));
}
pub fn put(value: Weak<Item>) { DIRECT.with(|i| *i.borrow_mut() = value); }
pub fn direct<T: Copy>(_x: T) -> Option<Rc<Item>> { DIRECT.with(|i| i.borrow().upgrade()) }
pub fn first() -> Option<Rc<Item>> { direct(1u8) }
pub fn second() -> Option<Rc<Item>> { first() }
pub fn optional() -> Option<Rc<Item>> {
    OPTIONAL.with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
}
pub fn custom() -> Option<Rc<Item>> { WRONG.with(|s| s.borrow().upgrade()) }
pub fn captured(other: &Weak<Item>) -> Option<Rc<Item>> {
    OPTIONAL.with(|slot| slot.borrow().as_ref().and_then(|_| other.upgrade()))
}
pub fn effect() -> Option<Rc<Item>> {
    OPTIONAL.with(|slot| slot.borrow().as_ref().and_then(|w| { drop(slot.borrow_mut()); w.upgrade() }))
}
#[track_caller]
pub fn tracked() -> Option<Rc<Item>> { first() }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("first", "second", "direct", "optional"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("custom", "captured", "effect", "tracked"):
            self.assertTrue(functions[name]["todo"], name)
        direct, = (f for f in report["instances"] if f["rust"] == "direct")
        self.assertIsNone(direct["todo"])
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(op: i32) -> u64 = "tls_acquire"
    fn drop_ticket(token: u64) = "tls_drop"
}
"""]
        for index, name in enumerate(("direct", "optional")):
            service, = functions[name]["needs"]
            owner = service.replace("BaThreadUpgrade", "BaThreadStrong")
            if index == 0:
                self.assertIsNone(functions["put"]["todo"])
                stored = service.replace("BaThreadUpgrade", "BaOpaqueThreadOwner")
                code = (self.port / "port.blood").read_text()
                self.assertIn(f"fn put(move value: {stored})", code)
                self.assertIn(f"pub linear struct {owner}", code)
            bridge.append(f"""
layer Read{index}: {service} needs {{ Host }} {{
    fn upgrade() -> Option<Option<{owner}>> {{
        let id = Host.acquire({index})
        if id == 1u64 {{ return .None }}
        let result: Option<{owner}> = if id == 0u64 {{ .None }}
            else {{ .Some(move {owner} {{ ticket: id }}) }}
        .Some(move result)
    }}
    fn release(move value: {owner}) {{
        let {owner} {{ ticket: token }} = move value
        Host.drop_ticket(token)
    }}
}}""")
        branches = []
        for call in ("direct<u8>(move 1u8)", direct["name"] + "(1u8)", "first()", "second()", "optional()"):
            name = "optional" if call == "optional()" else "direct"
            service, = functions[name]["needs"]
            branches.append(f"""match move {call} {{
                .Some(v) => {{ assert fail == 0; {service}.release(move v); 1 }}, .None => 0
            }}""")
        cases = "".join(f"if mode == {i} {{ {b} }} else " for i, b in enumerate(branches[:-1]))
        bridge.append(f"""
@export("tls_read")
pub fn tls_read(mode: i32, fail: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Read0, Read1 }} {{ {cases}{{ {branches[-1]} }} }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "weak_tls_host.rs",
                            ["tls_read", "tls_acquire", "tls_drop"])

    def test_callback_builder(self):
        source = r"""
#![allow(dead_code)]
use std::cell::RefCell;
use std::rc::Rc;
type Hook = Rc<dyn Fn(u8) -> u8>;
pub struct Context {
    hooks: Rc<RefCell<Vec<Hook>>>,
    events: Rc<RefCell<Vec<u8>>>,
    fail: i32,
}
pub struct Owner {
    hooks: Rc<RefCell<Vec<Hook>>>,
    events: Rc<RefCell<Vec<u8>>>,
    key: &'static str,
    fail: i32,
}
const CLASS: &str = "α\0Z";
pub fn open(ctx: &mut Context, key: &'static str, base: Option<&str>) -> Owner {
    ctx.events.borrow_mut().extend_from_slice(key.as_bytes());
    if let Some(parent) = base {
        ctx.events.borrow_mut().extend_from_slice(parent.as_bytes());
    }
    assert!(ctx.fail != 1);
    assert!(ctx.fail != 6 || key != "d");
    Owner {
        key,
        hooks: ctx.hooks.clone(),
        events: ctx.events.clone(),
        fail: ctx.fail,
    }
}
impl Owner {
    pub fn add(&self, key: &str, f: impl Fn(u8) -> u8 + 'static) -> &Self {
        self.events.borrow_mut().push(self.key.as_bytes()[0]);
        self.events.borrow_mut().extend_from_slice(key.as_bytes());
        let mut values = self.hooks.borrow_mut();
        values.push(Rc::new(f));
        assert!(self.fail != values.len() as i32 + 1);
        self
    }
    pub fn seed(&self, f: impl Fn(u8) -> u8 + 'static) {
        self.add("", f);
    }
    #[track_caller]
    pub fn traced(&self, f: impl Fn(u8) -> u8 + 'static) {
        self.seed(f);
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.events
            .borrow_mut()
            .extend([255, self.key.as_bytes()[0], u8::from(std::thread::panicking())]);
        assert!(self.fail != 7 || self.key == "c");
    }
}
fn change(b: u8) -> u8 {
    b ^ 0x80
}
fn lower(b: u8) -> u8 {
    b.wrapping_sub(1)
}
pub fn attach<T: Copy>(ctx: &mut Context, _x: T) {
    let b = open(ctx, CLASS, Some("root"));
    b.add("ø\0", change);
    b.seed(lower)
}
pub fn inner(ctx: &mut Context) {
    attach(ctx, 1u8)
}
pub fn outer(ctx: &mut Context) {
    inner(ctx);
}
pub fn local(ctx: &mut Context) {
    let x = open(ctx, "B", None);
    fn mask(value: u8, bit: u8) -> u8 {
        value ^ bit
    }
    x.add("dup", |v| mask(v, 1));
    x.add("dup", |v| mask(v, 2));
}
fn flip(v: u8) -> u8 {
    !v
}
fn wrap(b: &Owner, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    b.add(key, move |v| f(v.wrapping_add(3)));
}
fn wrap_again(b: &Owner, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    wrap(b, key, move |v| f(v.rotate_left(1)))
}
pub fn adapted<T: Copy>(ctx: &mut Context, _tag: T) {
    use self::wrap_again as register;
    let b = open(ctx, "B", None);
    register(&b, "first", flip);
    wrap(&b, "second", lower)
}
pub fn via(ctx: &mut Context) {
    adapted(ctx, 1u8);
}
pub fn via_outer(ctx: &mut Context) {
    via(ctx)
}
pub fn repeated(ctx: &mut Context) {
    let b = open(ctx, "B", None);
    for key in ["x", "ø\0"] {
        wrap(&b, key, move |v| v ^ key.len() as u8);
    }
}
pub fn repeated_generic<T: Copy>(ctx: &mut Context, _tag: T) {
    let b = open(ctx, "B", None);
    for key in ["x", "ø\0"] {
        b.add(key, change);
    }
}
pub fn repeat_inner(ctx: &mut Context) {
    repeated_generic(ctx, 1u8)
}
pub fn repeat_outer(ctx: &mut Context) {
    repeat_inner(ctx)
}
pub fn save(ctx: &mut Context, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    ctx.events.borrow_mut().extend_from_slice(key.as_bytes());
    let mut values = ctx.hooks.borrow_mut();
    assert!(ctx.fail != 1);
    values.push(Rc::new(f));
    assert!(ctx.fail != values.len() as i32 + 1);
}
pub fn direct_hooks<T: Copy>(ctx: &mut Context, _tag: T) {
    use self::save as install;
    install(ctx, CLASS, lower);
    save(ctx, "dup", change)
}
pub fn direct_inner(ctx: &mut Context) {
    direct_hooks(ctx, 1u8)
}
pub fn direct_outer(ctx: &mut Context) {
    direct_inner(ctx)
}
pub fn direct_loop(ctx: &mut Context) {
    for key in ["x", "ø\0"] {
        save(ctx, key, move |v| v ^ key.len() as u8);
    }
}
pub fn direct_slice(ctx: &mut Context) {
    let names: &[&str] = &[CLASS, "dup"];
    for key in names {
        save(ctx, key, lower)
    }
    save(ctx, "end", change);
}
#[derive(Clone, Copy)]
#[repr(i8)]
pub enum Code { First = -13, Other = 45 }
pub fn pairs(ctx: &mut Context) {
    for (key, code) in [("dup", Code::Other), ("dup", Code::First)] {
        save(ctx, key, move |v| v ^ code as u8);
    }
    for (key, flag) in [("yes", true), ("no", false)] {
        save(ctx, key, move |v| if flag { !v } else { v });
    }
    for (key, n) in [("a", 1u8), ("b", 255)] {
        save(ctx, key, move |v| v.wrapping_add(n));
    }
}
pub fn pair_effect(ctx: &mut Context) {
    for (key, n) in [("a", { ctx.events.borrow_mut().push(3); 1u8 })] {
        save(ctx, key, move |v| v ^ n);
    }
}
pub fn pair_extra(ctx: &mut Context, n: u8) {
    for (key, k) in [("a", 1u8)] {
        save(ctx, key, move |v| v ^ n ^ k);
    }
}
pub fn pair_wrong(ctx: &mut Context) {
    for (key, _n) in [("a", true)] {
        save(ctx, key, move |v| v ^ key.len() as u8);
    }
}
pub fn pair_owned(ctx: &mut Context) {
    enum NotCopy { Left, Right }
    for (key, k) in [("a", NotCopy::Left), ("b", NotCopy::Right)] {
        save(ctx, key, move |v| if matches!(k, NotCopy::Left) { !v } else { v });
    }
}
pub fn direct_slice_effect(ctx: &mut Context) {
    let names: &[&str] = &[CLASS, { ctx.events.borrow_mut().push(0); "dup" }];
    for key in names {
        save(ctx, key, lower)
    }
}
pub fn direct_slice_other(ctx: &mut Context) {
    let names: &[&str] = &[CLASS, "dup"];
    for _key in names {
        save(ctx, "x", lower)
    }
}
pub fn direct_slice_deep(ctx: &mut Context) {
    let names: &[&str] = &[CLASS, "dup"];
    for key in names {
        save(ctx, key, move |v| v ^ key.len() as u8)
    }
}
pub fn direct_capture(ctx: &mut Context, value: u8) {
    save(ctx, CLASS, move |v| value ^ v);
}
pub fn direct_effect(ctx: &mut Context) {
    save(ctx, { ctx.events.borrow_mut().push(2); "x" }, lower);
}
#[track_caller]
pub fn traced_save(ctx: &mut Context, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    save(ctx, key, f);
}
pub fn direct_tracked(ctx: &mut Context) {
    traced_save(ctx, "foo", lower);
}
pub fn direct_extra(ctx: &mut Context) {
    save(ctx, "foo", lower);
    ctx.events.borrow_mut().push(3);
}
pub fn save_typed<T, F: Fn(u8) -> u8 + 'static>(ctx: &mut Context, key: &str, f: F) {
    ctx.events.borrow_mut().push(std::mem::size_of::<T>() as u8);
    save(ctx, key, f);
}
pub fn direct_typed(ctx: &mut Context) {
    save_typed::<u32, _>(ctx, "foo", lower);
}
pub fn replaced_key(ctx: &mut Context) {
    let b = open(ctx, "B", None);
    for key in ["x", "y"] {
        b.add("x", move |v| v ^ key.len() as u8);
    }
}
pub fn extra_capture(ctx: &mut Context, n: u8) {
    let b = open(ctx, "B", None);
    for key in ["x", "y"] {
        b.add(key, move |v| v ^ key.len() as u8 ^ n);
    }
}
pub fn computed_key(ctx: &mut Context) {
    let b = open(ctx, "B", None);
    for key in ["x", { ctx.events.borrow_mut().push(3); "y" }] {
        b.add(key, lower);
    }
}
pub fn early(ctx: &mut Context) {
    let b = open(ctx, "B", None);
    for key in ["x", "y"] {
        if key == "y" { break; }
        b.add(key, lower);
    }
}
fn switched(b: &Owner, _key: &str, f: impl Fn(u8) -> u8 + 'static) {
    b.add("wrong", move |v| f(v));
}
fn other_callback(b: &Owner, key: &str, _f: impl Fn(u8) -> u8 + 'static) {
    b.add(key, |v| change(v));
}
fn projected(b: &Owner, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    let alias = b;
    alias.add(key, move |v| f(v));
}
#[track_caller]
fn tracked_wrap(b: &Owner, key: &str, f: impl Fn(u8) -> u8 + 'static) {
    b.add(key, move |v| f(v));
}
pub fn changed_label(ctx: &mut Context) {
    let x = open(ctx, "B", None);
    switched(&x, "expected", change);
}
pub fn changed_callback(ctx: &mut Context) {
    let x = open(ctx, "B", None);
    other_callback(&x, "foo", change);
}
pub fn changed_receiver(ctx: &mut Context) {
    let x = open(ctx, "B", None);
    projected(&x, "foo", change);
}
pub fn tracked_adapter(ctx: &mut Context) {
    let x = open(ctx, "B", None);
    tracked_wrap(&x, "foo", change);
}
impl Owner {
    pub fn discard<T>(&self, _: T) {}
}
pub fn ignored(ctx: &mut Context) {
    let x = open(ctx, "c", None);
    x.discard(change);
}
pub fn captured(ctx: &mut Context, n: u8) {
    let x = open(ctx, "c", None);
    x.seed(move |b| b ^ n);
}
pub fn traced(ctx: &mut Context) {
    let x = open(ctx, "c", None);
    x.traced(lower);
}
#[track_caller]
pub fn tracked(ctx: &mut Context) {
    inner(ctx)
}
pub fn two(ctx: &mut Context) {
    let x = open(ctx, "c", None);
    let y = open(ctx, "d", None);
    y.seed(change);
    x.seed(lower);
}
pub fn mixed<T: Copy>(ctx: &mut Context, _tag: T) {
    save(ctx, "first", flip);
    let b = open(ctx, "c", None);
    b.seed(change);
    let b = open(ctx, "d", None);
    save(ctx, "last", lower);
    b.seed(flip);
}
pub fn mixed_inner(ctx: &mut Context) {
    mixed(ctx, 1u8)
}
pub fn mixed_outer(ctx: &mut Context) {
    mixed_inner(ctx)
}
pub fn early_drop(ctx: &mut Context) {
    let a = open(ctx, "c", None);
    a.seed(lower);
    drop(a);
    let b = open(ctx, "d", None);
    b.seed(change);
}
pub fn captured_owner(ctx: &mut Context) {
    let x = open(ctx, "c", None);
    let y = open(ctx, "d", None);
    y.seed(move |v| { x.seed(change); v });
}
pub fn replaced_owner(ctx: &mut Context) {
    let mut x = open(ctx, "c", None);
    x.seed(change);
    x = open(ctx, "d", None);
    x.seed(lower);
}
pub fn effect(ctx: &mut Context) {
    let x = open(ctx, "c", None);
    x.add(
        {
            drop(ctx.hooks.borrow_mut());
            "a"
        },
        lower,
    );
}
pub fn dependent<T: Copy>(ctx: &mut Context, _x: T) {
    let x = open(ctx, "c", None);
    x.seed(|b| b ^ (std::mem::size_of::<T>() as u8));
}
impl Drop for Context {
    fn drop(&mut self) {
        self.events.borrow_mut().push(254);
    }
}
pub fn wrong(_ctx: &mut Context, other: &mut Context) {
    attach(other, 0u8)
}
pub fn shifted(ctx: &mut Context, n: u8) {
    attach(ctx, n + 1)
}
pub fn alias(ctx: &mut Context) {
    let a = open(ctx, "A", None);
    let other = &a;
    other.seed(change);
}
trait Extra {
    fn set(&self, f: impl Fn(u8) -> u8 + 'static);
}
impl Extra for Owner {
    fn set(&self, f: impl Fn(u8) -> u8 + 'static) {
        self.seed(f);
    }
}
pub fn trait_call(ctx: &mut Context) {
    let a = open(ctx, "A", None);
    a.set(change);
}
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("attach", "inner", "outer", "local", "adapted", "via", "via_outer",
                     "repeated", "repeated_generic", "repeat_inner", "repeat_outer",
                     "direct_hooks", "direct_inner", "direct_outer", "direct_loop", "direct_slice",
                     "two", "mixed", "mixed_inner", "mixed_outer", "pairs"):
            self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
        for name in ("captured", "tracked", "traced", "dependent", "effect",
                     "early_drop", "captured_owner", "replaced_owner",
                     "pair_effect", "pair_extra", "pair_wrong", "pair_owned",
                     "wrong", "shifted", "alias", "trait_call", "ignored", "changed_label",
                     "changed_callback", "changed_receiver", "tracked_adapter",
                     "replaced_key", "extra_capture", "computed_key", "early",
                     "direct_capture", "direct_effect", "direct_tracked", "direct_extra", "direct_typed",
                     "direct_slice_effect", "direct_slice_other", "direct_slice_deep"):
            self.assertTrue(functions[name]["todo"], name)
        direct, = (f for f in report["instances"] if f["rust"] == "attach" and not f["todo"])
        indirect, = (f for f in report["instances"] if f["rust"] == "adapted" and not f["todo"])
        repeat, = (f for f in report["instances"] if f["rust"] == "repeated_generic" and not f["todo"])
        hooks, = (f for f in report["instances"] if f["rust"] == "direct_hooks" and not f["todo"])
        mixed, = (f for f in report["instances"] if f["rust"] == "mixed" and not f["todo"])
        code = (self.port / "port.blood").read_text()
        context = re.search(r"pub struct (BaCallbackContext\w+)", code)[1]
        self.assertIn("Owner::add with change", code)
        self.assertIn("Owner::seed with lower", code)
        self.assertIn("Owner::add with local::{closure#1}", code)
        self.assertEqual(code.count("Capture the original static label0 by value."), 4)
        self.assertIn("save with direct_loop::{closure#0}", code)
        self.assertIn("Capture Code::First by declaration index.", code)
        self.assertIn("via wrap_again wrapping wrap_again::{closure#0}\n"
                      "    // via wrap wrapping wrap::{closure#0}\n"
                      "    // Owner::add with flip", code)
        bridge = ["""
namespace baport
extern service Host {
    fn start(token: u64, flag: bool) -> u64 = "start_builder"
    fn run(ticket: u64, op: i32) -> bool = "run_builder"
    fn save(token: u64, op: i32) -> bool = "save_hook"
    fn step(id: u64, op: i32) -> u64 = "step_frame"
    fn pair(token: u64, op: i32, data: u32) -> bool = "save_pair"
}
"""]
        registrations = [
            ("attach", r'"ø\u{0}"', None),
            ("local", '"dup"', '"dup"'),
            ("adapted", '"first"', '"second"'),
            ("repeated", '"x"', r'"ø\u{0}"'),
            ("repeated_generic", '"x"', r'"ø\u{0}"'),
        ]
        for i, (name, first, second) in enumerate(registrations):
            service, = functions[name]["needs"]
            ticket = service.replace("BaCallbacks", "BaBuilder")
            label = ", label0: str" if second else ""
            check = f"assert label0 == {second}" if second else ""
            parent = 'match label1 { .Some(s) => { assert s == "root" }, .None => { assert false } }'
            if i:
                parent = "assert label1.is_none()"
            key = '"B"' if i else r'"α\u{0}Z"'
            bridge.append(f"""
layer Build{i}: {service} needs {{ Host }} {{
    fn create(token: u64, label0: str, label1: Option<str>) -> Option<{ticket}> {{
        assert label0 == {key}
        {parent}
        let id = Host.start(token, {str(bool(i)).lower()})
        if id == 0u64 {{ return .None }}
        .Some(move {ticket} {{ ticket: id }})
    }}
    fn install1(move value: {ticket}, label0: str) -> Option<{ticket}> {{
        assert label0 == {first}
        let {ticket} {{ ticket: id }} = move value
        if !Host.run(id, {2*i}) {{ return .None }}
        .Some(move {ticket} {{ ticket: id }})
    }}
    fn install2(move value: {ticket}{label}) -> Option<{ticket}> {{
        {check}
        let {ticket} {{ ticket: id }} = move value
        if !Host.run(id, {2*i+1}) {{ return .None }}
        .Some(move {ticket} {{ ticket: id }})
    }}
    fn release(move value: {ticket}) -> bool {{
        let {ticket} {{ ticket: id }} = move value
        Host.run(id, -1)
    }}
}}""")
        for i, (name, first, second) in enumerate([
            ("direct_hooks", r'"α\u{0}Z"', '"dup"'),
            ("direct_loop", '"x"', r'"ø\u{0}"'),
        ]):
            service, = functions[name]["needs"]
            bridge.append(f"""
layer Direct{i}: {service} needs {{ Host }} {{
    fn install1(token: u64, label0: str) -> bool {{
        assert label0 == {first}
        Host.save(token, {2*i})
    }}
    fn install2(token: u64, label0: str) -> bool {{
        assert label0 == {second}
        Host.save(token, {2*i+1})
    }}
}}""")
        for name, layer, plan in [
            ("two", "Two", [("create0", "c", 0), ("create1", "d", 1),
                            ("install2On1", None, 2), ("install3On0", None, 3)]),
            ("mixed", "Mixed", [("install0OnContext", "first", 4), ("create0", "c", 5),
                                ("install2On0", None, 6), ("create1", "d", 1),
                                ("install4OnContext", "last", 7), ("install5On1", None, 8)]),
        ]:
            service, = functions[name]["needs"]
            ticket = service.replace("BaRegistrations", "BaBuilder")
            bridge.append(f"layer {layer}: {service} needs {{ Host }} {{")
            unpack = f"let {ticket} {{ ticket: id }} = move value"
            for index, (method, key, op) in enumerate(plan):
                params = f"move value: {ticket}" if index else "token: u64"
                checks = []
                if key:
                    params += ", label0: str"
                    checks.append(f'assert label0 == "{key}"')
                if method.startswith("create"):
                    params += ", label1: Option<str>"
                    checks.append("assert label1.is_none()")
                bridge.append(f"""
    fn {method}({params}) -> Option<{ticket}> {{
        {"; ".join(checks)}
        {unpack if index else "let id = token"}
        let next = Host.step(id, {op})
        if next == 0u64 {{ return .None }}
        .Some(move {ticket} {{ ticket: next }})
    }}""")
            bridge.append(f"""
    fn release(move value: {ticket}) -> bool {{
        {unpack}
        Host.step(id, -1) == 1u64
    }}
}}""")
        paired, = functions["pairs"]["needs"]
        bridge.append(f"layer Paired: {paired} needs {{ Host }} {{")
        for i, (key, ty, value) in enumerate([
            ("dup", "u32", "captured"), ("dup", "u32", "captured"),
            ("yes", "bool", "if captured { 1u32 } else { 0u32 }"),
            ("no", "bool", "if captured { 1u32 } else { 0u32 }"),
            ("a", "u8", "captured.to_u32()"), ("b", "u8", "captured.to_u32()"),
        ]):
            bridge.append(f"""
    fn install{i+1}(token: u64, label0: str, captured: {ty}) -> bool {{
        assert label0 == "{key}"
        let data: u32 = {value}
        Host.pair(token, {i}, data)
    }}""")
        bridge.append("}")
        sliced, = functions["direct_slice"]["needs"]
        bridge.append(f"""
layer Sliced: {sliced} needs {{ Host }} {{
    fn install1(token: u64, label0: str) -> bool {{
        assert label0 == "α\\u{{0}}Z"
        Host.save(token, 0)
    }}
    fn install2(token: u64, label0: str) -> bool {{
        assert label0 == "dup"
        Host.save(token, 4)
    }}
    fn install3(token: u64, label0: str) -> bool {{
        assert label0 == "end"
        Host.save(token, 5)
    }}
}}
@export("build_callbacks")
pub fn build_callbacks(token: u64, mode: i32, fail: i32) -> i32 {{
    let ctx = {context} {{ token: token }}
    provide {{ Host }} {{
        provide {{ Build0, Build1, Build2, Build3, Build4, Direct0, Direct1, Sliced, Two, Mixed, Paired }} {{
            if mode == 0 {{ attach<u8>(mut ctx, move 1u8) }}
            else if mode == 1 {{ {direct["name"]}(mut ctx, 1u8) }}
            else if mode == 2 {{ inner(mut ctx) }}
            else if mode == 3 {{ outer(mut ctx) }}
            else if mode == 4 {{ local(mut ctx) }}
            else if mode == 5 {{ adapted<u8>(mut ctx, move 1u8) }}
            else if mode == 6 {{ {indirect["name"]}(mut ctx, 1u8) }}
            else if mode == 7 {{ via(mut ctx) }}
            else if mode == 8 {{ via_outer(mut ctx) }}
            else if mode == 9 {{ repeated(mut ctx) }}
            else if mode == 10 {{ repeated_generic<u8>(mut ctx, move 1u8) }}
            else if mode == 11 {{ {repeat["name"]}(mut ctx, 1u8) }}
            else if mode == 12 {{ repeat_inner(mut ctx) }}
            else if mode == 13 {{ repeat_outer(mut ctx) }}
            else if mode == 14 {{ direct_hooks<u8>(mut ctx, move 1u8) }}
            else if mode == 15 {{ {hooks["name"]}(mut ctx, 1u8) }}
            else if mode == 16 {{ direct_inner(mut ctx) }}
            else if mode == 17 {{ direct_outer(mut ctx) }}
            else if mode == 18 {{ direct_loop(mut ctx) }}
            else if mode == 19 {{ direct_slice(mut ctx) }}
            else if mode == 20 {{ two(mut ctx) }}
            else if mode == 21 {{ mixed<u8>(mut ctx, move 1u8) }}
            else if mode == 22 {{ {mixed["name"]}(mut ctx, 1u8) }}
            else if mode == 23 {{ mixed_inner(mut ctx) }}
            else if mode == 24 {{ mixed_outer(mut ctx) }}
            else {{ pairs(mut ctx) }}
            assert fail == 0
            1
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "callback_builder_host.rs",
                            ["build_callbacks", "start_builder", "run_builder", "save_hook", "step_frame", "save_pair"])

    def test_weak_field_upgrade(self):
        source = r"""
#![allow(dead_code)]
use std::{rc::{Rc,Weak},cell::RefCell};
pub struct Node { bytes: RefCell<Vec<u8>> }
pub struct Nested { weak: Weak<Node> }
pub struct Frame { first: Weak<Node>, nested: Rc<Nested>, slot: RefCell<Weak<Node>> }
pub fn recover<T: Copy>(s: &Frame, _tag: T) -> Option<Rc<Node>> { s.first.upgrade() }
pub fn inner(s: &Frame) -> Option<Rc<Node>> { recover(s, 5u8) }
pub fn outer(s: &Frame) -> Option<Rc<Node>> { inner(s) }
pub fn require<T: Copy>(s: &Frame, _tag: T) -> Rc<Node> { s.nested.weak.upgrade().expect("é\0gone") }
pub fn middle(s: &Frame) -> Rc<Node> { require(s, 7u16) }
pub fn must(s: &Frame) -> Rc<Node> { middle(s) }
pub fn guarded(s: &Frame) -> Option<Rc<Node>> { s.slot.borrow().upgrade() }
pub fn guarded_expect(s: &Frame) -> Rc<Node> { s.slot.borrow().upgrade().expect("held") }
pub fn noisy(s: &Frame) -> Option<Rc<Node>> { drop(s.slot.borrow_mut()); s.first.upgrade() }
pub fn wrong(_: &Frame, other: &Frame) -> Option<Rc<Node>> { other.first.upgrade() }
pub fn alias(s: &Frame) -> Option<Rc<Node>> { let t = &s.first; t.upgrade() }
pub fn dynamic(s: &Frame, msg: &str) -> Rc<Node> { s.first.upgrade().expect(msg) }
#[track_caller]
pub fn observed(s: &Frame) -> Option<Rc<Node>> { s.first.upgrade() }
pub struct Fake(Weak<Node>);
impl Fake { pub fn upgrade(&self) -> Option<Rc<Node>> { panic!("custom") } }
pub struct Trap { weak: Fake }
pub fn fake(s: &Trap) -> Option<Rc<Node>> { s.weak.upgrade() }
pub struct Wrapper(Frame);
impl std::ops::Deref for Wrapper {
    type Target = Frame;
    fn deref(&self) -> &Frame { panic!("custom") }
}
pub fn deref(s: &Wrapper) -> Option<Rc<Node>> { s.first.upgrade() }
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        instances = {f["rust"]: f for f in report["instances"]}
        for name in ("recover", "inner", "outer", "require", "middle", "must", "guarded"):
            self.assertIsNone(funcs[name]["todo"], (name, funcs[name]["todo"]))
        for name in ("wrong", "noisy", "alias", "dynamic", "guarded_expect", "observed",
                     "fake", "deref"):
            self.assertTrue(funcs[name]["todo"], name)
        for name in ("recover", "require"):
            self.assertIsNone(instances[name]["todo"])
            self.assertEqual(instances[name]["needs"], funcs[name]["needs"])
        code = (self.port / "port.blood").read_text()
        holder = re.search(r"fn outer\(s: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn get(token: u64, op: i32) -> u64 = "weak_acquire"
    fn inspect(token: u64) = "weak_use"
    fn release(token: u64) = "weak_release"
    fn emit(b: u8) = "weak_message"
}
"""]
        for op, name in enumerate(("recover", "require", "guarded")):
            service, = funcs[name]["needs"]
            ticket = service.replace("BaGetWeak", "BaWeak")
            self.assertIn(f"pub linear struct {ticket}", code)
            expired = """
    fn expired(message: str) {
        let bytes: [u8] = message
        for byte in bytes { Host.emit(byte) }
    }
""" if name == "require" else ""
            bridge.append(f"""
layer Weak{op}: {service} needs {{ Host }} {{
    fn upgrade(token: u64) -> Option<Option<{ticket}>> {{
        let id = Host.get(token, {op})
        if id == 1u64 {{ return .None }}
        let result: Option<{ticket}> = if id == 0u64 {{ .None }}
            else {{ .Some(move {ticket} {{ ticket: id }}) }}
        .Some(move result)
    }}
    {expired}
    fn release(move value: {ticket}) {{
        let {ticket} {{ ticket: id }} = move value
        Host.release(id)
    }}
}}""")
        calls = [
            ("recover", "recover<u8>(s, move 5u8)"),
            ("recover", instances["recover"]["name"] + "(s, 5u8)"),
            ("inner", "inner(s)"), ("outer", "outer(s)"),
            ("require", "require<u16>(s, move 7u16)"),
            ("require", instances["require"]["name"] + "(s, 7u16)"),
            ("middle", "middle(s)"), ("must", "must(s)"), ("guarded", "guarded(s)"),
            ("outer", "outer(s)"), ("must", "must(s)"), ("guarded", "guarded(s)"),
        ]
        branches = []
        for name, call in calls:
            service, = funcs[name]["needs"]
            use = f"Host.inspect(token); assert mode < 9; {service}.release(move v); 1"
            if name in ("require", "middle", "must"):
                branches.append(f"let v = move {call}; {use}")
            else:
                branches.append(f"match move {call} {{ .Some(v) => {{ {use} }}, .None => 0 }}")
        cases = "".join(f"if mode == {i} {{ {b} }} else " for i, b in enumerate(branches[:-1]))
        bridge.append(f"""
@export("weak_call")
pub fn weak_call(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Weak0, Weak1, Weak2 }} {{
            let s = {holder} {{ token: token }}
            {cases}{{ {branches[-1]} }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "weak_host.rs",
                            ["weak_call", "weak_acquire", "weak_use", "weak_release", "weak_message"])

    def test_rc_field_slot_and_owner(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
type Handle = Rc<RefCell<Vec<u8>>>;
pub struct Nested { data: Handle }
pub struct Frame {
    id: usize,
    first: Handle,
    second: Option<Handle>,
    nested: Rc<Nested>,
}
pub fn slot<T: Copy>(s: &Frame, _tag: T) -> &Handle { &s.first }
pub fn inner(s: &Frame) -> &Handle { slot(s, 3u8) }
pub fn outer(s: &Frame) -> &Handle { inner(s) }
pub fn maybe(s: &Frame) -> Option<&Handle> { s.second.as_ref() }
pub fn get<T: Copy>(s: &Frame, _tag: T) -> Handle { Rc::clone(&s.first) }
pub fn indirect(s: &Frame) -> Handle { get(s, 5u16) }
pub fn forwarded(s: &Frame) -> Handle { indirect(s) }
pub fn clone_second(s: &Frame) -> Option<Handle> { s.second.clone() }
pub fn nested(s: &Frame) -> Handle { s.nested.data.clone() }
pub fn nested_slot(s: &Frame) -> &Handle { &s.nested.data }
pub fn noisy(s: &Frame) -> &Handle { s.first.borrow_mut().push(4); &s.first }
pub fn effect(s: &Frame) -> Handle { s.first.borrow_mut().clear(); s.first.clone() }
pub fn wrong<'a>(_: &'a Frame, other: &'a Frame) -> &'a Handle { &other.first }
pub fn swap(s: &mut Frame) -> &mut Handle { &mut s.first }
pub struct Custom(Nested);
impl std::ops::Deref for Custom {
    type Target = Nested;
    fn deref(&self) -> &Nested { self.0.data.borrow_mut().push(9); &self.0 }
}
pub fn changed(s: &Custom) -> &Handle { &s.data }
pub fn changed_clone(s: &Custom) -> Handle { s.data.clone() }
pub struct Borrowed<'a> { id: usize, value: Rc<RefCell<&'a str>> }
pub fn lifetime<'a>(s: &Borrowed<'a>) -> Rc<RefCell<&'a str>> { s.value.clone() }
pub struct Trick(Handle);
impl Trick {
    fn clone(&self) -> Handle { panic!("custom") }
    fn as_ref(&self) -> Option<&Handle> { panic!("custom") }
}
pub struct Tricky { id: i32, data: Trick }
pub fn fake_clone(s: &Tricky) -> Handle { s.data.clone() }
pub fn fake_ref(s: &Tricky) -> Option<&Handle> { s.data.as_ref() }
pub fn moved(s: &Frame, _payload: Vec<u8>) -> &Handle { &s.first }
#[track_caller]
pub fn observed(s: &Frame) -> &Handle { &s.first }
pub fn tracked(s: &Frame) -> &Handle { observed(s) }
#[derive(Clone)]
pub struct Metadata { pub entries: Vec<u8> }
pub struct State { pub meta: Rc<Metadata>, pub other: Handle, pub id: u32 }
pub fn metadata(s: &State) -> &Rc<Metadata> { &s.meta }
pub fn other_field(s: &State) -> &Handle { &s.other }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        accessors = ("slot", "get", "maybe", "clone_second", "nested_slot", "nested")
        for name in (*accessors, "inner", "outer", "indirect", "forwarded"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("changed", "changed_clone", "swap", "noisy", "effect", "wrong",
                     "lifetime", "fake_clone", "fake_ref", "moved", "tracked"):
            self.assertTrue(functions[name]["todo"], name)
        instances = {f["rust"]: f for f in report["instances"]}
        for name in ("slot", "get"):
            self.assertIsNone(instances[name]["todo"])
        code = (self.port / "port.blood").read_text()
        holder = re.search(r"fn outer\(s: (\w+)", code)[1]
        self.assertIn("fn metadata(s: StateView) -> Metadata {", code)
        self.assertRegex(code, r"fn other_field\(s: BaSharedInput\w+\) -> BaRcFieldSlot\w+")
        layers = []
        bridge = ["""
namespace baport
extern service Host {
    fn project(token: u64, op: i32) -> u64 = "project_handle"
    fn release(ticket: u64) = "release_handle"
}
"""]
        for op, name in enumerate(accessors):
            service, = functions[name]["needs"]
            layer = f"FieldLayer{op}"
            layers.append(layer)
            method = "borrow" if op % 2 == 0 else "retain"
            ticket = re.search(r"fn release\(move value: (\w+)\)",
                               code.split(f"pub service {service} {{")[1])[1]
            self.assertTrue(ticket.startswith("BaRcFieldSlot" if op % 2 == 0 else "BaRcFieldOwner"))
            result = ticket
            value = f"move {ticket} {{ ticket: ticket }}"
            if op in (2, 3):
                result = f"Option<{ticket}>"
                value = f"if ticket == 0u64 {{ .None }} else {{ .Some({value}) }}"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn {method}(token: u64) -> {result} {{
        let ticket = Host.project(token, {op})
        {value}
    }}
    fn release(move value: {ticket}) {{
        let {ticket} {{ ticket: ticket }} = move value
        Host.release(ticket)
    }}
}}""")
        calls = [
            ("slot", "slot<u8>(s, move 3u8)"), ("slot", instances["slot"]["name"] + "(s, 3u8)"),
            ("inner", "inner(s)"), ("outer", "outer(s)"),
            ("get", "get<u16>(s, move 5u16)"), ("get", instances["get"]["name"] + "(s, 5u16)"),
            ("indirect", "indirect(s)"), ("forwarded", "forwarded(s)"),
            ("maybe", "maybe(s)"), ("clone_second", "clone_second(s)"),
            ("nested_slot", "nested_slot(s)"), ("nested", "nested(s)"),
            ("outer", "outer(s)"), ("forwarded", "forwarded(s)"),
        ]
        cases = []
        for name, call in calls:
            service, = functions[name]["needs"]
            if name in ("maybe", "clone_second"):
                cases.append(f"""match move {call} {{
                    .None => 0,
                    .Some(v) => {{ {service}.release(move v); 1 }}
                }}""")
            else:
                cases.append(f"""{{
                    let live = move {call}
                    assert mode < 12
                    {service}.release(move live)
                    1
                }}""")
        branches = "".join(f"if mode == {i} {{ {case} }} else " for i, case in enumerate(cases[:-1]))
        bridge.append(f"""
@export("project")
pub fn project(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {holder} {{ token: token }}
            {branches}{{ {cases[-1]} }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "rc_slot_owner_host.rs",
                            ["project", "project_handle", "release_handle"])

    def test_transfer_guard(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{BorrowError, BorrowMutError, RefCell, Ref, RefMut};
use std::rc::Rc;
type Buffer = Rc<RefCell<Vec<u8>>>;
pub struct Store { pub a: Buffer, pub b: Buffer }
pub fn loan<T: Copy>(s: &Store, _tag: T) -> Ref<'_, Vec<u8>> { s.a.borrow() }
pub fn inner(s: &Store) -> Ref<'_, Vec<u8>> { loan(s, 0u8) }
pub fn outer(s: &Store) -> Ref<'_, Vec<u8>> { inner(s) }
pub fn write(s: &Store) -> RefMut<'_, Vec<u8>> { s.b.borrow_mut() }
pub fn read(s: &Store) -> Result<Ref<'_, Vec<u8>>, BorrowError> { s.a.try_borrow() }
pub fn edit(s: &Store) -> Result<RefMut<'_, Vec<u8>>, BorrowMutError> { s.b.try_borrow_mut() }
pub fn again(s: &Store) -> Result<RefMut<'_, Vec<u8>>, BorrowMutError> { edit(s) }
pub fn effect(s: &Store) -> Ref<'_, Vec<u8>> { s.a.borrow_mut().clear(); s.a.borrow() }
pub fn mapped(s: &Store) -> Ref<'_, [u8]> { Ref::map(s.a.borrow(), |v| &v[..]) }
pub fn swap<'a>(_s: &Store, t: &'a Store) -> Ref<'a, Vec<u8>> { outer(t) }
pub fn leaked(s: &Store) -> *const Vec<u8> { &*outer(s) }
pub fn owns(s: &Store, _v: Vec<u8>) -> Ref<'_, Vec<u8>> { s.a.borrow() }
pub struct Trick(Buffer);
impl Trick {
    fn borrow(&self) -> Ref<'_, Vec<u8>> { panic!("custom") }
}
pub struct Proxy(Trick);
pub fn custom(p: &Proxy) -> Ref<'_, Vec<u8>> { p.0.borrow() }
pub trait Item {}
pub struct Dynamic(Rc<RefCell<dyn Item>>);
pub fn dynamic(p: &Dynamic) -> Ref<'_, dyn Item> { p.0.borrow() }
pub fn dynamic_mut(p: &Dynamic) -> RefMut<'_, dyn Item> { p.0.borrow_mut() }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("loan", "inner", "outer", "write", "read", "edit", "again", "dynamic", "dynamic_mut"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("effect", "mapped", "swap", "leaked", "owns", "custom"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "loan"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        holder = re.search(r"fn outer\(s: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(token: u64, op: i32) -> u64 = "acquire_guard"
    fn finish(ticket: u64) = "finish_guard"
}
"""]
        layers = []
        cases = []
        for op, name in enumerate(("loan", "write", "read", "edit")):
            service, = functions[name]["needs"]
            result = re.search(r"pub service " + service + r" \{[^}]*-> (.*);", code)[1]
            guard = re.search(r"BaCellGuard\w+", result)[0]
            layer = f"GuardLayer{op}"
            layers.append(layer)
            yes = f".Some(move {guard} {{ ticket: ticket }})"
            no = ".None"
            if op >= 2:
                err = re.search(r"BaCellConflict\w+", result)[0]
                yes = f".Ok(move {guard} {{ ticket: ticket }})"
                no = f".Err(move {err} {{ ticket: ticket }})"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn acquire(token: u64) -> {result} {{
        let ticket = Host.acquire(token, {op})
        if ticket == 0u64 {{ {no} }} else {{ {yes} }}
    }}
    fn release(move guard: {guard}) {{
        let {guard} {{ ticket: ticket }} = move guard
        Host.finish(ticket)
    }}
}}""")
            if op < 2:
                calls = (["loan<u8>(s, move 1u8)", instance["name"] + "(s, 2u8)", "inner(s)", "outer(s)"]
                         if op == 0 else ["write(s)"])
                for call in calls:
                    cases.append(f"{{ {service}.release(move {call}); 1 }}")
            else:
                for call in (["read"] if op == 2 else ["edit", "again"]):
                    cases.append(f"""match move {call}(s) {{
                .Err(e) => {{ let {err} {{ ticket: failure }} = move e; assert failure == 0u64; 0 }},
                .Ok(g) => {{ {service}.release(move g); 1 }}
            }}""")
        release, = functions["write"]["needs"]
        cases.append(f"""{{
            let live = move write(s)
            assert mode != 8
            {release}.release(move live)
            1
        }}""")
        branches = "".join(f"if mode == {i} {{ {case} }} else " for i, case in enumerate(cases[:-1]))
        bridge.append(f"""
@export("transfer")
pub fn transfer(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {holder} {{ token: token }}
            {branches}{{ {cases[-1]} }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "guard_transfer_host.rs",
                            ["transfer", "acquire_guard", "finish_guard"])

    def test_guarded_lookup(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{Ref,RefCell};
use std::rc::Rc;
use std::collections::HashMap;
pub struct Item(i32);
#[derive(Clone)]
pub struct Pair(Rc<Item>, Rc<Item>);
pub struct Grid {
    list: Vec<Rc<Item>>,
    by_key: HashMap<(i32, i32),Rc<Item>>,
    by_name: HashMap<String,Pair>,
}
impl Grid {
    fn find(&self, key: i32) -> Option<&Rc<Item>> {
        assert_ne!(key, 42);
        self.list.get(key as usize)
    }
    #[track_caller]
    fn tracked(&self, key: usize) -> Option<&Rc<Item>> { self.list.get(key) }
}
pub struct Store {
    events: Rc<RefCell<Vec<Rc<Item>>>>,
    grid: RefCell<Grid>,
}
impl Store {
    fn view(&self) -> Ref<'_,Grid> { self.grid.borrow() }
}
pub fn indexed<T: Copy>(s: &Store, i: usize, _v: T) -> Option<Rc<Item>> {
    s.events.borrow().get(i).cloned()
}
pub fn event(s: &Store, i: usize) -> Option<Rc<Item>> { indexed(s, i, 1u8) }
pub fn signed(s: &Store, i: i32) -> Option<Rc<Item>> {
    if i < 0 {return None;}
    s.events.borrow().get(i as usize).cloned()
}
pub fn list(s: &Store, i: usize) -> Option<Rc<Item>> { s.view().list.get(i).cloned() }
pub fn key(s: &Store, x:i32, y:i32) -> Option<Rc<Item>> { s.view().by_key.get(&(y,x)).cloned() }
pub fn name(s: &Store, k:&str) -> Option<Pair> { s.view().by_name.get(k).cloned() }
pub fn find(s: &Store, i:i32) -> Option<Rc<Item>> { s.view().find(i).cloned() }
pub fn forward(s: &Store, i: usize) -> Option<Rc<Item>> { event(s, i) }
pub fn tracked(s: &Store, i: usize) -> Option<Rc<Item>> { s.view().tracked(i).cloned() }
pub fn wrong(s: &Store, i: i32, j: i32) -> Option<Rc<Item>> {
    if i < 0 {return None;}
    s.events.borrow().get(j as usize).cloned()
}
pub fn wrong_bound(s: &Store, i: i32) -> Option<Rc<Item>> {
    if i < 1 {return None;}
    s.events.borrow().get(i as usize).cloned()
}
pub fn side(s: &Store, i: usize) -> Option<Rc<Item>> { s.events.borrow().get({println!("side");i}).cloned() }
impl Grid {
    fn indexed<const N: usize>(&self, i: usize) -> Option<&Rc<Item>> { self.list.get(i + N) }
}
pub fn const_arg(s:&Store, i:usize) -> Option<Rc<Item>> { s.view().indexed::<1>(i).cloned() }
pub struct Custom(Rc<Item>);
impl Clone for Custom { fn clone(&self) -> Self { panic!("custom") } }
pub struct Others(RefCell<Vec<Custom>>);
pub fn custom(s:&Others, i:usize) -> Option<Custom> { s.0.borrow().get(i).cloned() }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("wrong", "wrong_bound", "side", "tracked", "const_arg", "custom"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "indexed"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        store = re.search(r"fn event\(s: (\w+)", code)[1]
        bridge = [r"""
namespace baport
extern service Host {
    fn start_query(token: u64, op: i32) -> bool = "start_query"
    fn select_query(token: u64, i: u64, a: i32, b: i32) -> i32 = "select_query"
    fn copy_query(token: u64) -> i32 = "copy_query"
}
fn text_code(k: str) -> i32 {
    if k == "界\u{0}β" { 1 } else if k == "" { 0 } else { assert false }
}
"""]
        layers = []
        for op, (fun, key, values) in enumerate([
                ("event", "k: u64", "k, 0, 0"),
                ("list", "k: u64", "k, 0, 0"),
                ("key", "k: i32, second: i32", "0u64, k, second"),
                ("name", "k: str", "0u64, text_code(k), 0"),
                ("find", "k: i32", "0u64, k, 0")]):
            self.assertIsNone(functions[fun]["todo"], fun)
            service, = functions[fun]["needs"]
            self.assertTrue(service.startswith("BaGuardLookup"))
            layer = f"Lookup{op}"
            layers.append(layer)
            owner = service.replace("BaGuardLookup", "BaLookupOwner")
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn borrow(token: u64) -> Option<{service}Lease> {{
        if Host.start_query(token, {op}) {{ .Some(move {service}Lease {{ ticket: token }}) }}
        else {{ .None }}
    }}
    fn select(move guard: {service}Lease, {key}) -> Option<{service}Hit> {{
        let {service}Lease {{ ticket: token }} = move guard
        let status = Host.select_query(token, {values})
        assert status >= 0
        if status == 1 {{ .Some(move {service}Hit {{ ticket: token }}) }} else {{ .None }}
    }}
    fn copyHit(move hit: {service}Hit) -> {owner} {{
        let {service}Hit {{ ticket: token }} = move hit
        {owner} {{ ticket: Host.copy_query(token).to_u64() }}
    }}
}}""")
        arms = []
        for mode, call in enumerate([
                "event(s, i)", "signed(s, index)", "forward(s, i)", "list(s, i)",
                "key(s, index, 7)", "name(s, k)", "find(s, index)",
                "indexed<u8>(s, i, move 1u8)", instance["name"] + "(s, i, 1u8)"]):
            fun = "indexed" if mode >= 7 else call.split("(")[0]
            self.assertIsNone(functions[fun]["todo"], fun)
            owner = re.search(r"fn " + fun + r"(?:<[^>]+>)?\(.*?\) -> Option<(\w+)>", code)[1]
            arms.append(f"""if mode == {mode} {{
                match move {call} {{
                    .None => 0,
                    .Some(v) => {{
                        let {owner} {{ ticket: id }} = move v
                        id.to_i32()
                    }}
                }}
            }}""")
        bridge.append(rf"""
@export("query")
pub fn query(token: u64, mode: i32, index: i32, i: u64) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {store} {{ token: token }}
            let k = if index == 1 {{ "界\u{{0}}β" }} else {{ "" }}
            {" else ".join(arms)} else {{ assert false }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "guarded_lookup_host.rs",
                            ["query", "start_query", "select_query", "copy_query"])

    def test_derived_guard_clone(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::{Rc, Weak}};

type Log = Rc<RefCell<Vec<(u8, bool)>>>;
struct Observe {
    owner: Weak<Store>,
    log: Log,
    id: u8,
    fail: bool,
}
impl Observe {
    fn record(&self, event: u8) {
        let busy = self.owner.upgrade().is_some_and(|s| s.item.try_borrow_mut().is_err());
        self.log.borrow_mut().push((event + self.id, busy));
    }
}
impl Clone for Observe {
    fn clone(&self) -> Self {
        self.record(10);
        assert!(!self.fail);
        Observe {
            owner: self.owner.clone(),
            log: self.log.clone(),
            id: self.id,
            fail: false,
        }
    }
}
impl Drop for Observe {
    fn drop(&mut self) { self.record(20); }
}
#[derive(Clone)]
enum Entry {
    Empty,
    Data(Observe, Rc<str>, Vec<u8>, Observe),
}
struct Store { item: RefCell<Option<Entry>> }
fn snapshot<T: Copy>(s: &Store, _tag: T) -> Option<Entry> { s.item.borrow().clone() }
fn forward(s: &Store) -> Option<Entry> { snapshot(s, 5u8) }
fn outer(s: &Store) -> Option<Entry> { forward(s) }
fn exclusive(s: &Store) -> Option<Entry> { s.item.borrow_mut().clone() }
fn effect(s: &Store) -> Option<Entry> { println!("read"); s.item.borrow().clone() }
#[derive(Clone)]
pub struct Descriptor { pub name: Rc<str>, pub width: u32 }
pub struct Source(pub RefCell<Descriptor>, pub &'static str);
pub fn direct(s: &Source) -> Descriptor { s.0.borrow().clone() }
struct Fake;
#[automatically_derived]
impl Clone for Fake { fn clone(&self) -> Self { panic!("fake") } }
struct Decoy(RefCell<Option<Fake>>);
fn fake(s: &Decoy) -> Option<Fake> { s.0.borrow().clone() }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("exclusive", "effect", "fake"):
            self.assertTrue(functions[name]["todo"], name)
        for name in ("direct", "snapshot", "forward", "outer"):
            self.assertIsNone(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "snapshot"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        self.assertRegex(code, r"fn direct\(s: BaSharedInput\w+\) -> BaGuardResult")
        store, result = re.search(r"fn outer\(s: (\w+)\) -> Option<(\w+)>", code).groups()
        service, = functions["snapshot"]["needs"]
        lease = service + "Lease"
        bridge = f"""
namespace baport
extern service Host {{
    fn lock(token: u64) -> bool = "lock_entry"
    fn duplicate(token: u64) -> i32 = "duplicate"
}}
layer Access: {service} needs {{ Host }} {{
    fn borrow(token: u64) -> Option<{lease}> {{
        if Host.lock(token) {{ .Some(move {lease} {{ ticket: token }}) }} else {{ .None }}
    }}
    fn read(move guard: {lease}) -> Option<{result}> {{
        let {lease} {{ ticket: token }} = move guard
        let value = Host.duplicate(token)
        assert value >= 0
        if value == 0 {{ .None }} else {{ .Some(move {result} {{ ticket: value.to_u64() }}) }}
    }}
}}
@export("copy_entry")
pub fn copy_entry(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ Access }} {{
            let s = {store} {{ token: token }}
            let found = if mode == 0 {{ snapshot<u8>(s, move 5u8) }}
                else if mode == 1 {{ {instance["name"]}(s, 5u8) }}
                else if mode == 2 {{ forward(s) }}
                else {{ outer(s) }}
            match move found {{
                .None => 0,
                .Some(v) => {{ let {result} {{ ticket: id }} = move v; id.to_i32() }}
            }}
        }}
    }}
}}
"""
        self.run_owner_host(source, bridge, "guard_clone_host.rs",
                            ["lock_entry", "duplicate", "copy_entry"])

    def test_guarded_calls(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::{RefCell, RefMut}, rc::{Rc, Weak}};
type Events = Rc<RefCell<Vec<Rc<Item>>>>;
type Log = Rc<RefCell<Vec<(u8, bool)>>>;
pub struct Item {
    id: u8,
    owner: Weak<RefCell<Vec<Rc<Item>>>>,
    log: Log,
    fail: bool,
}
impl Drop for Item {
    fn drop(&mut self) {
        let locked = self.owner.upgrade().is_some_and(|c| c.try_borrow().is_err());
        self.log.borrow_mut().push((self.id, locked));
        assert!(!self.fail);
    }
}
#[derive(Clone)]
pub struct Pair(Rc<Item>, Rc<dyn std::any::Any>);
pub struct Queue(Vec<Pair>);
impl Queue {
    fn snapshot(&self) -> Vec<Pair> { self.0.clone() }
    fn reset(&mut self) { self.0.clear() }
    #[track_caller]
    fn tracked(&mut self) { self.0.clear() }
}
pub struct State { queue: Queue }
pub struct Store {
    events: Events,
    other: Events,
    state: RefCell<State>,
}
impl Store {
    fn edit(&self) -> RefMut<'_, State> { self.state.borrow_mut() }
    fn noisy(&self) -> RefMut<'_, State> {
        self.events.borrow_mut().clear();
        self.state.borrow_mut()
    }
}
pub fn purge<T: Copy>(s: &Store, _v: T) { s.events.borrow_mut().clear(); }
pub fn clear(s: &Store) { purge(s, 1u8) }
pub fn forward(s: &Store) { clear(s) }
pub fn alternate(s: &Store) { s.other.borrow_mut().clear() }
pub fn count(s: &Store) -> usize { s.events.borrow().len() }
pub fn copies(s: &Store) -> Vec<Rc<Item>> { s.events.borrow().clone() }
pub fn snapshot(s: &Store) -> Vec<Pair> { s.state.borrow().queue.snapshot() }
pub fn reset(s: &Store) { s.edit().queue.reset(); }
pub fn tracked(s: &Store) { s.edit().queue.tracked() }
pub fn noisy(s: &Store) { s.noisy().queue.reset() }
pub fn side(s: &Store) { s.events.borrow_mut().clear(); println!("side"); }
pub fn wrong(s: &Store) -> usize { s.events.borrow_mut().len() }
pub fn leak(s: &Store) -> *const Rc<Item> { s.events.borrow().as_ptr() }
pub struct Proxy(Queue);
impl std::ops::Deref for Proxy {
    type Target = Queue;
    fn deref(&self) -> &Queue { panic!("proxy") }
}
pub struct Wrapper(RefCell<Proxy>);
pub fn proxy(s: &Wrapper) -> Vec<Pair> { s.0.borrow().snapshot() }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("tracked", "noisy", "side", "wrong", "leak", "proxy"):
            self.assertTrue(functions[name]["todo"], name)
        for name in ("clear", "forward", "count"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertFalse(functions["count"]["needs"])
        instance, = [f for f in report["instances"] if f["rust"] == "purge"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        store = re.search(r"fn clear\(s: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(token: u64, op: i32) -> bool = "acquire"
    fn consume(token: u64, op: i32) -> i32 = "consume"
}
"""]
        layers = []
        results = {}
        for op, name in enumerate(("purge", "alternate", "reset", "copies", "snapshot")):
            self.assertIsNone(functions[name]["todo"], name)
            service, = functions[name]["needs"]
            self.assertTrue(service.startswith("BaGuardCall"), name)
            lease = service + "Lease"
            layer = f"GuardLayer{op}"
            layers.append(layer)
            borrow, invoke = ("borrowMut", "invoke") if op < 3 else ("borrow", "read")
            result, transfer = "()", ""
            if op >= 3:
                result = re.search(r"fn " + name + r"\(s: \w+\) -> (\w+)", code)[1]
                results[name] = result
                transfer = f"{result} {{ ticket: id.to_u64() }}"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn {borrow}(token: u64) -> Option<{lease}> {{
        if Host.acquire(token, {op}) {{ .Some(move {lease} {{ ticket: token }}) }} else {{ .None }}
    }}
    fn {invoke}(move guard: {lease}) -> {result} {{
        let {lease} {{ ticket: token }} = move guard
        let id = Host.consume(token, {op})
        assert id > 0
        {transfer}
    }}
}}""")
        bridge.append(f"""
@export("guarded")
pub fn guarded(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {store} {{ token: token }}
            if mode == 6 {{
                let {results["copies"]} {{ ticket: id }} = move copies(s)
                id.to_i32()
            }} else if mode == 7 {{
                let {results["snapshot"]} {{ ticket: id }} = move snapshot(s)
                id.to_i32()
            }} else {{
                if mode == 0 {{ purge<u8>(s, move 1u8) }}
                else if mode == 1 {{ {instance["name"]}(s, 1u8) }}
                else if mode == 2 {{ clear(s) }}
                else if mode == 3 {{ forward(s) }}
                else if mode == 4 {{ alternate(s) }}
                else {{ reset(s) }}
                1
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "guarded_call_host.rs",
                            ["guarded", "acquire", "consume"])

    def test_shared_read(self):
        source = r"""
#![allow(dead_code)]
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub struct Data {
    pub value: i32,
    pub trace: Cell<u32>,
    pub parent: Option<Link>,
    pub group: Vec<Handle>,
    pub manual: Option<Manual>,
}
#[derive(Clone)]
pub struct Link(Handle);
pub struct Manual(Handle);
impl Clone for Manual {
    fn clone(&self) -> Self { panic!("untrusted clone") }
}
impl Data {
    pub fn compute(&self, a: i32, b: i32) -> i32 {
        self.trace.set(self.trace.get() + 1);
        assert!(a != 13);
        self.value.wrapping_add(a).wrapping_sub(b)
    }
    #[track_caller]
    pub fn tracked(&self) -> i32 {
        self.value
    }
}
type Handle = Rc<RefCell<Data>>;
pub struct Store {
    pub first: Handle,
    pub second: Handle,
    pub label: RefCell<Option<String>>,
    pub active: RefCell<Option<Handle>>,
}
pub struct Window<'a>(pub &'a Store);
impl Store {
    fn view(&self) -> std::cell::Ref<'_, Data> { self.first.borrow() }
    fn noisy(&self) -> std::cell::Ref<'_, Data> {
        self.first.borrow().trace.set(73);
        self.first.borrow()
    }
    #[track_caller]
    fn tracked_view(&self) -> std::cell::Ref<'_, Data> { self.first.borrow() }
}
pub fn parent<T: Copy>(s: &Store, _tag: T) -> Option<Link> { s.view().parent.clone() }
pub fn link(s: &Store) -> Option<Link> { parent(s, 1u8) }
pub fn link_outer(s: &Store) -> Option<Link> { link(s) }
pub fn present(s: &Store) -> bool { s.view().parent.is_some() }
pub fn group(s: &Store) -> Vec<Handle> { s.first.borrow().group.clone() }
pub fn count(s: &Store) -> usize { s.view().group.len() }
pub fn noisy(s: &Store) -> Option<Link> { s.noisy().parent.clone() }
pub fn custom_field(s: &Store) -> Option<Manual> { s.view().manual.clone() }
pub fn tracked_field(s: &Store) -> Option<Link> { s.tracked_view().parent.clone() }
pub fn writing(s: &Store) -> Option<Link> { s.first.borrow_mut().parent.clone() }
pub fn tagged<T: Copy>(s: &Store, x: i32, y: i32, _tag: T) -> i32 {
    s.first.borrow().compute(y, x)
}
pub fn middle(s: &Store, x: i32, y: i32) -> i32 {
    tagged(s, x, y, 2u8)
}
pub fn outer(s: &Store, x: i32, y: i32) -> i32 {
    middle(s, x, y)
}
pub fn left(s: &Store) -> i32 {
    s.first.borrow().value
}
pub fn right(s: &Store) -> i32 {
    s.second.borrow().value
}
pub fn nested(w: &Window<'_>) -> i32 {
    w.0.second.borrow().value
}
pub fn read_label(s: &Store) -> Option<String> {
    s.label.borrow().clone()
}
pub fn active(s: &Store) -> Option<Handle> {
    s.active.borrow().clone()
}
pub fn tracked(s: &Store) -> i32 {
    s.first.borrow().tracked()
}
pub fn bad(s: &Store, x: i32) -> i32 {
    s.first.borrow().compute(x, s.second.borrow().value)
}
pub fn side(s: &Store) -> i32 {
    s.first.borrow_mut().value = 1;
    s.first.borrow().value
}
pub fn leak(s: &Store) -> std::cell::Ref<'_, Data> {
    s.first.borrow()
}
pub fn mutate(s: &Store) -> i32 {
    s.first.borrow_mut().value
}
pub fn switched(_s: &Store, t: &Store) -> i32 {
    left(t)
}
struct Proxy(Store);
impl std::ops::Deref for Proxy {
    type Target = Store;
    fn deref(&self) -> &Store { panic!("proxy") }
}
fn indirect(p:&Proxy) -> i32 { p.first.borrow().value }
struct Custom;
impl Clone for Custom { fn clone(&self) -> Self { panic!("custom clone") } }
struct Owner(RefCell<Custom>);
fn custom(o:&Owner) -> Custom { o.0.borrow().clone() }
struct Borrowed<'a>(RefCell<Rc<&'a str>>);
fn borrowed<'a>(o:&Borrowed<'a>) -> Rc<&'a str> { o.0.borrow().clone() }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("tagged", "middle", "outer", "left", "right", "nested", "read_label", "active",
                     "parent", "link", "link_outer", "group", "count", "present"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIsNone(functions["leak"]["todo"])
        self.assertRegex(functions["leak"]["needs"][0], r"^BaGetCellGuardShared")
        for name in ("tracked", "side", "mutate", "switched", "bad",
                     "indirect", "custom", "borrowed", "noisy", "custom_field",
                     "tracked_field", "writing"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        store = re.search(r"fn left\(s: (\w+)", code)[1]
        window = re.search(r"fn nested\(w: (\w+)", code)[1]
        owner, = re.findall(r"pub linear struct (BaSharedOwner\w+)", code)
        parent, = [f for f in report["instances"] if f["rust"] == "parent"]
        self.assertIsNone(parent["todo"])
        link_type = re.search(r"fn parent[^\n]*?Option<(BaGuardOwner\w+)>", code)[1]
        group_type = re.search(r"fn group\([^\n]*?-> (BaGuardOwner\w+)", code)[1]
        self.assertNotEqual(link_type, group_type)
        bridge = ["""
namespace baport
extern service Host {
    fn acquire(token: u64, op: i32) -> i32 = "acquire"
    fn consume(token: u64, a: i32, b: i32) -> i64 = "consume"
}
"""]
        layers = []
        for op, name in enumerate(("left", "right", "nested", "tagged", "read_label", "active",
                                   "parent", "group", "count", "present")):
            service, = functions[name]["needs"]
            lease = service + "Lease"
            layer = f"ReadLayer{op}"
            layers.append(layer)
            params, args = (", arg0: i32, arg1: i32", "arg0, arg1") if op == 3 else ("", "0, 0")
            result = "i32"
            body = "assert answer >= -2147483648i64\n        answer.to_i32()"
            if op == 4:
                result = "Option<str>"
                body = 'if answer == 0i64 { .None } else { .Some("鹿") }'
            if op in (5, 6):
                ty = owner if op == 5 else link_type
                result = f"Option<{ty}>"
                body = f"if answer == 0i64 {{ .None }} else {{ .Some(move {ty} {{ ticket: answer.to_u64() }}) }}"
            if op == 7:
                result = group_type
                body = f"{group_type} {{ ticket: answer.to_u64() }}"
            if op == 8:
                result, body = "u64", "answer.to_u64()"
            if op == 9:
                result, body = "bool", "answer != 0i64"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn borrow(token: u64) -> Option<{lease}> {{
        if Host.acquire(token, {op}) == 0 {{ .None }} else {{ .Some(move {lease} {{ ticket: token }}) }}
    }}
    fn read(move guard: {lease}{params}) -> {result} {{
        let {lease} {{ ticket: token }} = move guard
        let answer = Host.consume(token, {args})
        {body}
    }}
}}""")
        bridge.append(f"""
@export("shared_read")
pub fn shared_read(token: u64, mode: i32, x: i32, y: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {store} {{ token: token }}
            if mode == 0 {{ left(s) }}
            else if mode == 1 {{ right(s) }}
            else if mode == 2 {{ nested({window} {{ token: token }}) }}
            else if mode == 3 {{ tagged<u8>(s, x, y, move 2u8) }}
            else if mode == 4 {{ {instance['name']}(s, x, y, 2u8) }}
            else if mode == 5 {{ middle(s, x, y) }}
            else if mode == 6 {{ outer(s, x, y) }}
            else if mode == 7 {{ if read_label(s).unwrap_or("") == "鹿" {{ 1 }} else {{ 0 }} }}
            else if mode == 13 {{
                let {group_type} {{ ticket: id }} = move group(s)
                id.to_i32()
            }}
            else if mode == 14 {{ count(s).to_i32() }}
            else if mode == 15 {{ if present(s) {{ 1 }} else {{ 0 }} }}
            else if mode > 8 {{
                let item = if mode == 9 {{ parent<u8>(s, move 1u8) }}
                    else if mode == 10 {{ {parent["name"]}(s, 1u8) }}
                    else if mode == 11 {{ link(s) }} else {{ link_outer(s) }}
                match move item {{
                    .None => 0,
                    .Some(v) => {{ let {link_type} {{ ticket: id }} = move v; id.to_i32() }}
                }}
            }}
            else {{
                match move active(s) {{
                    .None => 0,
                    .Some(v) => {{ let {owner} {{ ticket: id }} = move v; id.to_i32() }}
                }}
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "shared_read_host.rs",
                            ["shared_read", "acquire", "consume"])

    def test_dynamic_output(self):
        source = r"""
#![allow(dead_code)]
use std::{any::Any, cell::RefCell, rc::Rc};
pub trait Dynamic: Any {
    fn inspect(&self) -> &dyn Any;
}
pub enum Atom {
    Empty,
    Object(Rc<dyn Dynamic>),
}
pub struct Payload(pub Rc<RefCell<Vec<u8>>>);
pub struct Boxed(pub Rc<RefCell<Payload>>);
pub struct Number(pub i32);
impl Dynamic for Boxed {
    fn inspect(&self) -> &dyn Any {
        self
    }
}
impl Dynamic for Number {
    fn inspect(&self) -> &dyn Any {
        self
    }
}
pub fn convert<T: Copy>(p: Payload, _tag: T) -> Atom {
    Atom::Object(Rc::new(Boxed(Rc::new(RefCell::new(p)))))
}
pub fn middle(x: Payload) -> Atom {
    convert(x, 1u8)
}
pub fn outer(x: Payload) -> Atom {
    middle(x)
}
pub fn integer(i: i32) -> Atom {
    Atom::Object(Rc::new(Number(i)))
}
pub fn existing(n: Number) -> Atom {
    Atom::Object(Rc::new(n))
}
pub fn alias(a: Rc<RefCell<Payload>>) -> Atom {
    Atom::Object(Rc::new(Boxed(a)))
}
pub fn clone_inner(a: Rc<RefCell<Payload>>) -> Atom {
    Atom::Object(Rc::new(Boxed(a.clone())))
}
pub fn effect(a: Payload) -> Atom {
    a.0.borrow_mut().push(3);
    outer(a)
}
pub fn drop_result(a: Payload) {
    outer(a);
}
pub fn two(a: Payload, _other: Payload) -> Atom {
    outer(a)
}
pub fn wrap<T: Dynamic>(t: T) -> Atom {
    Atom::Object(Rc::new(t))
}
impl Drop for Payload {
    fn drop(&mut self) {
        self.0.borrow_mut().push(77);
        if self.0.borrow()[0] == 1 { panic!("drop payload") }
    }
}
pub fn discard(i: i32) { integer(i); }
pub fn changed(i: i32) -> Atom { integer(i+1) }
pub fn ignored(_a: Payload) -> Atom { integer(0) }
pub fn indirect(a: Payload, f: fn(Payload) -> Atom) -> Atom { f(a) }
pub fn borrowed(a: &Rc<RefCell<Payload>>) -> Atom { alias(a.clone()) }
pub fn decoy(a: Payload) -> Atom {
    fn new(p: Payload) -> Rc<RefCell<Payload>> {
        p.0.borrow_mut().push(44);
        Rc::new(RefCell::new(p))
    }
    Atom::Object(Rc::new(Boxed(new(a))))
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("convert", "middle", "outer", "integer", "alias", "existing"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("clone_inner", "effect", "drop_result", "two", "wrap", "discard",
                     "changed", "ignored", "indirect", "borrowed", "decoy"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "convert"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        output, = re.findall(r"pub linear struct (BaOwnedVariant\w+)", code)
        obj, = re.findall(r"pub linear struct (BaOwnedRc\w+)", code)
        bridge = ["""
namespace baport
extern service Host {
    fn advance(token: u64, op: i32) -> u64 = "advance"
    fn number(value: i32) -> u64 = "number"
}
"""]
        services = {}
        for name, ops in (("convert", [1, 2, 3]), ("alias", [3]),
                          ("integer", [0]), ("existing", [])):
            service, = functions[name]["needs"]
            services[name] = service
            bridge.append(f"layer Layer{service}: {service} needs {{ Host }} {{")
            current = service + "Input"
            for i, op in enumerate(ops):
                layer = service + "Layer" + str(i)
                if op == 0:
                    bridge.append(f"""
    fn wrap{i}(value: i32) -> {layer} {{
        {layer} {{ ticket: Host.number(value) }}
    }}""")
                else:
                    bridge.append(f"""
    fn wrap{i}(move value: {current}) -> {layer} {{
        let {current} {{ ticket: token }} = move value
        {layer} {{ ticket: Host.advance(token, {op}) }}
    }}""")
                current = layer
            bridge.append(f"""
    fn allocate(move value: {current}) -> {obj} {{
        let {current} {{ ticket: token }} = move value
        {obj} {{ ticket: Host.advance(token, 4) }}
    }}
}}""")
        layers = ", ".join("Layer" + service for service in services.values())
        arg = services["convert"] + "Input { ticket: token }"
        bridge.append(f"""
fn ticket(move out: {output}) -> u64 {{
    let {output} {{ object: obj }} = move out
    let {obj} {{ ticket: id }} = move obj
    id
}}
@export("construct")
pub fn construct(token: u64, mode: i32, n: i32) -> u64 {{
    provide {{ Host }} {{
        provide {{ {layers} }} {{
            if mode == 0 {{ ticket(move convert<u8>(move {arg}, move 1u8)) }}
            else if mode == 1 {{ ticket(move {instance['name']}(move {arg}, 1u8)) }}
            else if mode == 2 {{ ticket(move middle(move {arg})) }}
            else if mode == 3 {{ ticket(move outer(move {arg})) }}
            else if mode == 4 {{ ticket(move alias(move {services['alias']}Input {{ ticket: token }})) }}
            else if mode == 5 {{ ticket(move integer(n)) }}
            else {{ ticket(move existing(move {services['existing']}Input {{ ticket: token }})) }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "dynamic_output_host.rs",
                            ["construct", "advance", "number"])

    def test_dynamic_field(self):
        source = r"""
#![allow(dead_code)]
use std::{any::Any,cell::RefCell,rc::Rc};
pub trait Dynamic: Any {
    fn inspect(&self) -> &dyn Any;
    #[track_caller] fn tracked(&self) -> &dyn Any;
}
pub enum Atom {
    Empty,
    Code(i32),
    Object(Rc<dyn Dynamic>),
}
pub struct Frame {
    pub count: usize,
    pub make: fn() -> Atom,
    pub values: Vec<Atom>,
}
pub struct Target(pub Rc<RefCell<Vec<u8>>>, pub i32);
impl Frame {
    pub fn get(&self, i: usize) -> Atom {
        if i == 4 { return (self.make)(); }
        match &self.values[i] {
            Atom::Object(o) => Atom::Object(o.clone()),
            _ => Atom::Empty
        }
    }
}
pub type Handle = Rc<RefCell<Vec<u8>>>;
pub fn direct(atom: &Atom) -> Option<Handle> {
    match atom {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|t| t.0.clone()),
        _ => None,
    }
}
pub fn direct_alt(atom: &Atom) -> Option<Handle> {
    let Atom::Object(o) = atom else {return None;};
    o.inspect().downcast_ref::<Target>().map(|t| t.0.clone())
}
pub fn code(atom: &Atom) -> Option<i32> {
    match atom {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|t| t.1),
        _ => None,
    }
}
pub fn lookup<T: Copy>(frame: &Frame, i: usize, _tag:T) -> Option<Handle> {
    match frame.get(i) {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|t| t.0.clone()),
        _ => None,
    }
}
pub fn middle(frame: &Frame, i: usize) -> Option<Handle> { lookup(frame,i,2u8) }
pub fn outer(frame: &Frame, i: usize) -> Option<Handle> { middle(frame,i) }
pub fn tracked(atom: &Atom) -> Option<Handle> {
    match atom {
        Atom::Object(o) => o.tracked().downcast_ref::<Target>().map(|t| t.0.clone()),
        _ => None,
    }
}
pub fn wrong(_frame: &Frame, other: &Frame, i: usize) -> Option<Handle> { outer(other,i) }
pub fn effect(atom: &Atom) -> Option<Handle> {
    match atom {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|t| { t.0.borrow_mut().push(1); t.0.clone() }),
        _ => None,
    }
}
pub fn escape(atom: &Atom) -> Option<&Handle> {
    match atom {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|t| &t.0),
        _ => None,
    }
}
pub fn lost(frame: &Frame, i: usize) { outer(frame, i); }
pub fn captured(atom: &Atom, other: &Handle) -> Option<Handle> {
    match atom {
        Atom::Object(o) => o.inspect().downcast_ref::<Target>().map(|_| other.clone()),
        _ => None,
    }
}
pub fn guarded(atom: &Atom, flag: bool) -> Option<Handle> {
    match atom {
        Atom::Object(o) if flag => o.inspect().downcast_ref::<Target>().map(|t| t.0.clone()),
        _ => None,
    }
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("lookup", "middle", "outer", "direct", "direct_alt", "code"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("tracked", "wrong", "effect", "escape", "lost", "guarded", "captured"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "lookup"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        owner, = re.findall(r"pub linear struct (BaDynamicOwner\w+)", code)
        atom = re.search(r"fn direct\(atom: (\w+)", code)[1]
        frame = re.search(r"fn outer\(frame: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn select_atom(token: u64, indexed: i32, index: u64) -> i32 = "select_atom"
    fn cast_atom(token: u64) -> i32 = "cast_atom"
    fn finish_atom(token: u64, scalar: i32) -> u64 = "finish_atom"
}
"""]
        for name, layer in (("lookup", "Frame"), ("direct", "Atom"), ("code", "Code")):
            service, = functions[name]["needs"]
            lease = service + "Lease"
            params, args = (", index: u64", "1, index") if name == "lookup" else ("", "0, 0")
            bridge.append(f"""
layer {layer}Layer: {service} needs {{ Host }} {{
    fn select(token: u64{params}) -> Option<{lease}> {{
        let status = Host.select_atom(token, {args})
        assert status >= 0
        if status == 0 {{ .None }} else {{ .Some(move {lease} {{ ticket: token }}) }}
    }}
    fn downcast(move object: {lease}) -> Option<{lease}> {{
        let {lease} {{ ticket: token }} = move object
        let status = Host.cast_atom(token)
        assert status >= 0
        if status == 0 {{ .None }} else {{ .Some(move {lease} {{ ticket: token }}) }}
    }}""")
            if name == "code":
                bridge.append(f"""
    fn read(move object: {lease}) -> i32 {{
        let {lease} {{ ticket: token }} = move object
        Host.finish_atom(token, 1).to_i32()
    }}
}}""")
            else:
                bridge.append(f"""
    fn retain(move object: {lease}) -> {owner} {{
        let {lease} {{ ticket: token }} = move object
        let id = Host.finish_atom(token, 0)
        assert id != 0u64
        {owner} {{ ticket: id }}
    }}
}}""")
        bridge.append(f"""
fn ticket(move value: Option<{owner}>) -> u64 {{
    match move value {{
        .None => 0u64,
        .Some(v) => {{ let {owner} {{ ticket: id }} = move v; id }}
    }}
}}
@export("project")
pub fn project(token: u64, mode: i32, index: u64) -> u64 {{
    provide {{ Host }} {{
        provide {{ FrameLayer, AtomLayer, CodeLayer }} {{
            let atom = {atom} {{ token: token }}
            let frame = {frame} {{ token: token }}
            if mode == 0 {{ ticket(move direct(atom)) }}
            else if mode == 1 {{ ticket(move direct_alt(atom)) }}
            else if mode == 2 {{ code(atom).unwrap_or(0).to_u64() }}
            else if mode == 3 {{ ticket(move lookup<u8>(frame, index, move 2u8)) }}
            else if mode == 4 {{ ticket(move {instance["name"]}(frame, index, 2u8)) }}
            else {{ ticket(move outer(frame, index)) }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "dynamic_field_host.rs",
                            ["project", "select_atom", "cast_atom", "finish_atom"])

    def test_dynamic_predicate(self):
        source = r"""
#![allow(dead_code)]
use std::rc::Rc;
pub trait Labels {
    fn name(&self) -> &str;
    fn aliases(&self) -> &[&'static str];
    #[track_caller] fn tracked(&self) -> &str;
}
pub enum Kind {
    Empty,
    Label(Rc<dyn Labels>),
    Other(Rc<dyn Labels>),
}
const SPECIAL: &str = "λ\0a";
pub fn matches_label<T: Copy>(value: &Kind, key: &str, _tag: T) -> bool {
    match value {
        Kind::Label(o) => o.name() == key || o.aliases().contains(&key),
        _ => false,
    }
}
pub fn middle(value: &Kind, key: &str) -> bool { matches_label(value, key, 3u8) }
pub fn outer(value: &Kind, key: &str) -> bool { middle(value, key) }
pub fn fixed(value: &Kind) -> bool { outer(value, SPECIAL) }
pub fn alternate(value: &Kind, key: &str) -> bool {
    let Kind::Other(x) = value else { return true; };
    !(key == x.name()) && x.aliases().contains(&key)
}
pub fn tracked(value: &Kind, key: &str) -> bool {
    match value { Kind::Label(x) => x.tracked() == key, _ => false }
}
pub fn effect(value: &Kind, key: &str) -> bool {
    match value { Kind::Label(x) => x.name() == key, _ => { println!("miss"); false } }
}
pub fn guard(value: &Kind, key: &str) -> bool {
    match value { Kind::Label(x) if !key.is_empty() => x.name() == key, _ => false }
}
pub fn foreign(value: &Kind, other: &Rc<dyn Labels>, key: &str) -> bool {
    match value { Kind::Label(_) => other.name() == key, _ => false }
}
pub fn impure(value: &Kind, key: &str) -> bool {
    match value { Kind::Label(x) => x.name() == { println!("read"); key }, _ => false }
}
pub fn wrong(_a: &Kind, b: &Kind, key: &str) -> bool { outer(b, key) }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("matches_label", "middle", "outer", "fixed", "alternate"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("tracked", "effect", "guard", "foreign", "impure", "wrong"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "matches_label"]
        self.assertIsNone(instance["todo"])
        service, = functions["matches_label"]["needs"]
        for item in (instance, functions["middle"], functions["outer"], functions["fixed"]):
            self.assertEqual(item["needs"], [service])
        code = (self.port / "port.blood").read_text()
        kind = re.search(r"fn fixed\(value: (\w+)", code)[1]
        bridge = [r"""
namespace baport
extern service Host {
    fn test_label(token: u64, op: i32, key: i32) -> i32 = "test_label"
}
fn key_id(key: str) -> i32 {
    if key == "λ\u{0}a" { 0 } else if key == "" { 1 }
    else if key == "other" { 2 } else { assert false }
}
"""]
        for name, layer, select in (("matches_label", "Name", 0), ("alternate", "Other", 1)):
            provider, = functions[name]["needs"]
            bridge.append(f"""
layer {layer}Layer: {provider} needs {{ Host }} {{
    fn select(token: u64) -> bool {{ Host.test_label(token, {select}, -1) == 1 }}
    fn test0(token: u64, key: str) -> bool {{
        let result = Host.test_label(token, 2, key_id(key))
        assert result >= 0
        result == 1
    }}
    fn test1(token: u64, key: str) -> bool {{
        let result = Host.test_label(token, 3, key_id(key))
        assert result >= 0
        result == 1
    }}
}}""")
        bridge.append(f"""
@export("run_label")
pub fn run_label(token: u64, mode: i32, index: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ NameLayer, OtherLayer }} {{
            let value = {kind} {{ token: token }}
            let key = if index == 0 {{ "λ\\u{{0}}a" }} else if index == 1 {{ "" }} else {{ "other" }}
            let result = if mode == 0 {{ matches_label<u8>(value, key, move 3u8) }}
            else if mode == 1 {{ {instance["name"]}(value, key, 3u8) }}
            else if mode == 2 {{ middle(value, key) }}
            else if mode == 3 {{ outer(value, key) }}
            else if mode == 4 {{ fixed(value) }}
            else {{ alternate(value, key) }}
            if result {{ 1 }} else {{ 0 }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "dynamic_predicate_host.rs",
                            ["run_label", "test_label"])

    def test_dynamic_lookup(self):
        source = r"""
#![allow(dead_code)]
use std::{any::Any, cell::RefCell, rc::Rc};
pub trait Dynamic: Any { fn inspect(&self) -> &dyn Any; }
pub struct Frame { pub error: Handle, pub object: RefCell<Option<Rc<dyn Dynamic>>> }
pub struct Target(pub Handle, pub i32);
pub struct Failure(pub Handle);
pub type Handle = Rc<RefCell<Vec<u8>>>;
pub fn find<T: 'static>(f: &Frame) -> Result<Rc<dyn Dynamic>, Failure> {
    let o = f.object.borrow_mut().take().unwrap();
    if o.inspect().is::<T>() { Ok(o) } else { Err(Failure(f.error.clone())) }
}
pub fn apply<T: 'static, R>(f: &Frame, op: impl FnOnce(&T) -> R) -> Result<R, Failure> {
    let o = find::<T>(f)?;
    Ok(op(o.inspect().downcast_ref::<T>().unwrap()))
}
pub fn take<T: Copy>(f: &Frame, _v: T) -> Result<Handle, Failure> {
    apply::<Target, _>(f, |x| x.0.clone())
}
pub fn middle(f: &Frame) -> Result<Handle, Failure> { take(f, 42u8) }
pub fn outer(f: &Frame) -> Result<Handle, Failure> { middle(f) }
pub fn number(f: &Frame) -> Result<i32, Failure> { apply::<Target, _>(f, |x| x.1) }
pub fn captured(f: &Frame, h: &Handle) -> Result<Handle, Failure> {
    apply::<Target, _>(f, |_| h.clone())
}
pub fn effect(f: &Frame) -> Result<Handle, Failure> {
    apply::<Target, _>(f, |x| { x.0.borrow_mut().push(9); x.0.clone() })
}
pub fn side<T: 'static, R>(f: &Frame, op: impl FnOnce(&T) -> R) -> Result<R, Failure> {
    let o = find::<T>(f)?;
    f.error.borrow_mut().clear();
    Ok(op(o.inspect().downcast_ref::<T>().unwrap()))
}
pub fn side_call(f: &Frame) -> Result<Handle, Failure> { side::<Target, _>(f, |x| x.0.clone()) }
pub fn skip(f: &Frame) { let _ = middle(f); }
pub fn other(_f: &Frame, g: &Frame) -> Result<Handle, Failure> { outer(g) }
pub fn indirect(f: &Frame, op: fn(&Target) -> Handle) -> Result<Handle, Failure> {
    apply::<Target, _>(f, op)
}
pub fn changed<T: 'static, R>(f: &Frame, op: impl FnOnce(&T) -> R) -> Result<R, Failure> {
    let o = find::<i32>(f)?;
    Ok(op(o.inspect().downcast_ref::<T>().unwrap()))
}
pub fn wrong(f: &Frame) -> Result<Handle, Failure> { changed::<Target, _>(f, |x| x.0.clone()) }
pub fn hidden<T: 'static, R>(f: &Frame, op: impl FnOnce(&T) -> R) -> Result<R, Failure> {
    let o = find::<T>(f)?;
    ({ f.error.borrow_mut().clear(); Ok })(op(o.inspect().downcast_ref::<T>().unwrap()))
}
pub fn unsafe_ok(f: &Frame) -> Result<Handle, Failure> { hidden::<Target, _>(f, |x| x.0.clone()) }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("take", "middle", "outer", "number"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("captured", "effect", "side_call", "skip", "other", "indirect", "wrong", "unsafe_ok"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "take"]
        self.assertIsNone(instance["todo"])
        code = (self.port / "port.blood").read_text()
        owner, = re.findall(r"pub linear struct (BaDynamicOwner\w+)", code)
        error, = re.findall(r"pub linear struct (BaDynamicError\w+)", code)
        frame = re.search(r"fn outer\(f: (\w+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn find_atom(token: u64) -> i32 = "find_atom"
    fn cast_atom(token: u64) -> i32 = "cast_atom"
    fn finish_atom(token: u64, scalar: i32) -> i32 = "finish_atom"
}
"""]
        for name, layer in (("take", "TakeLayer"), ("number", "NumberLayer")):
            service, = functions[name]["needs"]
            lease = service + "Lease"
            bridge.append(f"""
layer {layer}: {service} needs {{ Host }} {{
    fn lookup(token: u64) -> std.Result<{lease}, {error}> {{
        let status = Host.find_atom(token)
        assert status >= 0
        if status == 0 {{ .Err(move {error} {{ ticket: token }}) }}
        else {{ .Ok(move {lease} {{ ticket: token }}) }}
    }}
    fn downcast(move object: {lease}) -> Option<{lease}> {{
        let {lease} {{ ticket: token }} = move object
        let status = Host.cast_atom(token)
        assert status >= 0
        if status == 0 {{ .None }} else {{ .Some(move {lease} {{ ticket: token }}) }}
    }}""")
            if name == "take":
                bridge.append(f"""
    fn retain(move object: {lease}) -> {owner} {{
        let {lease} {{ ticket: token }} = move object
        assert Host.finish_atom(token, 0) == 1
        {owner} {{ ticket: token }}
    }}
}}""")
            else:
                bridge.append(f"""
    fn read(move object: {lease}) -> i32 {{
        let {lease} {{ ticket: token }} = move object
        let result = Host.finish_atom(token, 1)
        assert result != 0
        result
    }}
}}""")
        bridge.append(f"""
fn ticket(move value: std.Result<{owner}, {error}>, token: u64) -> i32 {{
    match move value {{
        .Err(e) => {{ let {error} {{ ticket: id }} = move e; assert id == token; 0 }},
        .Ok(v) => {{ let {owner} {{ ticket: id }} = move v; assert id == token; 1 }}
    }}
}}
@export("project")
pub fn project(token: u64, mode: i32) -> i32 {{
    provide {{ Host }} {{
        provide {{ TakeLayer, NumberLayer }} {{
            let frame = {frame} {{ token: token }}
            if mode == 0 {{ ticket(move take<u8>(frame, move 42u8), token) }}
            else if mode == 1 {{ ticket(move {instance["name"]}(frame, 42u8), token) }}
            else if mode == 2 {{ ticket(move middle(frame), token) }}
            else if mode == 3 {{ ticket(move outer(frame), token) }}
            else {{
                match move number(frame) {{
                    .Ok(v) => v,
                    .Err(e) => {{ let {error} {{ ticket: id }} = move e; assert id == token; 0 }}
                }}
            }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "dynamic_lookup_host.rs",
                            ["project", "find_atom", "cast_atom", "finish_atom"])

    def test_indexed_rc_text(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
pub struct Source {
    pub offset: usize,
    text: Rc<str>,
    events: Rc<RefCell<Vec<usize>>>,
}
pub fn load(s: &Source, i: usize) -> Option<Rc<str>> {
    s.events.borrow_mut().extend([i, Rc::strong_count(&s.text)]);
    match i {
        0 => None,
        1 => Some(s.text.clone()),
        2 => Some(Rc::from("")),
        3 => panic!("read"),
        _ => Some(Rc::from(format!("n={i}"))),
    }
}
pub fn read<T: Copy>(s: &Source, i: usize, _tag: T) -> Option<String> {
    load(s, i).map(|value| value.to_string())
}
pub fn middle(s: &Source, i: usize) -> Option<String> { read(s, i, 2u8) }
pub fn outer(s: &Source, i: usize) -> Option<String> { middle(s, i) }
pub fn empty(s: &Source, i: usize) -> String {
    load(s, i).map(|value| value.to_string()).unwrap_or_default()
}
pub fn alt(s: &Source, i: usize) -> String {
    load(s, i).map_or_else(|| "無".to_string(), |value| value.to_string())
}
pub fn twice(s: &Source, i: usize) -> Option<String> {
    let _first = load(s, 1).map(|x| x.to_string());
    load(s, i).map(|x| x.to_string())
}
#[track_caller]
pub fn observed(s: &Source, i: usize) -> Option<Rc<str>> { load(s, i) }
pub fn tracked(s: &Source) -> Option<String> { observed(s, 0).map(|x| x.to_string()) }
pub fn capture(s: &Source) -> Option<String> { load(s, 0).map(|_| s.text.to_string()) }
pub fn alias(s: &Source) -> Option<String> { let t = s; load(t, 0).map(|x| x.to_string()) }
pub fn noisy(s: &Source) -> Option<String> {
    load(s, 0).map(|x| { s.events.borrow_mut().push(8); x.to_string() })
}
pub fn fallback(s: &Source) -> String {
    load(s, 0).map_or_else(|| { panic!("other") }, |x| x.to_string())
}
pub struct Special(Rc<str>);
impl Special { fn to_string(&self) -> String { panic!("overridden") } }
pub fn adapted(s: &Source, i: usize) -> Option<Special> { load(s, i).map(Special) }
pub fn custom(s: &Source) -> Option<String> { adapted(s, 0).map(|x| x.to_string()) }
"""
        report = self.translate(source)
        funcs = {f["rust"]: f for f in report["functions"]}
        for name in ("read", "middle", "outer", "empty", "alt", "twice"):
            self.assertIsNone(funcs[name]["todo"], (name, funcs[name]["todo"]))
            self.assertEqual(funcs[name]["needs"], funcs["read"]["needs"])
        for name in ("tracked", "capture", "alias", "noisy", "fallback", "custom"):
            self.assertTrue(funcs[name]["todo"], name)
        service, = funcs["read"]["needs"]
        instance, = [i for i in report["instances"] if i["rust"] == "read"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], [service])
        frame = re.search(r"fn read<[^>]+>\(s: (\w+)", (self.port / "port.blood").read_text())[1]
        bridge = r"""
namespace baport
extern service Host {
    fn get(token: u64, index: u64) -> i32 = "text_get"
    fn byte(token: u64, index: u64) -> i32 = "text_byte"
    fn emit(token: u64, byte: u8) = "text_emit"
}
layer Reader: SERVICE needs { Host } {
    fn get(token: u64, index: u64) -> Option<SERVICEOwner> {
        let status = Host.get(token, index)
        assert status >= 0
        if status == 0 { return .None }
        .Some(move SERVICEOwner { ticket: token })
    }
    fn into_text(move owner: SERVICEOwner) -> str {
        let SERVICEOwner { ticket: id } = move owner
        let bytes: Vec<u8> = Vec.new<u8>()
        loop {
            let b = Host.byte(id, bytes.len())
            if b < 0 { break }
            bytes.push(b.to_u8())
        }
        std.text.from_utf8_lossy(bytes[..])
    }
}
@export("invoke_text")
pub fn invoke_text(token: u64, mode: i32, i: u64) -> i32 {
    provide { Host } {
        provide { Reader } {
            let s = FRAME { token: token }
            let result: Option<str> = match mode {
                0 => read<u8>(s, i, move 2u8),
                1 => SPECIAL(s, i, 2u8),
                2 => outer(s, i),
                3 => .Some(empty(s, i)),
                4 => .Some(alt(s, i)),
                _ => twice(s, i)
            }
            match move result {
                .Some(value) => {
                    let bytes: [u8] = value
                    for b in bytes { Host.emit(token, b) }
                    return 1
                },
                .None => { return 0 }
            }
        }
    }
}
"""
        bridge = (bridge.replace("FRAME", frame).replace("SERVICE", service)
                  .replace("SPECIAL", instance["name"]))
        self.run_owner_host(source, bridge, "indexed_text_host.rs",
                            ["text_get", "text_byte", "text_emit", "invoke_text"])

    def test_keyed_variant_reads(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell,rc::Rc};
thread_local! { static LOG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; }
fn log(n: u8) { LOG.with_borrow_mut(|v| v.push(n)); }
pub struct Probe(u8, Option<Rc<RefCell<Vec<u8>>>>);
impl Drop for Probe {
    fn drop(&mut self) {
        log(self.0);
        log(std::thread::panicking() as u8);
        if self.0 == 13 { panic!("drop"); }
    }
}
pub enum Entry { Key(Probe), Number(f64), Flag(bool), Other(Probe), Word(Rc<str>) }
impl Entry {
    pub fn key(s: &str) -> Entry {
        log(1);
        let [code, ..] = s.as_bytes() else { panic!("key") };
        Entry::Key(Probe(*code, None))
    }
}
pub struct Store(Rc<RefCell<Vec<u8>>>);
impl Store {
    pub fn fetch(&self, k: &Entry) -> Entry {
        log(2);
        let Entry::Key(p) = k else { panic!("key") };
        self.0.borrow_mut().push(p.0);
        match p.0 {
            4 => panic!("getter"),
            5 | 6 => Entry::Other(Probe(p.0 + 7, Some(self.0.clone()))),
            7 => Entry::Flag(true),
            8 => Entry::Word(Rc::from("Δ\0")),
            9 => Entry::Number(f64::NAN),
            10 => Entry::Number(f64::INFINITY),
            _ => Entry::Number(p.0 as f64 - 77.75),
        }
    }
    pub fn plain(&self, key: &str) -> Entry { self.fetch(&Entry::key(key)) }
    #[track_caller]
    pub fn tracked(&self, key: &str) -> Entry { self.plain(key) }
}
pub fn number<T: Copy>(s: &Store, key: &str, _x: T) -> i32 {
    match s.fetch(&Entry::key(key)) { Entry::Number(x) => x as i32, _ => -1 }
}
pub fn middle(s: &Store, key: &str) -> i32 { number(s, key, 9u8) }
pub fn outer(s: &Store, key: &str) -> i32 { middle(s, key) }
pub fn flag(s: &Store, key: &str) -> bool { matches!(s.plain(key), Entry::Flag(true)) }
pub fn word(s: &Store, key: &str) -> Option<String> {
    match s.fetch(&Entry::key(key)) { Entry::Word(w) => Some(w.to_string()), _ => None }
}
pub fn plain(s: &Store, key: &str) -> f32 {
    match s.plain(key) { Entry::Number(x) => x as f32, _ => -1. }
}
pub fn guarded(s: &Store, key: &str) -> i32 {
    match s.plain(key) { Entry::Number(x) if x > 9. => x as i32, _ => -1 }
}
pub fn caller(s: &Store, key: &str) -> bool { matches!(s.tracked(key), Entry::Flag(true)) }
pub fn effect(s: &Store, key: &str) -> i32 {
    match s.plain(key) { Entry::Number(x) => x as i32, _ => { log(21); -1 } }
}
pub fn alias(s: &Store, key: &str) -> bool {
    let t = s;
    matches!(t.plain(key), Entry::Flag(true))
}
trait Lookup { fn lookup(&self, k: &str) -> Entry; }
impl Lookup for Store { fn lookup(&self, k: &str) -> Entry { self.plain(k) } }
pub fn via_trait(s: &Store, k: &str) -> bool { matches!(s.lookup(k), Entry::Flag(true)) }
pub fn converted(s: &Store, k: &String) -> bool { matches!(s.plain(k), Entry::Flag(true)) }
#[track_caller]
pub fn tracked(k: &str) -> Entry { Entry::key(k) }
pub fn wrong_key(s: &Store, k: &str) -> bool {
    matches!(s.plain(if k.is_empty() { "alt" } else { k }), Entry::Flag(true))
}
pub fn borrowed(s: &Store, k: &str) -> Option<Rc<str>> {
    match s.plain(k) { Entry::Word(w) => Some(w), _ => None }
}
pub fn two(s: &Store, k: &str) -> bool {
    match s.plain(k) { Entry::Number(x) => x > 0., Entry::Flag(x) => x, _ => false }
}
#[track_caller]
pub fn tracked_forward(s: &Store, k: &str) -> i32 { outer(s, k) }
pub fn tracked_key(s: &Store, k: &str) -> bool {
    matches!(s.fetch(&tracked(k)), Entry::Flag(true))
}
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("number", "middle", "outer", "plain", "flag", "word"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("caller", "guarded", "effect", "alias", "via_trait", "converted",
                     "tracked_key", "tracked_forward", "wrong_key", "borrowed", "two"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "number"]
        self.assertIsNone(instance["todo"])
        for f in (instance, functions["middle"], functions["outer"]):
            self.assertEqual(f["needs"], functions["number"]["needs"])
        bridge = [r"""
namespace baport
extern service Host {
    fn emit(token: u64, byte: u8) = "key_byte"
    fn fetch(token: u64, mode: i32) -> f64 = "keyed_read"
    fn byte(token: u64, index: u64) -> u8 = "word_byte"
}
fn readWord(token: u64, len: u64) -> str needs { Host } {
    let bytes: Vec<u8> = Vec.new<u8>()
    while bytes.len() < len { bytes.push(Host.byte(token, bytes.len())) }
    std.text.from_utf8_lossy(bytes[..])
}
"""]
        services = set()
        for i, (name, typ, present) in enumerate((
            ("number", "f64", "n"), ("flag", "bool", "n == 1.0f64"),
            ("word", "str", "readWord(token, n.to_u64())"), ("plain", "f64", "n"),
        )):
            service, = functions[name]["needs"]
            services.add(service)
            bridge.append(f"""
layer Read{i}: {service} needs {{ Host }} {{
    fn read(token: u64, key: str) -> Option<Option<{typ}>> {{
        let bytes: [u8] = key
        for b in bytes {{ Host.emit(token, b) }}
        let n = Host.fetch(token, {i})
        if n == -4000.0f64 {{ return .None }}
        let found: Option<{typ}> = if n == -3000.0f64 {{ .None }} else {{ .Some({present}) }}
        .Some(move found)
    }}
}}""")
        self.assertEqual(len(services), 4)
        owner = service.split("Get")[0]
        bridge.append(r"""
@export("keyed_call")
pub fn keyed_call(token: u64, mode: i32, code: i32) -> i32 {
    provide { Host } {
        provide { Read0, Read1, Read2, Read3 } {
            let s = OWNER { token: token }
            let buf: [u8; 4] = [code.to_u8(), 0u8, 206u8, 148u8]
            let key = if code == 0 { "" } else { std.text.from_utf8_lossy(buf[..]) }
            if mode == 0 { return number<u8>(s, key, move 9u8) }
            if mode == 1 { return SPECIAL(s, key, 9u8) }
            if mode == 2 { return middle(s, key) }
            if mode == 3 { return outer(s, key) }
            if mode == 4 { return if flag(s, key) { 1 } else { 0 } }
            if mode == 5 {
                return match move word(s, key) {
                    .Some(v) => { assert v == "Δ\u{0}"; 3 },
                    .None => -1,
                }
            }
            if mode == 6 { return plain(s, key).to_i32() }
            let result = outer(s, key)
            assert result != -76
            result
        }
    }
}
""".replace("OWNER", owner).replace("SPECIAL", instance["name"]))
        self.run_owner_host(source, "\n".join(bridge), "keyed_read_host.rs",
                            ["key_byte", "keyed_read", "keyed_call", "word_byte"])

    def test_indexed_temporary_conversion(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};

thread_local! { static LOG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; }
fn log(b: u8) { LOG.with_borrow_mut(|l| l.push(b)) }
pub struct Trace(Rc<RefCell<Vec<u8>>>, usize);
impl Drop for Trace {
    fn drop(&mut self) {
        log(128 + self.1 as u8);
        if self.1 == 4 { panic!("drop"); }
    }
}
pub enum Item { Absent, Active(Trace), Byte(u8) }
pub struct Source { offset: usize, data: Rc<RefCell<Vec<u8>>> }
impl Source {
    pub fn get(&self, i: usize) -> Item {
        log(i as u8);
        match i {
            0 => Item::Absent,
            3 => panic!("read"),
            _ => Item::Active(Trace(self.data.clone(), self.offset + i)),
        }
    }
    pub fn position(&self) -> usize { self.offset }
}
pub fn extract(v: &Item) -> Option<i32> {
    match v {
        Item::Active(t) => {
            log(Rc::strong_count(&t.0) as u8);
            let byte = t.0.borrow()[t.1];
            log(byte);
            if byte == 17 { panic!("conversion"); }
            Some(byte as i32 - 99)
        }
        _ => None,
    }
}
fn matches_byte(v: &Item) -> bool { matches!(v, Item::Byte(_)) }
fn read<T: Copy>(s: &Source, i: usize, _tag: T) -> i32 { extract(&s.get(i)).unwrap_or(13) }
fn wide(s: &Source, i: usize) -> i64 {
    match extract(&s.get(i)) { Some(n) => n as i64, None => 77 }
}
fn optional(s: &Source, i: usize) -> Option<i32> { extract(&s.get(i)) }
fn middle(s: &Source, i: usize) -> i32 { read(s, i, 2u8) }
fn outer(s: &Source, i: usize) -> i32 { middle(s, i) }
fn pair(s: &Source, i: usize) -> i32 { outer(s, i) + outer(s, i + 1) }
fn fallback() -> i32 { log(99); 0 }
fn effect(s: &Source, i: usize) -> i32 { extract(&s.get(i)).unwrap_or(fallback()) }
fn with_guard(s: &Source, i: usize) -> i32 {
    match extract(&s.get(i)) { Some(n) if fallback() == 0 => n, _ => 0 }
}
fn capture(s: &Source, i: usize) -> i32 { let f = || outer(s, i); f() }
fn alias(s: &Source, i: usize) -> i32 { let other = s; outer(other, i) }
fn escaped(s: &Source, i: usize) -> Item { s.get(i) }
fn wrong(s: &Source, i: usize) -> i32 { outer(s, i) + s.position() as i32 }
#[track_caller]
pub fn tracked(v: &Item) -> Option<i32> { log(28); extract(v) }
fn caller(s: &Source, i: usize) -> Option<i32> { tracked(&s.get(i)) }
trait Shadow { fn load(&self, i: usize) -> Item; }
impl Shadow for Source { fn load(&self, i: usize) -> Item { self.get(i) } }
fn via_trait(s: &Source, i: usize) -> Option<i32> { extract(&s.load(i)) }
struct Wrapper { inner: Source, id: usize }
impl std::ops::Deref for Wrapper {
    type Target = Source;
    fn deref(&self) -> &Source { log(19); &self.inner }
}
fn via_deref(s: &Wrapper, i: usize) -> Option<i32> { extract(&s.get(i)) }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        service, = functions["read"]["needs"]
        for name in ("read", "middle", "outer", "pair", "wide", "optional"):
            self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions[name]["needs"], [service])
        for name in ("effect", "with_guard", "capture", "alias", "escaped", "wrong",
                     "caller", "via_trait", "via_deref"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "read"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], [service])
        bridge = r"""
namespace baport
extern service Host {
    fn get(token: u64, index: u64) -> i64 = "indexed_load"
}
layer Reader: SERVICE needs { Host } {
    fn run(token: u64, index: u64) -> Option<Option<i32>> {
        let n = Host.get(token, index)
        if n == 9000i64 { return .None }
        let result: Option<i32> = if n == 9001i64 { .None } else { .Some(n.to_i32()) }
        .Some(result)
    }
}
@export("read_item")
pub fn read_item(token: u64, mode: i32, i: u64) -> i32 {
    provide { Host } {
        provide { Reader } {
            let s = OWNER { token: token }
            if mode == 0 { return read<u8>(s, i, move 2u8) }
            if mode == 1 { return SPECIAL(s, i, 2u8) }
            if mode == 2 { return outer(s, i) }
            if mode == 3 { return wide(s, i).to_i32() }
            if mode == 4 { return optional(s, i).unwrap_or(88) }
            pair(s, i)
        }
    }
}
"""
        bridge = bridge.replace("OWNER", service.split("Get")[0]).replace("SERVICE", service)
        self.run_owner_host(source, bridge.replace("SPECIAL", instance["name"]),
                            "indexed_read_host.rs", ["indexed_load", "read_item"])

    def test_clear_fields(self):
        source = r"""
#![allow(dead_code)]
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
};
type Bytes = Rc<RefCell<Vec<u8>>>;
pub struct Item {
    id: u8,
    bytes: Bytes,
    panic_at: u8,
}
impl Drop for Item {
    fn drop(&mut self) {
        self.bytes.borrow_mut().push(self.id);
        assert_ne!(self.id, self.panic_at);
    }
}
pub struct Bin {
    first: Vec<Item>,
    queue: VecDeque<Item>,
    table: HashMap<u8, Item>,
    keys: HashSet<u8>,
}
pub struct Record {
    bin: Bin,
    other: Bytes,
}
pub fn empty<T: Copy>(s: &mut Record, n: i32, _arg: T) -> Result<usize, i32> {
    let count = s.bin.first.len();
    if n == 5 {
        return Err(n);
    }
    s.bin.first.clear();
    assert!(n != 9);
    if !s.bin.queue.is_empty() {
        s.bin.queue.clear();
    }
    s.bin.table.clear();
    s.bin.keys.clear();
    Ok(count + s.bin.first.len())
}
pub fn inner(s: &mut Record, n: i32) -> Result<usize, i32> {
    empty(s, n, 3u8)
}
pub fn outer(s: &mut Record, n: i32) -> Result<usize, i32> {
    inner(s, n)
}
pub fn one(s: &mut Record) {
    s.bin.first.clear();
}
pub fn alias(s: &mut Record) {
    let b = &mut s.bin;
    b.first.clear();
}
pub fn change(_s: &mut Record, t: &mut Record) {
    one(t);
}
pub struct Mock(Bytes);
impl Mock {
    fn clear(&mut self) {
        panic!("not a collection")
    }
}
pub struct Other {
    bin: Mock,
}
pub fn fake(s: &mut Other) {
    s.bin.clear();
}
pub struct Wrapper(Bin);
impl std::ops::Deref for Wrapper {
    type Target = Bin;
    fn deref(&self) -> &Bin {
        &self.0
    }
}
impl std::ops::DerefMut for Wrapper {
    fn deref_mut(&mut self) -> &mut Bin {
        panic!("effect")
    }
}
pub struct Custom {
    wrapper: Wrapper,
}
pub fn hidden(s: &mut Custom) {
    s.wrapper.first.clear();
}
#[track_caller]
pub fn tracked(s: &mut Record) {
    s.bin.queue.clear();
}
pub struct Simple {
    bytes: Vec<u8>,
}
pub fn visible(s: &mut Simple) {
    s.bytes.clear();
}
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("empty", "inner", "outer", "one", "visible"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("alias", "change", "fake", "hidden", "tracked"):
            self.assertTrue(functions[name]["todo"], name)
        self.assertFalse(functions["visible"]["needs"])
        instance, = [f for f in report["instances"] if f["rust"] == "empty"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], functions["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        owner = re.search(r"fn one\(mut s: (BaCollectionMut\d+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn access(token: u64, kind: i32) -> u64 = "clear_op"
}
"""]
        layers = []
        operations = [("first", "Len"), ("first", "Clear"), ("queue", "Len"),
                      ("queue", "Clear"), ("table", "Clear"), ("keys", "Clear")]
        for i, (field, action) in enumerate(operations):
            path = f"Record::bin -> Bin::{field}"
            pattern = rf"pub service ({owner}At\w+{action}) \{{\s*// {re.escape(path)}\n"
            service = re.search(pattern, code)[1]
            layer = f"Access{i}"
            layers.append(layer)
            output = "bool" if action == "Clear" else "u64"
            test = " != 0u64" if action == "Clear" else ""
            bridge.append(f"""layer {layer}: {service} needs {{ Host }} {{
                fn run(token: u64) -> {output} {{ Host.access(token, {i}){test} }}
            }}""")
        bridge.append(f"""
@export("reset_fields")
pub fn reset_fields(token: u64, mode: i32, n: i32) -> i64 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {owner} {{ token: token }}
            try {{
                let value = if mode == 0 {{ empty<u8>(mut s, n, move 3u8)? }}
                    else if mode == 1 {{ {instance["name"]}(mut s, n, 3u8)? }}
                    else if mode == 2 {{ inner(mut s, n)? }}
                    else {{ outer(mut s, n)? }}
                value.to_i64()
            }} catch {{ BaError0 {{ value: error }} => error.to_i64() + 4294967296i64 }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "clear_fields_host.rs",
                            ["reset_fields", "clear_op"])

    def test_collection_fields(self):
        source = r"""
#![allow(dead_code)]
use std::{rc::Rc, cell::RefCell, collections::{HashMap,VecDeque}};
type Handle = Rc<RefCell<Vec<u8>>>;
pub struct Layout { pending: VecDeque<Handle>, items: Vec<Handle>, hook: Option<Handle>, index: HashMap<String,Handle> }
pub struct State { layout: Layout, extra: u32 }
pub fn count(s:&State) -> usize { s.layout.pending.len() }
pub fn busy(s:&State) -> bool { !s.layout.pending.is_empty() || !s.layout.items.is_empty() }
pub fn idle(s:&State) -> bool { s.layout.hook.is_none() && s.layout.index.is_empty() }
pub fn run<T:Copy>(s:&State, n:i32, _tag:T) -> Result<usize,i32> {
    if s.layout.hook.is_some() { return Err(n); }
    if busy(s) { return Ok(count(s)); }
    assert!(n != 13);
    Ok(s.layout.items.len() + s.layout.index.len())
}
pub fn middle(s:&State,n:i32) -> Result<usize,i32> { run(s,n,4u8) }
pub fn outer(s:&State,n:i32) -> Result<usize,i32> { middle(s,n) }
pub fn direct(s:&Layout) -> usize { s.items.len() }
pub fn direct_some(s:&Layout) -> bool { s.hook.is_some() }
pub fn changed(_s:&State, other:&State) -> usize { count(other) }
pub fn capture(s:&State) -> bool { let f = || s.layout.items.is_empty(); f() }
pub struct Fake(Handle);
impl Fake { fn len(&self) -> usize { panic!("fake") } }
pub struct Other { value: Fake }
pub fn fake(s:&Other) -> usize { s.value.len() }
pub struct Wrapper(Layout);
impl std::ops::Deref for Wrapper {
    type Target = Layout;
    fn deref(&self) -> &Layout { panic!("custom") }
}
pub struct Hidden { data: Wrapper }
pub fn custom(s:&Hidden) -> usize { s.data.items.len() }
#[track_caller]
pub fn tracked(s:&State) -> bool { s.layout.pending.is_empty() }
pub fn alias(s:&State) -> usize { let p = &s.layout; p.items.len() }
pub fn effect(s:&State) -> bool { s.layout.items[0].borrow_mut().clear(); busy(s) }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("busy", "idle", "count", "run", "middle", "outer", "direct", "direct_some"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("changed", "capture", "fake", "custom", "alias", "effect"):
            self.assertTrue(functions[name]["todo"], name)
        self.assertFalse(functions["tracked"]["needs"])
        instance, = [f for f in report["instances"] if f["rust"] == "run"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], functions["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        self.assertIn("fn direct(s: LayoutView) -> u64", code)
        self.assertIn("fn direct_some(s: LayoutView) -> bool", code)
        owner = re.search(r"fn busy\(s: (BaCollectionSlots\d+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn read(token: u64, kind: i32) -> u64 = "metadata_read"
}
"""]
        layers = []
        for i, field in enumerate(("pending", "items", "hook", "index")):
            action = "Present" if field == "hook" else "Len"
            path = f"State::layout -> Layout::{field}"
            pattern = rf"pub service ({owner}At\w+{action}) \{{\s*// {re.escape(path)}\n"
            service = re.search(pattern, code)[1]
            layer = f"Metadata{i}"
            layers.append(layer)
            output = "bool" if field == "hook" else "u64"
            test = " != 0u64" if field == "hook" else ""
            bridge.append(f"""layer {layer}: {service} needs {{ Host }} {{
                fn run(token: u64) -> {output} {{ Host.read(token, {i}){test} }}
            }}""")
        bridge.append(f"""
@export("query")
pub fn query(token: u64, mode: i32, n: i32) -> i64 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {owner} {{ token: token }}
            if mode == 4 {{ return if idle(s) {{ 1i64 }} else {{ 0i64 }} }}
            try {{
                let value = if mode == 0 {{ run<u8>(s, n, move 4u8)? }}
                    else if mode == 1 {{ {instance["name"]}(s, n, 4u8)? }}
                    else if mode == 2 {{ middle(s, n)? }}
                    else {{ outer(s, n)? }}
                value.to_i64()
            }} catch {{ BaError0 {{ value: error }} => error.to_i64() + 4294967296i64 }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "collection_fields_host.rs",
                            ["query", "metadata_read"])

    def test_shared_cell_fields(self):
        source = r"""
#![allow(dead_code)]
use std::{cell::{Cell, RefCell}, rc::Rc};
struct State { x: Cell<i32>, y: Cell<i32> }
pub struct Holder {
    first: Rc<State>,
    second: Rc<State>,
    count: Cell<i32>,
    extra: RefCell<Vec<String>>,
}
impl Holder {
    pub fn x(&self) -> i32 { self.first.x.get() }
    pub fn count(&self) -> i32 { self.count.get() }
    pub fn mark(&self, v: i32) { self.second.x.set(v); }
    pub fn run<T: Copy>(&self, n: i32, _tag: T) -> Result<i32, i32> {
        let old = self.x();
        self.mark(n);
        if n == 7 { return Err(old); }
        self.count.set(self.x());
        assert!(n != 13);
        self.first.y.set(self.count().wrapping_add(1));
        Ok(self.first.y.get())
    }
}
pub fn call(s: &Holder, n: i32) -> Result<i32, i32> { s.run(n, 4u8) }
pub fn outer(s: &Holder, n: i32) -> Result<i32, i32> { call(s, n) }
fn escape(s: &Holder) -> &Cell<i32> { &s.first.x }
fn mixed(s: &Holder) { s.count.set(1); s.extra.borrow_mut().clear(); }
fn capture(s: &Holder) -> i32 { let f = || s.first.x.get(); f() }
fn changed(_s: &Holder, other: &Holder) -> i32 { other.x() }
fn callback(s: &Holder, f: fn(&Holder) -> i32) -> i32 { f(s) }
struct Wrapped(Rc<State>);
impl std::ops::Deref for Wrapped {
    type Target = State;
    fn deref(&self) -> &State { panic!("custom") }
}
struct Proxy { inner: Wrapped, hidden: RefCell<Vec<String>> }
fn custom(p: &Proxy) -> i32 { p.inner.x.get() }
struct Fake;
impl Fake { fn get(&self) -> i32 { panic!("fake") } }
struct Other(Fake, RefCell<Vec<String>>);
fn mimic(o: &Other) -> i32 { o.0.get() }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("Holder::x", "Holder::count", "Holder::mark", "Holder::run", "call", "outer"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIsNone(functions["escape"]["todo"])
        self.assertRegex(functions["escape"]["needs"][0], r"^BaGetFieldLoan")
        for name in ("mixed", "capture", "changed", "callback", "custom"):
            self.assertTrue(functions[name]["todo"], name)
        self.assertFalse(any(s.startswith("BaCellSlots") for s in functions["mimic"]["needs"]))
        instance, = [f for f in report["instances"] if f["rust"] == "Holder::run"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], functions["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        owner = re.search(r"fn Holder_x\(this: (BaCellSlots\d+)", code)[1]
        bridge = ["""
namespace baport
extern service Host {
    fn cell_op(token: u64, kind: i32, value: i32) -> i32 = "cell_op"
}
"""]
        paths = [
            ("Holder::first -> State::x", "Get"),
            ("Holder::second -> State::x", "Set"),
            ("Holder::count", "Set"),
            ("Holder::count", "Get"),
            ("Holder::first -> State::y", "Set"),
            ("Holder::first -> State::y", "Get"),
        ]
        layers = []
        for i, (path, action) in enumerate(paths):
            pattern = rf"pub service ({owner}At\w+{action}) \{{\s*// {re.escape(path)}\n"
            service = re.search(pattern, code)[1]
            layer = f"Action{i}"
            layers.append(layer)
            if action == "Get":
                method = f"fn run(token: u64) -> i32 {{ Host.cell_op(token, {i}, 0) }}"
            else:
                method = f"fn run(token: u64, value: i32) {{ assert Host.cell_op(token, {i}, value) == 0 }}"
            bridge.append(f"layer {layer}: {service} needs {{ Host }} {{ {method} }}")
        bridge.append(f"""
@export("run_cell")
pub fn run_cell(token: u64, mode: i32, n: i32) -> i64 {{
    provide {{ Host }} {{
        provide {{ {", ".join(layers)} }} {{
            let s = {owner} {{ token: token }}
            try {{
                let value = if mode == 0 {{ Holder_run<u8>(s, n, move 4u8)? }}
                    else if mode == 1 {{ {instance["name"]}(s, n, 4u8)? }}
                    else if mode == 2 {{ call(s, n)? }}
                    else {{ outer(s, n)? }}
                value.to_i64()
            }} catch {{ BaError0 {{ value: error }} => error.to_i64() + 4294967296i64 }}
        }}
    }}
}}
""")
        self.run_owner_host(source, "\n".join(bridge), "cell_fields_host.rs", ["run_cell", "cell_op"])

    def test_shared_record_operations(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[derive(Clone)]
struct Stream {
    index: Rc<Cell<usize>>,
    expected: Rc<Vec<u8>>,
    data: Rc<RefCell<Vec<u8>>>,
    misses: Rc<RefCell<Vec<u8>>>,
}
impl Stream {
    fn record<T: Copy>(&mut self, x: u8, _tag: T) -> Result<u8, u8> {
        self.data.borrow_mut().push(x);
        let i = self.index.get();
        let Some(next) = self.expected.get(i).cloned() else {
            self.misses.borrow_mut().push(255);
            return Err(19);
        };
        self.index.set(i + 1);
        if x != next { self.misses.borrow_mut().push(next); }
        if x == 7 { panic!("committed byte"); }
        Ok(next)
    }
    fn rest(&self) -> usize { self.expected.len() - self.index.get() }
    fn bytes(&self) -> Vec<u8> { self.data.borrow().clone() }
}
fn middle(s: &mut Stream, x: u8) -> Result<u8, u8> { s.record(x, 0i32) }
fn outer(s: &mut Stream, x: u8) -> Result<u8, u8> { middle(s, x) }

struct Source { byte: u8 }
impl Source {
    fn pure(&self) -> u8 { self.byte }
    fn checked(&self) -> u8 { assert!(self.byte != 0); self.byte }
    fn effect(&self) -> u8 { indirect(self.byte) }
}
thread_local! { static COUNT: Cell<u8> = Cell::new(0); }
fn indirect(x: u8) -> u8 { COUNT.with(|c| c.set(x)); x }
fn ok(s: &Stream, input: Source) { s.data.borrow_mut().push(input.pure()); }
fn checked_push(s: &Stream, x: u8) {
    let input = Source { byte: x };
    s.data.borrow_mut().push(input.checked());
}
fn side(s: &Stream, input: Source) { s.data.borrow_mut().push(input.effect()); }
fn reentrant(s: &Stream) { s.data.borrow_mut().push(s.misses.borrow()[0]); }
fn overlap(s: &Stream) -> ((), Vec<u8>) { (s.data.borrow_mut().push(5), s.misses.borrow().clone()) }
fn moved(s: &mut Stream) { s.data = s.misses.clone(); }
fn escapes(s: &Stream) -> Rc<RefCell<Vec<u8>>> { s.data.clone() }
fn lost_clone(s: &Stream) { drop(escapes(s)); }
fn hidden(s: &Stream) -> usize { let read = || s.index.get(); read() }
fn observed(s: &Stream) -> usize { s.index.get() + Rc::strong_count(&s.data) }
struct Wrapper(Cell<usize>);
impl std::ops::Deref for Wrapper {
    type Target = Cell<usize>;
    fn deref(&self) -> &Self::Target { COUNT.set(2); &self.0 }
}
struct Wrapped { a: Rc<Wrapper>, b: Rc<Cell<usize>> }
fn coercion(s: &Wrapped) -> usize { s.b.get() + s.a.get() }
trait Shadow { fn get(&self) -> usize; }
impl Shadow for Rc<Cell<u32>> { fn get(&self) -> usize { panic!("trait") } }
struct Shadowed { a: Rc<Cell<u32>>, b: Rc<Cell<usize>> }
fn via_trait(s: &Shadowed) -> usize { s.a.get() }
struct Mimic;
impl Mimic { fn get(&self) -> usize { panic!("custom") } }
struct Fake { a: Rc<Mimic>, b: Rc<Cell<usize>> }
fn fake(s: &Fake) -> usize { s.b.get() + s.a.get() }
struct Dropped;
impl Drop for Dropped { fn drop(&mut self) { COUNT.set(1); } }
struct Owned { a: Rc<RefCell<Vec<Dropped>>>, b: Rc<Cell<usize>> }
fn drop_value(s: &Owned, v: Dropped) { s.a.borrow_mut().push(v); }
"""
        report = self.translate(source)
        functions = {f["rust"]: f for f in report["functions"]}
        for name in ("Stream::record", "Stream::rest", "Stream::bytes", "middle", "outer", "ok"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIsNone(functions["escapes"]["todo"])
        owner_service, = functions["escapes"]["needs"]
        self.assertTrue(owner_service.startswith("BaGetRcFieldOwner"))
        for name in ("side", "reentrant", "overlap", "moved", "lost_clone", "hidden", "observed",
                     "fake", "drop_value", "coercion", "via_trait"):
            self.assertTrue(functions[name]["todo"], name)
        self.assertIn("effectful argument", functions["side"]["todo"])
        instance, = [f for f in report["instances"] if f["rust"] == "Stream::record"]
        self.assertIsNone(instance["todo"])
        self.assertEqual(instance["needs"], functions["outer"]["needs"])
        code = (self.port / "port.blood").read_text()
        owner = re.search(r"fn Stream_rest\(this: (BaRcSlots\d+)\)", code)[1]
        bridge = r"""
namespace baport
extern service Host {
    fn op(token: u64, kind: i32, value: u64) -> i64 = "stream_op"
}
layer Position: OWNERAt0Get needs { Host } {
    fn run(token: u64) -> u64 { Host.op(token, 0, 0u64).to_u64() }
}
layer Advance: OWNERAt0Set needs { Host } {
    fn run(token: u64, value: u64) { assert Host.op(token, 1, value) == 1i64 }
}
layer Count: OWNERAt1Len needs { Host } {
    fn run(token: u64) -> u64 { Host.op(token, 2, 0u64).to_u64() }
}
layer Lookup: OWNERAt1Cloned needs { Host } {
    fn run(token: u64, index: u64) -> Option<u8> {
        let x = Host.op(token, 3, index)
        if x < 0i64 { .None } else { .Some(x.to_u8()) }
    }
}
layer Data: OWNERAt2Push needs { Host } {
    fn available(token: u64) -> bool { Host.op(token, 4, 0u64) == 1i64 }
    fn run(token: u64, value: u8) -> bool { Host.op(token, 5, value.to_u64()) == 1i64 }
}
layer Misses: OWNERAt3Push needs { Host } {
    fn available(token: u64) -> bool { Host.op(token, 6, 0u64) == 1i64 }
    fn run(token: u64, value: u8) -> bool { Host.op(token, 7, value.to_u64()) == 1i64 }
}
layer Snapshot: OWNERAt2Snapshot needs { Host } {
    fn run(token: u64) -> Option<Vec<u8>> {
        let n = Host.op(token, 8, 0u64)
        if n < 0i64 { return .None }
        let data: Vec<u8> = []
        let i = 0u64
        while i < n.to_u64() {
            data.push(Host.op(token, 9, i).to_u8())
            i += 1u64
        }
        .Some(move data)
    }
}
@export("record_byte")
pub fn record_byte(token: u64, mode: i32, x: u8) -> i32 {
    provide { Host } {
        provide { Position, Advance, Count, Lookup, Data, Misses, Snapshot } {
            let s = OWNER { token: token }
            if mode == 5 { checked_push(s, x); return 0 }
            if mode == 3 { return Stream_rest(s).to_i32() }
            if mode == 4 {
                let bytes = Stream_bytes(s)
                let sum = 0i32
                for b in bytes { sum += b.to_i32() }
                return sum
            }
            let v: u8 = try {
                if mode == 0 { Stream_record<i32>(mut s, x, move 0)? }
                else if mode == 1 { SPECIAL(mut s, x, 0)? }
                else { outer(mut s, x)? }
            } catch { BaError0 { value: error } => error }
            v.to_i32()
        }
    }
}
"""
        bridge = bridge.replace("OWNER", owner).replace("SPECIAL", instance["name"])
        self.run_owner_host(source, bridge, "rc_slots_host.rs", ["record_byte", "stream_op"])

    def test_mutex_statements(self):
        source = r"""
#![allow(dead_code)]
use std::sync::{Arc, Mutex};
pub struct Recorder(Vec<i32>);
impl Recorder {
    pub fn put(&mut self, x: i32, point: [i32; 2], pair: (i32, bool)) {
        self.0.extend([x, point[0], point[1], pair.0]);
        assert!(!pair.1);
    }
    #[track_caller]
    pub fn located(&mut self) { panic!() }
}
pub struct Mixer {
    left: Arc<Mutex<Recorder>>,
    right: Arc<Mutex<Recorder>>,
}
fn index(i: i32) -> Option<i32> {
    if i > 0 { Some(i - 1) } else { None }
}
impl Mixer {
    pub fn send(&mut self, i: i32, x: i32, first: bool, last: bool) {
        if let Some(n) = index(i) {
            self.left.lock().unwrap().put(n, [x, i], (7, first));
            self.right.lock().unwrap().put(x, [i, n], (9, last));
        }
        assert_ne!(x, -8);
    }
    fn located(&self) { self.left.lock().unwrap().located(); }
    fn computed(&self, n: i32) {
        self.left.lock().unwrap().put(9 / n, [n, n], (n, false));
    }
    fn conflict(&self, n: i32) {
        self.left.lock().unwrap().put(n, [n, n], (n, self.right.try_lock().is_ok()));
    }
    fn held(&self) { let mut guard = self.left.lock().unwrap(); guard.located(); }
    fn wrapped(&self, i: i32) {
        let _ = (self.left.lock().unwrap().put(i, [i, i], (i, false)), self.left.try_lock());
    }
    fn unchecked(&self, i: i32) {
        self.left.try_lock().unwrap().put(i, [i, i], (i, false));
    }
    fn inspected(&self, i: i32) {
        self.left.lock().unwrap().put(i, [i, i], (i, false));
        assert!(Arc::strong_count(&self.left) > 1);
    }
}
pub fn middle(m: &mut Mixer, i: i32, x: i32, first: bool, last: bool) {
    m.send(i, x, first, last);
}
pub fn outer(m: &mut Mixer, i: i32, x: i32, first: bool, last: bool) {
    middle(m, i, x, first, last);
}
struct Other(Mutex<Recorder>);
impl Other {
    fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Recorder>> {
        self.0.lock()
    }
}
struct Fake(Arc<Other>);
impl Fake {
    fn custom(&self, n: i32) {
        self.0.lock().unwrap().put(n, [n, n], (n, false));
    }
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("Mixer_located", "Mixer_computed", "Mixer_conflict", "Mixer_held",
                     "Mixer_wrapped", "Mixer_unchecked", "Mixer_inspected", "Fake_custom"):
            self.assertTrue(functions[name]["todo"], name)
        for name in ("Mixer_send", "middle", "outer"):
            self.assertIsNone(functions[name]["todo"], functions[name])
        left, right = sorted(functions["outer"]["needs"])
        owner = left.split("At")[0]
        self.assertTrue(owner.startswith("BaMutexMut"))
        bridge = r"""
namespace baport
extern service Host {
    fn emit(token: u64, side: i32, x: i32, a: i32, b: i32, c: i32, fail: bool) -> bool = "emit_locked"
}
layer Left: LEFT needs { Host } {
    fn run(token: u64, x: i32, p: [i32; 2], pair: (i32, bool)) -> bool {
        Host.emit(token, 0, x, p[0], p[1], pair.0, pair.1)
    }
}
layer Right: RIGHT needs { Host } {
    fn run(token: u64, x: i32, p: [i32; 2], pair: (i32, bool)) -> bool {
        Host.emit(token, 1, x, p[0], p[1], pair.0, pair.1)
    }
}
@export("send_locked")
pub fn send_locked(mode: i32, i: i32, x: i32, first: bool, last: bool) -> i32 {
    provide { Host } {
        provide { Left, Right } {
            let m = OWNER { token: 73u64 }
            if mode == 0 { Mixer_send(mut m, i, x, first, last) }
            else if mode == 1 { middle(mut m, i, x, first, last) }
            else { outer(mut m, i, x, first, last) }
            1
        }
    }
}
"""
        bridge = bridge.replace("LEFT", left).replace("RIGHT", right).replace("OWNER", owner)
        self.run_owner_host(source, bridge, "mutex_host.rs", ["emit_locked", "send_locked"])

    def test_mutex_callbacks(self):
        source = r"""
#![allow(dead_code)]
use std::sync::{Arc, Mutex, Weak};
pub struct Store {
    owner: Weak<Mutex<Bank>>,
    values: Vec<(u64, i32)>,
}
impl Store {
    pub fn save(&mut self, key: u64, x: i32) {
        let bank = self.owner.upgrade().unwrap();
        assert!(matches!(bank.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
        self.values.push((key, x));
        assert_ne!(x, -1);
    }
    pub fn push(&mut self, x: i32, key: u64, pair: [i32; 2]) {
        self.save(key, x);
        self.save(key, pair[0]);
        self.save(key, pair[1]);
    }
    #[track_caller]
    pub fn observe(&mut self, key: u64) { panic!() }
}
pub struct Bank { pub left: Store, pub right: Store }
pub struct Client(pub Arc<Mutex<Bank>>);
impl Client {
    fn select(&mut self, id: u64, call: impl FnOnce(&mut Store, u64)) {
        if id != 0 { call(&mut self.0.lock().unwrap().left, id - 1); }
    }
    fn subset(&mut self, id: u64, call: impl FnOnce(&mut Store, u64)) {
        if 7 <= id { call(&mut self.0.lock().unwrap().right, id - 5); }
    }
    fn wrong(&mut self, id: u64, call: impl FnOnce(&mut Store, u64)) {
        if id > 1 { call(&mut self.0.lock().unwrap().right, id - 3); }
    }
    fn after(&mut self, id: u64, call: impl FnOnce(&mut Store, u64)) {
        if id != 0 { call(&mut self.0.lock().unwrap().left, id); panic!() }
    }
    fn before(&mut self, id: u64, call: impl FnOnce(&mut Store, u64)) {
        if id != 0 {
            let _ = std::mem::size_of_val(&call);
            call(&mut self.0.lock().unwrap().left, id);
        }
    }
    pub fn store(&mut self, id: u64, x: i32) {
        self.select(id, |store, k| store.save(k, x));
    }
    pub fn append(&mut self, id: u64, x: i32, pair: [i32; 2]) {
        self.subset(id, move |store, k| store.push(x, k, pair));
    }
    pub fn both(&mut self, id: u64, x: i32, pair: [i32; 2]) {
        self.store(id, x);
        self.append(id, x, pair);
        assert_ne!(x, -2);
    }
    fn underflow(&mut self, id: u64) { self.wrong(id, |s,k| s.save(k, 1)); }
    fn latter(&mut self, id: u64) { self.after(id, |s,k| s.save(k, 2)); }
    fn inspect(&mut self, id: u64) { self.before(id, |s,k| s.save(k, 3)); }
    fn located(&mut self, id: u64) { self.select(id, |s,k| s.observe(k)); }
    fn ignored(&mut self, id: u64) { self.select(id, |s,_| s.save(id, 4)); }
    fn computed(&mut self, id: u64, n: i32) { self.select(id, |s,k| s.save(k, 1 / n)); }
    fn unbound(&mut self, id: u64) { self.select(id + 1, |s,k| s.save(k, 7)); }
    fn twice(&mut self, id: u64) {
        self.select(id, |s,k| { s.save(k, 0); s.save(k, 1); });
    }
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("underflow", "latter", "inspect", "located", "ignored", "computed",
                     "unbound", "twice"):
            self.assertTrue(functions["Client_" + name]["todo"], name)
        for name in ("Client_store", "Client_append", "Client_both"):
            self.assertIsNone(functions[name]["todo"], functions[name])
        left, = functions["Client_store"]["needs"]
        right, = functions["Client_append"]["needs"]
        self.assertEqual(set(functions["Client_both"]["needs"]), {left, right})
        owner = left.split("At")[0]
        bridge = r"""
namespace baport
extern service Host {
    fn store(token: u64, right: bool, id: u64, x: i32, a: i32, b: i32) -> bool = "store_locked"
}
layer First: LEFT needs { Host } {
    fn run(token: u64, id: u64, x: i32) -> bool {
        Host.store(token, false, id, x, 0, 0)
    }
}
layer Second: RIGHT needs { Host } {
    fn run(token: u64, x: i32, id: u64, pair: [i32; 2]) -> bool {
        Host.store(token, true, id, x, pair[0], pair[1])
    }
}
@export("call_locked")
pub fn call_locked(mode: i32, id: u64, x: i32, a: i32, b: i32) -> bool {
    provide { Host } {
        provide { First, Second } {
            let client = OWNER { token: 41u64 }
            if mode == 0 { Client_store(mut client, id, x) }
            else if mode == 1 { Client_append(mut client, id, x, [a, b]) }
            else { Client_both(mut client, id, x, [a, b]) }
            true
        }
    }
}
"""
        bridge = bridge.replace("LEFT", left).replace("RIGHT", right).replace("OWNER", owner)
        self.run_owner_host(source, bridge, "mutex_callback_host.rs", ["store_locked", "call_locked"])

    def test_deferred_virtual_methods(self):
        source = r"""
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
pub trait Target {
    fn send(&mut self, name: &str, n: i32, data: &[u8]) -> Result<(), u8>;
    fn change(&mut self, data: &mut [u8]) -> Result<i32, u8>;
    fn fixed(&mut self, data: &[u8; 3]) -> Result<i32, u8>;
    fn bytes(&mut self, data: &[u8]);
    fn close(&mut self);
    fn put(&mut self, key: i32, value: u8) -> Result<(), u8>;
    fn mark(&mut self, key: i32) -> Result<i32, u8>;
}
type Job = Box<dyn FnOnce(&mut dyn Target)>;
thread_local! {
    static FAIL: Cell<bool> = const { Cell::new(false) };
    static RECORD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static JOBS: RefCell<Vec<Job>> = {
        assert!(!FAIL.get());
        RefCell::new(Vec::new())
    };
}
fn enqueue(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    JOBS.with(|q| {
        q.borrow_mut().push(Box::new(move |t: &mut dyn Target| {
            if let Err(e) = f(t) {
                RECORD.with_borrow_mut(|r| r.push(e));
            }
        }))
    });
    Ok(())
}
fn wrap(f: impl FnOnce(&mut dyn Target) -> Result<i32, u8> + 'static) -> Result<i32, u8> {
    enqueue(move |t| f(t).map(|_| ()))?;
    Ok(7)
}
pub fn schedule<T: Copy>(byte: u8, n: i32, _tag: T) -> Result<(), u8> {
    use self::enqueue as store;
    store(move |t| t.put(n, byte))
}
pub fn inner(n: i32) -> Result<(), u8> {
    schedule(255, n, 1u8)
}
pub fn outer(n: i32) -> Result<(), u8> {
    inner(n)
}
pub fn mark(n: i32) -> Result<i32, u8> {
    wrap(move |t| t.mark(n))
}
pub fn checked(n: i32) -> Result<i32, u8> {
    if n == 11 {
        return Err(3);
    }
    outer(n)?;
    mark(n)
}
pub fn payload(n: i32) -> Result<(), u8> {
    enqueue(move |t| t.put(n, 1u8))
}
pub fn arithmetic(n: i32) -> Result<i32, u8> {
    wrap(move |t| t.mark(n + 1))
}
pub fn before(n: i32) -> Result<i32, u8> {
    wrap(move |t| {
        FAIL.set(true);
        t.mark(n)
    })
}
pub fn borrowed(n: &'static i32) -> Result<i32, u8> {
    wrap(move |t| t.mark(*n))
}
#[track_caller]
fn tracked(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    JOBS.with(|q| {
        q.borrow_mut().push(Box::new(move |t| {
            let _ = f(t);
        }))
    });
    Ok(())
}
pub fn located(n: i32, v: u8) -> Result<(), u8> {
    tracked(move |t| t.put(n, v))
}
fn inspect(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    JOBS.with(|q| {
        q.borrow_mut().push(Box::new(move |t| {
            RECORD.with_borrow_mut(|r| r.push(std::mem::size_of_val(&f) as u8));
            let _ = f(t);
        }))
    });
    Ok(())
}
pub fn exposed(n: i32, v: u8) -> Result<(), u8> {
    inspect(move |t| t.put(n, v))
}
fn immediate(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    RECORD.with_borrow_mut(|r| r.push(2));
    enqueue(f)
}
pub fn extra(n: i32, v: u8) -> Result<(), u8> {
    immediate(move |t| t.put(n, v))
}
struct Custom(Vec<Job>);
impl Custom {
    fn push(&mut self, value: Job) {
        self.0.insert(0, value);
    }
}
thread_local! { static BAD: RefCell<Custom> = const { RefCell::new(Custom(Vec::new())) }; }
fn prepend(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    BAD.with(|q| {
        q.borrow_mut().push(Box::new(move |t| {
            let _ = f(t);
        }))
    });
    Ok(())
}
pub fn reversed(n: i32, v: u8) -> Result<(), u8> {
    prepend(move |t| t.put(n, v))
}

pub fn send(name: &str, n: i32, data: &[u8]) -> Result<(), u8> {
    let (name, data) = (name.to_string(), data.to_vec());
    enqueue(move |t| t.send(&name, n, &data))
}
pub fn change(data: &mut [u8]) -> Result<i32, u8> {
    let mut data = data.to_vec();
    wrap(move |t| t.change(&mut data))
}
pub fn fixed(data: &[u8; 3]) -> Result<i32, u8> {
    let data = *data;
    wrap(move |t| t.fixed(&data))
}
pub fn bytes(data: &[u8]) {
    let data = data.to_vec();
    let _ = enqueue(move |t| { t.bytes(&data); Ok(()) });
}
pub fn close() {
    let _ = enqueue(|t| { t.close(); Ok(()) });
}

pub fn borrowed_view(data: &'static [u8]) {
    let _ = enqueue(move |t| { t.bytes(data); Ok(()) });
}
pub fn edited(data: &[u8]) {
    let mut data = data.to_vec();
    data.reverse();
    let _ = enqueue(move |t| { t.bytes(&data); Ok(()) });
}
pub fn reversed_order(data: &[u8], text: &str, n: i32) -> Result<(), u8> {
    let data = data.to_vec();
    let text = text.to_string();
    enqueue(move |t| t.send(&text, n, &data))
}
pub fn observed(data: &[u8]) {
    let data = { FAIL.set(true); data.to_vec() };
    let _ = enqueue(move |t| { t.bytes(&data); Ok(()) });
}
pub struct Source(Vec<u8>);
impl Source {
    fn to_vec(&self) -> Vec<u8> { self.0.iter().rev().copied().collect() }
}
pub fn custom(source: &Source) {
    let data = source.to_vec();
    let _ = enqueue(move |t| { t.bytes(&data); Ok(()) });
}
pub fn trailing() {
    let _ = enqueue(|t| { t.close(); FAIL.set(true); Ok(()) });
}
pub fn computed_ok() {
    let _ = enqueue(|t| { t.close(); ({ FAIL.set(true); Ok })(()) });
}
fn conditional(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + 'static) -> Result<(), u8> {
    JOBS.with(|q| {
        q.borrow_mut().push(Box::new(move |t| {
            if !FAIL.get() { let _ = f(t); }
        }))
    });
    Ok(())
}
pub fn sometimes(n: i32, byte: u8) -> Result<(), u8> {
    conditional(move |t| t.put(n, byte))
}
fn twice(f: impl FnOnce(&mut dyn Target) -> Result<(), u8> + Copy + 'static) -> Result<(), u8> {
    JOBS.with(|q| {
        q.borrow_mut().push(Box::new(move |t| {
            if f(t).is_ok() { let _ = f(t); }
        }))
    });
    Ok(())
}
pub fn multiple(n: i32, byte: u8) -> Result<(), u8> {
    twice(move |t| t.put(n, byte))
}
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("schedule", "inner", "outer", "mark", "checked"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("send", "change", "fixed", "bytes", "close"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("multiple", "sometimes", "computed_ok", "borrowed_view", "edited", "reversed_order", "observed", "custom", "trailing",
                     "arithmetic", "before", "borrowed", "located", "exposed", "extra", "reversed"):
            self.assertTrue(functions[name]["todo"], name)
        instance, = [f for f in report["instances"] if f["rust"] == "schedule"]
        self.assertIsNone(instance["todo"])
        put, = functions["schedule"]["needs"]
        mark, = functions["mark"]["needs"]
        self.assertNotEqual(put, mark)
        self.assertEqual(set(functions["checked"]["needs"]), {put, mark})
        for function in (instance, functions["inner"], functions["outer"]):
            self.assertEqual(function["needs"], [put])
        code = (self.port / "port.blood").read_text()
        self.assertIn("Target::put via enqueue on JOBS", code)
        self.assertIn("Target::mark via wrap on JOBS", code)
        bridge = r"""
namespace baport
extern service Host {
    fn send(mode: i32, key: i32, data: u8) -> bool = "submit_job"
    fn copy(mode: i32, key: i32, a: u8, b: u8, c: u8) -> bool = "submit_copy"
}
layer Put: PUT_SERVICE needs { Host } {
    fn enqueue(arg0: i32, arg1: u8) -> bool { Host.send(0, arg0, arg1) }
}
layer Mark: MARK_SERVICE needs { Host } {
    fn enqueue(arg0: i32) -> bool { Host.send(1, arg0, 0u8) }
}
layer SendJob: SEND_SERVICE needs { Host } {
    fn enqueue(arg0: str, arg1: i32, arg2: [u8]) -> bool {
        assert arg0 == "界\u{0}é"
        assert arg2.len() == 3
        Host.copy(6, arg1, arg2[0], arg2[1], arg2[2])
    }
}
layer ChangeJob: CHANGE_SERVICE needs { Host } {
    fn enqueue(arg0: [u8]) -> bool { Host.copy(7, 0, arg0[0], arg0[1], arg0[2]) }
}
layer FixedJob: FIXED_SERVICE needs { Host } {
    fn enqueue(arg0: [u8; 3]) -> bool { Host.copy(8, 0, arg0[0], arg0[1], arg0[2]) }
}
layer BytesJob: BYTES_SERVICE needs { Host } {
    fn enqueue(arg0: [u8]) -> bool { Host.copy(9, 0, arg0[0], arg0[1], arg0[2]) }
}
layer CloseJob: CLOSE_SERVICE needs { Host } {
    fn enqueue() -> bool { Host.copy(10, 0, 0u8, 0u8, 0u8) }
}
@export("queue_job")
pub fn queue_job(mode: i32, n: i32, fail: i32) -> i32 {
    provide { Host } {
        provide { Put, Mark, SendJob, ChangeJob, FixedJob, BytesJob, CloseJob } {
            let data: [u8; 3] = [17u8, 0u8, 235u8]
            let result: i32 = if mode == 0 {
                schedule<u8>(255u8, n, move 1u8) catch { BaError0 { value: e } => { return e.to_i32() } }
                0
            } else if mode == 1 {
                SPECIAL(255u8, n, 1u8) catch { BaError0 { value: e } => { return e.to_i32() } }
                0
            } else if mode == 2 {
                inner(n) catch { BaError0 { value: e } => { return e.to_i32() } }
                0
            } else if mode == 3 {
                outer(n) catch { BaError0 { value: e } => { return e.to_i32() } }
                0
            } else if mode == 4 {
                mark(n) catch { BaError0 { value: e } => e.to_i32() }
            } else if mode == 5 {
                checked(n) catch { BaError0 { value: e } => e.to_i32() }
            } else if mode == 6 {
                send("界\u{0}é", n, data) catch { BaError0 { value: e } => { return e.to_i32() } }
                0
            } else if mode == 7 {
                change(mut data) catch { BaError0 { value: e } => e.to_i32() }
            } else if mode == 8 {
                fixed(data) catch { BaError0 { value: e } => e.to_i32() }
            } else if mode == 9 {
                bytes(data)
                0
            } else {
                close()
                0
            }
            assert data[0] == 17u8
            data[0] = 99u8
            assert fail == 0i32
            result
        }
    }
}
"""
        bridge = bridge.replace("PUT_SERVICE", put).replace("MARK_SERVICE", mark)
        bridge = bridge.replace("SPECIAL", instance["name"])
        for name in ("send", "change", "fixed", "bytes", "close"):
            service, = functions[name]["needs"]
            bridge = bridge.replace(name.upper() + "_SERVICE", service)
        self.run_owner_host(source, bridge, "deferred_host.rs", ["queue_job", "submit_job", "submit_copy"])

    def test_one_shot_thread_adapters(self):
        source = r"""
use std::cell::{Cell, RefCell};
struct Point { x: i32, bytes: Vec<u8> }
impl Point {
    fn shift(&mut self, delta: i32) -> i32 {
        self.x += delta;
        self.bytes.push(delta as u8);
        assert!(STATE.with(|s| s.try_borrow().is_err()));
        if delta == -3 { panic!("modified") }
        self.x
    }
    fn scale(&self, factor: i32) -> i32 { self.x * factor }
    fn clear(&mut self) { self.bytes.push(77); }
    #[track_caller]
    fn loc(&self) -> u32 { std::panic::Location::caller().line() }
}
struct Model { point: Point }
thread_local! {
    static INITIALIZATIONS: Cell<u32> = const { Cell::new(0) };
    static STATE: RefCell<Model> = {
        INITIALIZATIONS.set(INITIALIZATIONS.get() + 1);
        RefCell::new(Model { point: Point { x: 19, bytes: vec![0, 255] } })
    };
    static OTHER: Point = Point { x: 8, bytes: vec![] };
}
fn access<R>(f: impl FnOnce(&mut Model) -> R) -> R { STATE.with(|s| f(&mut s.borrow_mut())) }
fn point<R>(f: impl FnOnce(&mut Point) -> R) -> R { access(|model| f(&mut model.point)) }
fn view<R>(f: impl FnOnce(&Model) -> R) -> R { STATE.with(|s| f(&s.borrow())) }
fn forward<R>(f: impl FnOnce(&Point) -> R) -> R { OTHER.with(f) }
pub fn shift_by(n: i32) -> i32 { point(|p| p.shift(n)) }
pub fn direct(n: i32) -> i32 { STATE.with(|s| s.borrow_mut().point.shift(n)) }
pub fn through(n: i32) -> i32 { access(|m| m.point.shift(n)) }
pub fn tagged<T: Copy>(n: i32, _tag: T) -> i32 { point(|p| { p.shift(n) }) }
pub fn middle(n: i32) -> i32 { tagged(n, 255u8) }
pub fn outer(n: i32) -> i32 { middle(n) }
pub fn checked(n: i32) -> Result<i32, u8> { if n == 0 { Err(42) } else { Ok(shift_by(n)) } }
pub fn read() -> i32 { point(|p| p.x) }
pub fn write(n: i32) { point(|p| { p.x = n; }); }
pub fn exclusive() -> i32 { STATE.with(|s| s.borrow_mut().point.x) }
pub fn custom() { STATE.with(|s| s.borrow_mut().point.clear()); }
pub fn shared(n: i32) -> i32 { view(|m| m.point.scale(n)) }
pub fn simple(n: i32) -> i32 { forward(|p| p.scale(n)) }

fn impure<R>(f: impl FnOnce(&mut Point) -> R) -> R {
    INITIALIZATIONS.set(70);
    point(f)
}
fn twice(f: impl Fn(&Point) -> i32) -> i32 { forward(|p| f(p) + f(p)) }
pub fn extra() -> i32 { impure(|p| p.x) }
pub fn duplicate() -> i32 { twice(|p| p.x) }
pub fn side_effect() -> i32 { point(|p| p.shift(read())) }
pub fn outer_value(x: &mut i32) -> i32 { point(|_| { *x += 1; *x }) }
pub fn ignored() -> i32 { point(|_| 99) }
pub fn located() -> u32 { point(|p| p.loc()) }
pub fn owned() -> Vec<u8> { point(|p| p.bytes.clone()) }
pub fn alias() -> i32 { let key = &STATE; key.with(|s| s.borrow_mut().point.x) }
pub fn sibling() -> i32 { point(|p| { p.clear(); p.x }) }
pub fn discard() { point(|p| { p.shift(1); }) }
struct Indirect;
impl std::ops::Deref for Indirect {
    type Target = Point;
    fn deref(&self) -> &Point { panic!("not a field access") }
}
thread_local! { static WRAPPED: RefCell<Indirect> = RefCell::new(Indirect); }
pub fn deref_effect() -> i32 { WRAPPED.with(|v| v.borrow_mut().x) }
trait Impostor { fn run(&mut self) -> i32; }
impl Impostor for Point { fn run(&mut self) -> i32 { self.shift(13) } }
pub fn via_trait() -> i32 { point(|p| p.run()) }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("shift_by", "direct", "through", "tagged", "middle", "outer", "checked",
                     "write", "read", "exclusive", "custom", "shared", "simple"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("extra", "duplicate", "side_effect", "outer_value", "ignored",
                     "located", "owned", "alias", "sibling", "discard", "deref_effect", "via_trait"):
            self.assertTrue(functions[name]["todo"], name)
        for name in ("direct", "through", "tagged", "middle", "outer", "checked"):
            self.assertEqual(functions[name]["needs"], functions["shift_by"]["needs"])
        self.assertEqual(functions["exclusive"]["needs"], functions["read"]["needs"])
        instance, = [f for f in report["instances"] if f["rust"] == "tagged"]
        self.assertIsNone(instance["todo"])
        bridge = r"""
namespace baport
extern service Host {
    fn call(action: i32, id: u64, delta: i32) -> i64 = "access_op"
}
"""
        layers = []
        for name, method, args, value, action, ret in [
            ("shift_by", "call_shift", ", delta: i32", "delta", 1, "i32"),
            ("read", "read", "", "0", 2, "i32"),
            ("write", "write", ", delta: i32", "delta", 3, "()"),
            ("custom", "call_clear", "", "0", 4, "()"),
            ("shared", "call_scale", ", delta: i32", "delta", 5, "i32"),
            ("simple", "call_scale", ", delta: i32", "delta", 6, "i32"),
        ]:
            service, = functions[name]["needs"]
            layer = f"Adapter{action}"
            layers.append(layer)
            success = "()" if ret == "()" else "result.to_i32()"
            bridge += f"""
layer {layer}: {service} needs {{ Host }} {{
    fn enter() -> Option<u64> {{
        let token = Host.call(0, 0u64, {action})
        if token == 0i64 {{ .None }} else {{ .Some(token.to_u64()) }}
    }}
    fn {method}(id: u64{args}) -> Option<{ret}> {{
        let result = Host.call({action}, id, {value})
        if result == 4294967296i64 {{ .None }} else {{ .Some({success}) }}
    }}
    fn leave(id: u64) {{ assert Host.call(7, id, {action}) == 1i64 }}
}}
"""
        bridge += r"""
@export("adapt")
pub fn adapt(mode: i32, n: i32) -> i32 {
    provide { Host } {
        provide { LAYERS } {
            if mode == 0 { return shift_by(n) }
            if mode == 1 { return direct(n) }
            if mode == 2 { return through(n) }
            if mode == 3 { return tagged<u8>(n, move 255u8) }
            if mode == 4 { return SPECIAL(n, 255u8) }
            if mode == 5 { return outer(n) }
            if mode == 6 { return checked(n) catch { BaError0 { value: code } => code.to_i32() } }
            if mode == 7 { return read() }
            if mode == 8 { write(n); return 0 }
            if mode == 9 { return exclusive() }
            if mode == 10 { custom(); return 0 }
            if mode == 11 { return shared(n) }
            simple(n)
        }
    }
}
"""
        bridge = bridge.replace("LAYERS", ", ".join(layers)).replace("SPECIAL", instance["name"])
        self.run_owner_host(source, bridge, "thread_access_host.rs", ["adapt", "access_op"])

    def test_generic_thread_once(self):
        source = r"""
#![allow(dead_code)]
use std::cell::RefCell;
struct Data { bytes: Vec<u8> }
thread_local! {
    static STATE: RefCell<Data> = RefCell::new(Data { bytes: vec![17, 0] });
    static BROKEN: RefCell<Data> = RefCell::new(unavailable());
}
fn unavailable() -> Data { panic!("initializer") }
fn direct<R>(f: impl FnOnce(&mut Data) -> R) -> R { STATE.with(|s| f(&mut s.borrow_mut())) }
fn first<R, F: FnOnce(&mut Data) -> R>(f: F) -> R { direct(f) }
fn second<R>(f: impl FnOnce(&mut Data) -> R) -> R { first(f) }
fn broken<R>(f: impl FnOnce(&mut Data) -> R) -> R { BROKEN.with(|s| f(&mut s.borrow_mut())) }
fn shared<R>(f: impl FnOnce(&Data) -> R) -> R { STATE.with(|s| f(&s.borrow())) }
fn inner<R>(f: impl FnOnce(&mut Vec<u8>) -> R) -> R { direct(|d| f(&mut d.bytes)) }
fn before<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    STATE.with(|s| s.borrow_mut().bytes.clear());
    direct(f)
}
fn after<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    let r = direct(f);
    STATE.with(|s| s.borrow_mut().bytes.clear());
    r
}
fn other_cell<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    STATE.with(|_| BROKEN.with(|b| f(&mut b.borrow_mut())))
}
fn twice<R>(mut f: impl FnMut(&mut Data) -> R) -> R {
    STATE.with(|s| { f(&mut s.borrow_mut()); f(&mut s.borrow_mut()) })
}
struct Indirect;
impl std::ops::Deref for Indirect {
    type Target = Data;
    fn deref(&self) -> &Data { panic!("not the stored object") }
}
thread_local! { static INDIRECT: RefCell<Indirect> = RefCell::new(Indirect); }
fn indirect<R>(f: impl FnOnce(&Data) -> R) -> R { INDIRECT.with(|s| f(&s.borrow())) }
fn custom_deref<R>(f: impl FnOnce(&Data) -> R) -> R { INDIRECT.with(|s| f(&**s.borrow())) }
trait Counter { fn add(&mut self); }
impl Counter for Data { fn add(&mut self) { self.bytes.push(1); } }
thread_local! {
    static BOXED: RefCell<Box<dyn Counter>> = RefCell::new(Box::new(Data { bytes: vec![] }));
}
fn boxed<R>(f: impl FnOnce(&mut dyn Counter) -> R) -> R { BOXED.with(|s| f(&mut **s.borrow_mut())) }
"""
        report = self.translate(source)
        functions = {f["name"]: f for f in report["functions"]}
        for name in ("direct", "first", "second", "broken", "shared", "inner", "boxed"):
            self.assertIsNone(functions[name]["todo"], name)
        for name in ("before", "after", "other_cell", "twice", "indirect", "custom_deref"):
            self.assertTrue(functions[name]["todo"], name)
        service, = functions["direct"]["needs"]
        failed, = functions["broken"]["needs"]
        self.assertEqual(functions["first"]["needs"], [service])
        self.assertEqual(functions["second"]["needs"], [service])
        self.assertEqual(functions["inner"]["needs"], [service + "At0"])
        self.assertRegex(functions["boxed"]["needs"][0], r"^BaThreadOnceExclusive\d+Box$")
        self.assertNotEqual(functions["shared"]["needs"], [service])
        self.assertNotEqual(service, failed)
        bridge = r"""
namespace baport
extern service Host {
    fn action(op: i32, token: u64) -> u64 = "once_action"
}
linear struct Callback { ticket: u64 }
linear struct Reply { ticket: u64 }
"""
        for index, key in enumerate([service, failed]):
            bridge += f"""
impl {key}Callback<Reply> for Callback {{
    fn wrap(move this: Self) -> {key}Pending {{
        let Callback {{ ticket: t }} = move this
        {key}Pending {{ ticket: t }}
    }}
    fn unpack(move result: {key}Output) -> Reply {{
        let {key}Output {{ ticket: t }} = move result
        Reply {{ ticket: t }}
    }}
}}
layer Slot{index}: {key} needs {{ Host }} {{
    fn enter(move callback: {key}Pending) -> Option<{key}Guard> {{
        let {key}Pending {{ ticket: t }} = move callback
        let id = Host.action({index}, t)
        if id == 0u64 {{ .None }} else {{ .Some(move {key}Guard {{ ticket: id }}) }}
    }}
    fn invoke(guard: {key}Guard) -> Option<{key}Output> {{
        let id = Host.action(2, guard.ticket)
        if id == 0u64 {{ .None }} else {{ .Some(move {key}Output {{ ticket: id }}) }}
    }}
    fn leave(move guard: {key}Guard) {{
        let {key}Guard {{ ticket: t }} = move guard
        assert Host.action(3, t) == 1u64
    }}
}}
"""
        bridge += r"""
@export("run_once")
pub fn run_once(mode: i32, ticket: u64) -> u64 {
    provide { Host } {
        provide { Slot0, Slot1 } {
            let f = Callback { ticket: ticket }
            let reply = if mode == 0 { direct<Reply, Callback>(move f) }
                else if mode == 1 { first<Reply, Callback>(move f) }
                else if mode == 2 { second<Reply, Callback>(move f) }
                else { broken<Reply, Callback>(move f) }
            let Reply { ticket: t } = move reply
            t
        }
    }
}
"""
        self.run_owner_host(source, bridge, "thread_once_host.rs", ["run_once", "once_action"])

    def test_thread_local_vector_transfer(self):
        source = r"""
use std::cell::RefCell;
thread_local! {
    static Q: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static OTHER: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}
pub fn clear() { Q.with(|q| q.borrow_mut().clear()) }
pub fn enqueue(v: i32) { Q.with(|q| q.borrow_mut().push(v)) }
pub fn drain() -> Vec<i32> { Q.with(|q| std::mem::take(&mut *q.borrow_mut())) }
pub fn count() -> usize { Q.with(|q| q.borrow().len()) }
pub fn second() -> Vec<i32> { OTHER.with(|q| std::mem::take(&mut *q.borrow_mut())) }
pub fn side_effect() { Q.with(|q| q.borrow_mut().push({ clear(); 1 })) }
pub fn effectful_fn() -> Vec<i32> {
    Q.with(|q| ({ clear(); std::mem::take })(&mut *q.borrow_mut()))
}
pub fn captured(other: &RefCell<Vec<i32>>) -> Vec<i32> {
    Q.with(|_| std::mem::take(&mut *other.borrow_mut()))
}
fn take(q: &mut Vec<i32>) -> Vec<i32> { q.push(99); std::mem::take(q) }
pub fn custom() -> Vec<i32> { Q.with(|q| take(&mut *q.borrow_mut())) }
pub fn indirect() -> Vec<i32> {
    let op = std::mem::take::<Vec<i32>>;
    Q.with(|q| op(&mut *q.borrow_mut()))
}
"""
        report = self.translate(source)
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertEqual(blocked - {"take"}, {"side_effect", "effectful_fn", "captured",
                                              "custom", "indirect"})
        port = (self.port / "port.blood").read_text()

        def service(name):
            return re.search(rf"fn {name}\(.*?needs \{{ (BaThreadCollection\d+) \}}", port)[1]

        key = service("drain")
        self.assertEqual({service(name) for name in ["clear", "enqueue", "count"]}, {key})
        self.assertNotEqual(key, service("second"))
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    for batch in [vec![], vec![i32::MIN, 0, i32::MAX], vec![], vec![4], vec![2, 2]] {
        for v in batch {
            enqueue(v);
            println!("        enqueue({v}i32)");
            println!("        assert count() == {}u64", count());
        }
        if count() == 1 {
            clear();
            println!("        clear()");
        }
        let expected = drain();
        println!("        assert drain() == {expected:?}");
        println!("        assert count() == {}u64", count());
    }
}
""")
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "queue_test.blood").write_text(r"""
namespace baport
layer Queue: QueueService {
    let state: std.sync.Mutex<Vec<i32>> = std.sync.Mutex.new<Vec<i32>>([])
    fn len() -> u64 { state.with(|mut items| items.len()) }
    fn clear() { state.with(|mut items| items.clear()) }
    fn push(value: i32) { state.with(|mut items| items.push(value)) }
    fn take() -> Vec<i32> { state.with(|mut items| std.mem.replace(mut items, [])) }
}
test "drain and reuse" {
    provide { Queue } {
""".replace("QueueService", key) + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db",
                        self.root / "check.db"], cwd=self.port, check=True)
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_projected_collection_guards(self):
        source = r"""
use std::{cell::RefCell, rc::Rc};
struct Lists { first: RefCell<Vec<i32>>, second: RefCell<Vec<i32>> }
struct Queue { items: Vec<i32> }
struct Wrapper(Lists);
impl std::ops::Deref for Wrapper {
    type Target = Lists;
    fn deref(&self) -> &Lists { panic!("custom deref") }
}
thread_local! {
    static LISTS: Rc<Lists> = Rc::new(Lists {
        first: RefCell::new(vec![1, 2]), second: RefCell::new(vec![3]),
    });
    static QUEUE: RefCell<Queue> = RefCell::new(Queue { items: vec![4, 5, 6] });
    static OTHER: Wrapper = unreachable!();
}
pub fn count() -> usize { LISTS.with(|l| l.first.borrow().len()) }
pub fn sibling() -> usize { LISTS.with(|l| l.second.borrow().len()) }
pub fn clear_first() { LISTS.with(|l| l.first.borrow_mut().clear()) }
pub fn clear_queue() { QUEUE.with(|q| q.borrow_mut().items.clear()) }
pub fn empty() -> bool { QUEUE.with(|q| q.borrow().items.is_empty()) }
pub fn foreign() { OTHER.with(|l| l.first.borrow_mut().clear()) }
pub fn captured() { LISTS.with(|l| LISTS.with(|_| l.first.borrow_mut().clear())) }
pub fn exclusive() -> usize { QUEUE.with(|q| q.borrow_mut().items.len()) }
"""
        report = self.translate(source)
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertTrue({"foreign", "captured", "exclusive"} <= blocked, blocked)
        code = (self.port / "port.blood").read_text()
        services = dict(re.findall(
            r"fn (\w+)\(.*?needs \{ (BaThreadCollection\d+At\d+) \}", code))
        self.assertEqual(services["count"], services["clear_first"])
        self.assertEqual(services["empty"], services["clear_queue"])
        self.assertEqual(len({services[k] for k in ("count", "sibling", "empty")}), 3)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    let alias = LISTS.with(Rc::clone);
    let guard = alias.second.borrow();
    for i in 0..3 {
        println!("        assert count() == {}u64", alias.first.borrow().len());
        println!("        assert sibling() == {}u64", guard.len());
        println!("        assert empty() == {}", empty());
        if i == 0 {
            clear_first();
            println!("        clear_first()");
        } else {
            clear_queue();
            println!("        clear_queue()");
        }
    }
    let _conflict = alias.first.borrow();
    assert!(std::panic::catch_unwind(clear_first).is_err());
}
""")
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        layers = ["namespace baport"]
        for name, size in [("count", 2), ("sibling", 1), ("empty", 3)]:
            layers.append(f"""
layer List{name}: {services[name]} {{
    let state: std.sync.Mutex<u64> = std.sync.Mutex.new<u64>({size}u64)
    fn len() -> u64 {{ state.with(|mut n| n) }}
    fn clear() {{ state.with(|mut n| {{ n = 0u64 }}) }}
}}
""")
        layers.append('test "independent lists" {\n    provide { Listcount, Listsibling, Listempty } {')
        (self.port / "lists_test.blood").write_text("\n".join(layers) + "\n" + checks + "    }\n}\n")
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_text_set_guards(self):
        source = r'''
use std::cell::RefCell;
use std::collections::HashSet;
thread_local! { static NAMES: RefCell<HashSet<String>> = RefCell::default(); }
pub fn clear_names() { NAMES.with(|s| s.borrow_mut().clear()); }
pub fn add(text: &str) -> bool { NAMES.with(|s| s.borrow_mut().insert(text.to_string())) }
pub fn remember(text: &str) {
    if !text.is_empty() { NAMES.with(|s| s.borrow_mut().insert(text.to_string())); }
}
pub fn known(text: &str) -> bool { NAMES.with(|s| s.borrow().contains(text)) }
pub fn count() -> usize { NAMES.with(|s| s.borrow().len()) }
pub fn exclusive(text: &str) -> bool { NAMES.with(|s| s.borrow_mut().contains(text)) }
pub fn reenter(text: &str) -> bool {
    NAMES.with(|s| s.borrow().contains({ clear_names(); text }))
}
pub struct Other;
impl Other { fn to_string(&self) -> String { clear_names(); String::new() } }
pub fn custom(text: Other) -> bool { NAMES.with(|s| s.borrow_mut().insert(text.to_string())) }
'''
        report = self.translate(source)
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertTrue({"exclusive", "reenter", "custom"} <= blocked, blocked)
        code = (self.port / "port.blood").read_text()
        service = re.search(r"fn known\(.*?needs \{ (BaThreadCollection\d+) \}", code)[1]
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for text in ["", "水", "café", "水", "cafe", ""] {
        println!("        assert known({text:?}) == {}", known(text));
        remember(text);
        println!("        remember({text:?})");
        println!("        assert known({text:?}) == {}", known(text));
        println!("        assert add({text:?}) == {}", add(text));
        println!("        assert count() == {}u64", count());
    }
    clear_names();
    println!("        clear_names()");
    println!("        assert count() == {}u64", count());
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        (self.port / "names_test.blood").write_text('''namespace baport
fn member(items: Vec<str>, value: str) -> bool {
    for item in items { if item == value { return true } }
    false
}
layer Names: ''' + service + ''' {
    let state: std.sync.Mutex<Vec<str>> = std.sync.Mutex.new<Vec<str>>([])
    fn len() -> u64 { state.with(|mut items| items.len()) }
    fn clear() { state.with(|mut items| items.clear()) }
    fn contains(value: str) -> bool { state.with(|mut items| member(items, value)) }
    fn insert(value: str) -> bool {
        state.with(|mut items| {
            let fresh = !member(items, value)
            if fresh { items.push(value.clone()) }
            fresh
        })
    }
}
test "text membership and duplicate insertion" {
    provide { Names } {
''' + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--all-errors", "--db", self.root / "check"],
                       cwd=self.port, check=True)
        result = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                          self.root / "native"], cwd=self.port, text=True)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_collection_guards(self):
        source = r'''
use std::cell::RefCell;
use std::collections::HashMap;
struct Wrapped(Vec<i32>);
impl Wrapped {
    fn clear(&mut self) { self.0.push(1); }
}
thread_local! {
    static SLOT: RefCell<Option<Box<i32>>> = RefCell::new(Some(Box::new(5)));
    static MAP: RefCell<HashMap<i32, i32>> = RefCell::new(HashMap::from([(4, 1), (5, 2)]));
    static LIST: RefCell<Vec<i32>> = RefCell::new(vec![8]);
    static CUSTOM: RefCell<Wrapped> = RefCell::new(Wrapped(vec![]));
}
pub fn entries() -> usize { MAP.with(|m| m.borrow().len()) }
pub fn empty() -> bool { LIST.with(|v| v.borrow().is_empty()) }
pub fn reset_map() { MAP.with(|m| m.borrow_mut().clear()); }
pub fn reset_list() { LIST.with(|v| v.borrow_mut().clear()); }
pub fn custom() { CUSTOM.with(|v| v.borrow_mut().clear()); }
pub fn exclusive() -> usize { MAP.with(|v| v.borrow_mut().len()) }
pub fn occupied() -> bool { SLOT.with(|s| s.borrow().is_some()) }
pub fn vacant() -> bool { SLOT.with(|s| s.borrow().is_none()) }
pub fn reset_slot() { SLOT.with(|s| *s.borrow_mut() = None); }
pub fn replace_slot() { SLOT.with(|s| *s.borrow_mut() = Some(Box::new(2))); }
pub fn exclusive_slot() -> bool { SLOT.with(|s| s.borrow_mut().is_some()) }
pub fn side_effect() { SLOT.with(|s| *s.borrow_mut() = { reset_map(); None }); }
'''
        report = self.translate(source)
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertIn("exclusive", blocked)
        custom = next(f for f in report["functions"] if f["name"] == "custom")
        self.assertIsNone(custom["todo"])
        self.assertRegex(custom["needs"][0], r"^BaThreadExclusive\d+Method\d+_\d+$")
        self.assertTrue({"replace_slot", "exclusive_slot", "side_effect"} <= blocked)
        code = (self.port / "port.blood").read_text()
        def key(name):
            return re.search(rf"fn {name}\(.*?needs \{{ (BaThread(?:Collection|Option)\d+) \}}", code)[1]
        self.assertEqual(key("occupied"), key("vacant"))
        self.assertEqual(key("occupied"), key("reset_slot"))
        self.assertEqual(key("entries"), key("reset_map"))
        self.assertEqual(key("empty"), key("reset_list"))
        self.assertNotEqual(key("entries"), key("empty"))
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r'''
fn main() {
    for op in ["", "reset_map()", "reset_slot()", "reset_map()", "reset_list()", "reset_slot()"] {
        match op {
            "reset_map()" => reset_map(),
            "reset_list()" => reset_list(),
            "reset_slot()" => reset_slot(),
            _ => {}
        }
        println!("        {op}");
        println!("        assert entries() == {}u64", entries());
        println!("        assert empty() == {}", empty());
        println!("        assert occupied() == {}", occupied());
        println!("        assert vacant() == {}", vacant());
    }
}
''')
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                        "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        layers = "namespace baport\n"
        for name, getter, size in [("Table", "entries", 2), ("List", "empty", 1)]:
            layers += f'''
layer {name}: {key(getter)} {{
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({size})
    fn len() -> u64 {{ count.load(.Acquire) }}
    fn clear() {{ count.store(0, .Release) }}
}}
'''
        layers += f'''
layer Slot: {key("occupied")} {{
    let filled: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(1)
    fn present() -> bool {{ filled.load(.Acquire) != 0 }}
    fn reset() {{ filled.store(0, .Release) }}
}}
'''
        (self.port / "guard_test.blood").write_text(layers + '''
test "clear the selected thread-local collection" {
    provide { Table, List, Slot } {
''' + checks + "    }\n}\n")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", self.root / "check"],
                       cwd=self.port, check=True)
        result = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                          self.root / "native"], cwd=self.port, text=True)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_reject_mutation_observation_and_indirection(self):
        report = self.translate(r'''
use std::cell::Cell;
thread_local! {
    static MASK: u32 = const { 42 };
    static STATE: Cell<usize> = const { Cell::new(9) };
    static LAZY: u32 = std::process::id();
}
pub fn address() -> usize { MASK.with(|m| m as *const u32 as usize) }
pub fn writes() -> usize { STATE.with(|s| s.replace(0)) }
pub fn lazy() -> u32 { LAZY.with(|n| *n) }
pub fn capture(mut x: u32) -> u32 { MASK.with(|m| { x += *m; x }) }
pub fn escape() -> *const u32 { MASK.with(|m| m as *const u32) }
pub fn indirect() -> u32 { let key = &MASK; key.with(|x| *x) }
pub fn observable() -> u32 { MASK.with(|_| std::process::id()) }
pub fn writer() { STATE.set(123) }
''')
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertNotIn("writes", blocked)
        self.assertTrue({"address", "lazy", "capture", "escape", "indirect",
                         "observable", "writer"} <= blocked, blocked)

    def test_reject_cells_with_other_uses(self):
        report = self.translate(r'''
use std::cell::Cell;
use std::thread::LocalKey;
thread_local! {
    static WRITTEN: Cell<i32> = const { Cell::new(1) };
    static ESCAPES: Cell<i32> = const { Cell::new(2) };
    static ALIASED: Cell<i32> = const { Cell::new(3) };
    static NESTED: Cell<i32> = const { Cell::new(4) };
    static LAZY: Cell<i32> = Cell::new(5);
    pub static EXPORTED: Cell<i32> = const { Cell::new(6) };
    static CALLBACK: Cell<i32> = const { Cell::new(7) };
}
pub fn written() -> i32 { WRITTEN.get() }
mod other {
    pub fn set() { super::WRITTEN.set(9); }
}
pub fn escaped() -> i32 { ESCAPES.get() }
pub fn expose() -> &'static LocalKey<Cell<i32>> { &ESCAPES }
pub fn aliased() -> i32 { ALIASED.get() }
const ALIAS: &LocalKey<Cell<i32>> = &ALIASED;
pub fn nested() -> i32 { NESTED.get() }
pub fn writer() { let f = || NESTED.replace(9); f(); }
pub fn lazy() -> i32 { LAZY.get() }
pub fn external() -> i32 { EXPORTED.get() }
pub fn callback() -> i32 { CALLBACK.get() }
pub fn update() { CALLBACK.with(|v| v.set(8)) }
''')
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertTrue({"written", "escaped", "aliased", "nested", "lazy",
                         "external", "callback"} <= blocked, blocked)
