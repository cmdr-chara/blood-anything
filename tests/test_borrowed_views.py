import json
from pathlib import Path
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


SOURCE = r"""
#![allow(dead_code)]
use std::{cell::Cell, rc::Rc, sync::{Arc, Mutex}};

struct Ticket(Rc<Cell<u32>>);
impl Drop for Ticket {
    fn drop(&mut self) { self.0.set(self.0.get() + 1); }
}
pub struct Counter { n: u32, ticket: Ticket }
impl Counter {
    pub fn add(&mut self, amount: u32) -> u32 {
        self.n = self.n.wrapping_add(amount);
        self.n
    }
}
pub trait Current { fn current(&self) -> u32; }
impl Current for Counter { fn current(&self) -> u32 { self.n } }
pub struct State<T> {
    counter: Counter, value: T, data: Vec<u32>,
    cache: Arc<Mutex<u32>>, saved: Rc<u32>, hook: Box<dyn Fn(&str) -> u32>,
}
pub fn read<T: Copy>(s: &State<T>) -> T { s.value }
pub fn update<T>(s: &mut State<T>, amount: u32) -> u32 {
    let c = &mut s.counter;
    return c.add(amount);
}
pub fn checked(s: &mut State<u32>, delta: u32) -> Result<u32, u32> {
    let n = update(s, delta);
    if n == 0 { Err(41) } else { Ok(n) }
}
pub fn twice(s: &mut State<u32>, amount: u32) -> Result<u32, u32> {
    let n = checked(s, amount)?;
    Ok(update(s, n))
}
pub fn take(s: &mut State<u32>) -> Vec<u32> { std::mem::take(&mut s.data) }
pub fn observe(s: &State<u32>, other: &State<u32>) -> u32 {
    let shared = s;
    shared.counter.current().wrapping_add(read(other))
}
pub fn forwarded(s: &State<u32>) -> u32 { observe(s, s) }
pub fn borrowed(s: &State<u32>) -> &u32 { &s.counter.n }
pub fn effects(s: &mut State<u32>, t: &mut State<u32>) -> u32 {
    s.counter.add({ t.counter.add(2); t.counter.n })
}
pub fn indexed(s: &mut State<u32>, t: &mut State<u32>) -> u32 {
    let alias = &mut *s;
    let slot = &mut alias.data[{ t.counter.add(1); 0 }];
    *slot = slot.wrapping_add(t.counter.n);
    s.data[0]
}
"""


ORACLE = r"""
fn main() {
    for (start, delta) in [(0, 0), (u32::MAX, 1), (1, 7), (u32::MAX, u32::MAX)] {
        let drops = Rc::new(Cell::new(0));
        let cache = Arc::new(Mutex::new(37));
        let saved = Rc::new(12);
        let make = |n| State {
            counter: Counter { n, ticket: Ticket(drops.clone()) },
            value: 13u32, data: vec![n, delta],
            cache: cache.clone(), saved: saved.clone(), hook: Box::new(|_| panic!()),
        };
        let mut s = make(start);
        let mut t = make(delta);
        let v = read(&s);
        let a = update(&mut s, delta);
        let result = twice(&mut s, 0);
        let b = *borrowed(&s);
        let c = forwarded(&s);
        let d = effects(&mut s, &mut t);
        let indexed_value = indexed(&mut s, &mut t);
        let data = take(&mut s);
        assert_eq!(indexed_value, data[0]);
        println!("{start} {delta} {v} {a} {} {} {b} {c} {d} {} {} {} {}",
            result.is_err(), result.unwrap_or_else(|e| e), s.counter.n, t.counter.n,
            data[0], s.data.len());
        assert_eq!(*cache.lock().unwrap(), 37);
        assert_eq!((Arc::strong_count(&cache), Rc::strong_count(&saved)), (3, 3));
        assert_eq!(drops.get(), 0);
        drop((s, t));
        assert_eq!(drops.get(), 2);
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class BorrowedViews(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, source):
        path = self.root / "views.rs"
        path.write_text(source)
        subprocess.run([sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                        path, self.port], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_borrowed_fields_match_rust(self):
        todos = self.translate(SOURCE)
        self.assertEqual([name for name, reason in todos.items() if reason], ["Ticket_drop"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        rows = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(rows), 4)
        tests = ["namespace baport"]
        for i, row in enumerate(rows):
            start, delta, v, a, failed, result, b, c, d, left, right, first, length = row.split()
            tests.append(f"""
test "partial borrow {i}" {{
    let s = StateView<u32> {{ counter: CounterView {{ n: {start} }}, value: 13, data: [{start}, {delta}] }}
    let t = StateView<u32> {{ counter: CounterView {{ n: {delta} }}, value: 13, data: [{delta}, {delta}] }}
    assert read<u32>(s) == {v}
    assert update<u32>(mut s, {delta}) == {a}
    let r = try twice(mut s, 0)
    assert r.is_err() == {failed}
    assert match r {{ .Ok(n) => n == {result}, .Err(e) => e.value == {result} }}
    assert borrowed(s) == {b}
    assert forwarded(s) == {c}
    assert effects(mut s, mut t) == {d}
    assert indexed(mut s, mut t) == {first}
    assert s.counter.n == {left} && t.counter.n == {right}
    let extracted = take(mut s)
    assert extracted[0] == {first} && extracted[1] == {delta} && s.data.len() == {length}
}}
""")
        (self.port / "views_test.blood").write_text("\n".join(tests))
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_transitive_hidden_arguments_and_lifetimes(self):
        todos = self.translate(r"""
use std::sync::Arc;
struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { assert!(self.0 != 0); } }
pub struct Inner<'a, T> {
    count: u32, owner: Arc<T>, loan: &'a mut u32,
    maybe: Option<Guard>, pair: (Guard, u32), items: Vec<Guard>,
}
pub struct Outer<'a, T> { state: Inner<'a, T> }
pub fn count(s: &Outer<Arc<u32>>) -> u32 { s.state.count }
pub fn update(s: &mut Outer<Arc<u32>>) -> u32 {
    s.state.count = s.state.count.wrapping_add(1);
    count(s)
}
pub fn loan(s: &mut Outer<Arc<u32>>) { *s.state.loan = 9; }
pub fn pop(s: &mut Outer<Arc<u32>>) { s.state.items.pop(); }
pub fn clear(s: &mut Outer<Arc<u32>>) { s.state.maybe = None; }
pub fn pair(s: &Outer<Arc<u32>>) -> u32 { s.state.pair.1 }
pub fn local() -> u32 { let g = Guard(0); g.0 }
""")
        self.assertIsNone(todos["count"])
        self.assertIsNone(todos["update"])
        self.assertIsNone(todos["local"])
        self.assertIsNone(todos["Guard_drop"])
        for name in ("loan", "pop", "clear", "pair"):
            self.assertTrue(todos[name], name)
        (self.port / "views_test.blood").write_text("""
namespace baport
test "omitted generic and mutable loan" {
    let s = OuterView { state: InnerView { count: 4294967295 } }
    assert update(mut s) == 0
    assert count(s) == 0
}
""")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_independent_field_beside_a_loan(self):
        todos = self.translate("""
pub struct Frame<'a> { stack: &'a mut [i32], count: i32 }
pub fn advance(frame: &mut Frame, delta: i32) -> i32 {
    frame.count += delta;
    frame.count
}
pub fn overwrite(frame: &mut Frame) { frame.stack[0] = 0; }
pub fn read(frame: &Frame) -> i32 { frame.stack[0] }
pub fn consume(frame: Frame) -> i32 { frame.count }
""")
        self.assertIsNone(todos["advance"])
        self.assertIsNone(todos["overwrite"])
        self.assertIsNone(todos["read"])
        self.assertIsNone(todos["consume"])
        (self.port / "frame_test.blood").write_text("""
namespace baport
test "borrowed stack stays outside the projection" {
    let stack: Vec<i32> = [7, 8]
    let view: [i32] = stack.view_of_mut()
    let frame = Frame { stack: view, count: 5 }
    assert advance(mut frame, -3) == 2
    assert frame.count == 2
    assert read(frame) == 7
    overwrite(mut frame)
    assert read(frame) == 0
    assert consume(frame) == 2
}
""")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_shared_field_projects_only_the_borrowed_pointee(self):
        todos = self.translate("""
use std::rc::Rc;
use std::cell::Cell;
pub struct Config { bias: i32, counter: Rc<Cell<i32>> }
pub struct State { config: Rc<Config>, value: i32 }
pub fn add(s: &mut State) -> i32 { s.value += s.config.bias; s.value }
pub fn hidden(s: &State) -> i32 { s.config.counter.get() }
pub fn alias(s: &State) -> Rc<Config> { s.config.clone() }
pub fn replace(s: &mut State, other: &mut State) {
    std::mem::swap(&mut s.config, &mut other.config);
}
pub fn escapes(s: &State) -> &i32 { &s.config.bias }
pub fn unique(s: &mut State) -> bool { Rc::get_mut(&mut s.config).is_some() }
""")
        for name in ("add", "hidden", "alias"):
            self.assertIsNone(todos[name], todos)
        for name in ("replace", "escapes", "unique"):
            self.assertTrue(todos[name], name)
        code = (self.port / "port.blood").read_text()
        self.assertIn("pub struct ConfigView { bias: i32 }", code)
        slots, read = re.search(
            r"fn hidden\(s: (BaCellSlots\d+)\) -> i32 needs \{ (BaCellSlots\w+Get) \}", code
        ).groups()
        receiver, ticket, retain = re.search(
            r"fn alias\(s: (BaSharedInput\w+)\) -> (BaRcFieldOwner\w+) needs \{ (BaGetRcFieldOwner\w+) \}", code
        ).groups()
        (self.port / "shared_test.blood").write_text(f"""
namespace baport
layer ReadCounter: {read} {{
    fn run(token: u64) -> i32 {{
        assert token == 37
        42
    }}
}}
layer CloneConfig: {retain} {{
    fn retain(token: u64) -> {ticket} {{
        assert token == 37
        {ticket} {{ ticket: 91 }}
    }}
    fn release(move value: {ticket}) {{
        let {ticket} {{ ticket: id }} = move value
        assert id == 91
    }}
}}
test "shared config and mutable field" {{
    let state = StateView {{ config: ConfigView {{ bias: 3 }}, value: 7 }}
    assert add(mut state) == 10
    assert state.value == 10 && state.config.bias == 3
    provide {{ ReadCounter, CloneConfig }} {{
        assert hidden({slots} {{ token: 37 }}) == 42
        {retain}.release(move alias({receiver} {{ token: 37 }}))
    }}
}}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "shared.db"],
                       cwd=self.port, check=True)

    def test_opaque_copy_field_stays_in_rust(self):
        todos = self.translate("""
pub struct Entry { ptr: *const u32, level: u32 }
pub fn read(e: &Entry) -> u32 { e.level }
pub fn bump(e: &mut Entry) { e.level += 1; }
pub fn hidden(e: &Entry) -> bool { e.ptr.is_null() }
pub fn replace(e: &mut Entry) { e.ptr = std::ptr::null(); }
pub fn swap(a: &mut Entry, b: &mut Entry) { std::mem::swap(a, b); }
pub fn consume(e: Entry) -> u32 { e.level }
""")
        for name in ("read", "bump"):
            self.assertIsNone(todos[name])
        for name in ("hidden", "replace", "swap", "consume"):
            self.assertTrue(todos[name], name)
        (self.port / "entry_test.blood").write_text("""
namespace baport
test "independent field beside opaque pointer" {
    let entry = EntryView { level: 7 }
    bump(mut entry)
    assert read(entry) == 8
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "entry.db"],
                       cwd=self.port, check=True)

    def test_literal_arguments_move_with_record(self):
        todos = self.translate("""
pub struct Entry<'a> { args: std::fmt::Arguments<'a>, level: u32 }
pub fn read(e: &Entry) -> u32 { e.level }
pub fn bump(e: &mut Entry) { e.level += 1; }
pub fn hidden(e: &Entry) -> bool { e.args.as_str().is_some() }
pub fn replace(e: &mut Entry) { e.args = format_args!("changed"); }
pub fn swap<'a>(a: &mut Entry<'a>, b: &mut Entry<'a>) { std::mem::swap(a, b); }
pub fn consume(e: Entry) -> u32 { e.level }
""")
        self.assertEqual(todos, dict.fromkeys(("read", "bump", "hidden", "replace", "swap", "consume")))
        (self.port / "entry_test.blood").write_text("""
namespace baport
test "literal arguments follow replacement and record swap" {
    let entry = Entry { level: 7, args: BaFmtArguments { text: "old", literal: .Some("old") } }
    let other = Entry { level: 9, args: BaFmtArguments { text: "other", literal: .Some("other") } }
    bump(mut entry)
    replace(mut entry)
    swap(mut entry, mut other)
    assert read(entry) == 9 && entry.args.text == "other"
    assert hidden(other) && other.args.text == "changed"
    assert other.args.literal == Option<str>.Some("changed")
    assert consume(move other) == 8
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "entry.db"],
                       cwd=self.port, check=True)

    def test_shared_enum_tags_and_scalar_payloads(self):
        todos = self.translate(r"""
use std::rc::Rc;
pub enum Item { None, Toggle(bool), Count(i32), Hidden(Rc<i32>) }
impl Item {
    pub fn truth(&self) -> bool { !matches!(self, Item::None | Item::Toggle(false)) }
    pub fn both(&self, other: &Item) -> bool { self.truth() && other.truth() }
    pub fn indirect(&self) -> i32 { self.read() }
    pub fn count(&self) -> Option<i32> {
        match self { Item::Count(x) => Some(*x), _ => None }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Item::None => "none", Item::Hidden(_) => "opaque",
            Item::Toggle(_) | Item::Count(_) => "scalar"
        }
    }
    pub fn read(&self) -> i32 { match self { Item::Hidden(r) => **r, _ => 0 } }
    pub fn identity(&self) -> &Item { self }
    pub fn clear(&mut self) { *self = Item::None; }
}
""")
        self.assertCountEqual([name for name, todo in todos.items() if not todo],
                              ["Item_truth", "Item_count", "Item_name", "Item_both"], todos)
        (self.port / "enum_test.blood").write_text("""namespace baport
test "opaque variants preserve their tag" {
    assert !Item_truth(ItemView.None)
    assert !Item_truth(ItemView.Toggle { field0: false })
    assert Item_truth(ItemView.Toggle { field0: true })
    assert Item_both(ItemView.Hidden { field0: () }, ItemView.Toggle { field0: true })
    assert !Item_both(ItemView.Count { field0: 0 }, ItemView.None)
    assert Item_count(ItemView.Count { field0: -6 }) == Option<i32>.Some(-6)
    assert Item_name(ItemView.Hidden { field0: () }) == "opaque"
    assert Item_name(ItemView.Count { field0: 1 }) == "scalar"
}
""")
        subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port, check=True)

    def test_opaque_enum_field_tag_only(self):
        todos = self.translate(r"""
use std::rc::Rc;
#[repr(u8)]
pub enum State { Idle = 7, Busy(Rc<i32>) = 2, Done(i32, Rc<i32>) = 9 }
pub struct Task { state: State, count: u32 }
pub fn active(t: &Task) -> bool { matches!(t.state, State::Busy(_) | State::Done(..)) }
pub fn idle(t: &Task) -> bool { matches!(t.state, State::Idle) }
pub fn guarded(t: &Task) -> bool { matches!(t.state, State::Done(v, _) if v > 0) }
pub fn literal(t: &Task) -> bool { matches!(t.state, State::Done(2, _)) }
pub fn reset(t: &mut Task) { t.state = State::Idle; }
pub enum Choice<T> { Empty, Held(T) }
pub struct Other { state: Choice<Rc<i32>>, data: Option<Rc<i32>>, count: i32 }
pub fn generic(t: &Other) -> bool { matches!(t.state, Choice::Held(_)) }
pub fn optional(t: &Other) -> bool { matches!(t.data, Some(_)) }
""")
        self.assertCountEqual([name for name, todo in todos.items() if not todo],
                              ["active", "idle"], todos)
        (self.port / "tag_test.blood").write_text("""namespace baport
test "project declaration order independently of repr discriminants" {
    let t = TaskView { state: 0u64, count: 0u32 }
    assert idle(t) && !active(t)
    t.state = 1
    assert !idle(t) && active(t)
    t.state = 2
    assert !idle(t) && active(t)
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "tag.db"],
                       cwd=self.port, check=True)

    def test_opaque_tag_dispatch(self):
        source = r"""
#![allow(dead_code, unreachable_patterns)]
use std::{cell::RefCell, rc::Rc};
#[repr(i16)]
pub enum State {
    Busy(Rc<RefCell<String>>) = 36,
    Active { value: Rc<RefCell<String>>, flags: u8 } = -1,
    Empty = 5,
    Finished(u32, Rc<RefCell<String>>) = 1,
}
pub struct Task { state: State }
const RUNNING: i32 = 123;
const ENDED: i32 = -51;
impl Task {
    pub fn code(&self) -> i32 {
        match &self.state {
            State::Empty => 7,
            State::Finished(..) => ENDED,
            State::Active { flags: _, .. } | State::Busy(_) => RUNNING,
        }
    }
    pub fn priority(&self) -> u8 {
        match self.state {
            State::Finished(..) => 8,
            State::Busy(_) | State::Finished(..) => 9,
            _ => 10,
        }
    }
    pub fn active(&self) -> bool { matches!(self.state, State::Active { .. }) }
    pub fn tested(&self) -> bool { matches!(self.state, State::Active { flags: 9, .. }) }
    pub fn guarded(&self) -> u8 {
        match &self.state { State::Busy(s) if s.borrow().len() > 2 => 8, _ => 0 }
    }
    pub fn side(&self) -> i32 {
        match &self.state { State::Empty => panic!("missing"), _ => 0 }
    }
}
pub fn classify<T: Copy>(task: &Task, x: T) -> T {
    assert!(task.code() != 7);
    x
}
pub fn inner(task: &Task, n: u32) -> u32 { classify(task, n) }
pub fn outer(task: &Task) -> u32 { inner(task, 47) }
pub struct Wrapper(Task);
impl std::ops::Deref for Wrapper {
    type Target = Task;
    fn deref(&self) -> &Task { panic!("effect") }
}
pub fn indirect(w: &Wrapper) -> bool { matches!(w.state, State::Active { .. }) }
"""
        todos = self.translate(source)
        for name in ("Task_code", "Task_priority", "Task_active", "classify", "inner", "outer"):
            self.assertIsNone(todos[name], name)
        for name in ("Task_guarded", "Task_tested", "Task_side", "indirect"):
            self.assertTrue(todos[name], name)
        report = json.loads((self.port / "translation.json").read_text())
        instance, = [i for i in report["instances"] if i["rust"] == "classify"]
        self.assertIsNone(instance["todo"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let text = Rc::new(RefCell::new(String::from("Δ\0β")));
    let bytes = text.borrow().as_ptr();
    for (tag, state) in [
        State::Busy(text.clone()),
        State::Active { value: text.clone(), flags: 9 },
        State::Empty,
        State::Finished(13, text.clone()),
    ].into_iter().enumerate() {
        let task = Task { state };
        let before = Rc::strong_count(&text);
        let held = text.borrow_mut();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| outer(&task)));
        assert_eq!(result.is_err(), tag == 2);
        println!("{tag} {} {} {} {}", task.code(), task.priority(), task.active(), result.unwrap_or(0));
        assert_eq!(Rc::strong_count(&text), before);
        drop(held);
        assert_eq!(text.borrow().as_ptr(), bytes);
        assert_eq!(&*text.borrow(), "Δ\0β");
    }
    assert_eq!(Rc::strong_count(&text), 1);
}
""")
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        rows = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(rows), 4)
        tests = ["namespace baport"]
        for row in rows:
            tag, code, priority, active, result = row.split()
            tests.append(f"""
test "borrowed tag {tag}" {{
    let task = TaskView {{ state: {tag}u64 }}
    assert Task_code(task) == {code}
    assert Task_priority(task) == {priority}u8
    assert Task_active(task) == {active}
""")
            if result != "0":
                tests.append(f"""
    assert classify<u32>(task, move 47u32) == {result}u32
    assert {instance["name"]}(task, 47u32) == {result}u32
    assert inner(task, 47u32) == {result}u32
    assert outer(task) == {result}u32
""")
            tests.append("}")
        (self.port / "dispatch_test.blood").write_text("\n".join(tests))
        passed = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "tags.db"],
            cwd=self.port, text=True, capture_output=True, check=True,
        )
        self.assertIn("executed=4 passed=4 failed=0 skipped=0 refused=0", passed.stdout + passed.stderr)
        (self.port / "panic_test.blood").write_text("""
namespace baport
test "panic in caller" {
    let value = outer(TaskView { state: 2u64 })
    assert value == value
}
""")
        failed = subprocess.run(
            ["blood", "test", "--engine", "native", "-k", "panic in caller", "--db", self.root / "panic.db"],
            cwd=self.port, text=True, capture_output=True,
        )
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("blood trap:", failed.stdout + failed.stderr)

    def test_partial_view_can_return_the_unique_input_place(self):
        todos = self.translate(r"""
use std::rc::Rc;
pub struct Options { value: u32, hidden: Rc<u32> }
impl Options {
    pub fn set(&mut self, n: u32) -> &mut Self { self.value = n; self }
    pub fn increment(&mut self, n: u32) { self.value += n; }
    pub fn identity(&mut self) -> &mut Self { self }
    pub fn stash(&mut self, other: Rc<u32>) -> &mut Self { self.hidden = other; self }
    pub fn opaque(&mut self) -> &mut Self { let _ = &self.hidden; self }
}
pub fn chained(options: &mut Options) -> u32 {
    let mut calls = 0;
    options.set({ calls += 1; 7 }).increment({ calls += 2; 4 });
    options.value * 10 + calls
}
pub fn choose<'a>(x: &'a mut Options, y: &'a mut Options) -> &'a mut Options {
    if x.value == 0 { return y; }
    x
}
pub fn indirect(x: &mut Options) -> &mut Options { let other = x; other }
""")
        for name in ("Options_set", "Options_identity", "chained"):
            self.assertIsNone(todos[name], todos)
        for name in ("Options_stash", "Options_opaque", "choose", "indirect"):
            self.assertTrue(todos[name], name)
        (self.port / "loan_test.blood").write_text("""
namespace baport
test "update the same owner" {
    let options = OptionsView { value: 0 }
    let returned = Options_set(mut options, 42)
    assert returned[0].value == 42 && options.value == 42
    assert chained(mut options) == 113
    assert options.value == 11
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "loan.db"],
                       cwd=self.port, check=True)

    def test_update_inherits_shared_snapshot_without_cloning_referent(self):
        source = r"""
pub struct Cursor<'a, T: ?Sized> { pub value: &'a T, pub at: u32 }
impl<T: ?Sized> Clone for Cursor<'_, T> {
    fn clone(&self) -> Self { Cursor { ..*self } }
}
#[derive(Copy)]
pub struct Count(pub u32);
impl Clone for Count {
    fn clone(&self) -> Self { Count(self.0 + 1) }
}
pub fn copy_cursor<'a, T: ?Sized>(c: &Cursor<'a, T>) -> Cursor<'a, T> { c.clone() }
pub fn direct<'a>(c: &Cursor<'a, Count>) -> Cursor<'a, Count> { copy_cursor(c) }
pub fn indirect<'a>(c: &Cursor<'a, Count>) -> Cursor<'a, Count> { direct(c) }
pub fn advance<'a>(c: &Cursor<'a, Count>) -> Cursor<'a, Count> {
    Cursor { at: c.at + 1, ..*c }
}
pub struct Bytes<'a> { value: &'a [u8] }
pub fn slice<'a>(b: &Bytes<'a>) -> Bytes<'a> { Bytes { ..*b } }
pub struct Interior<'a> { value: &'a std::cell::Cell<u32> }
pub fn interior<'a>(b: &Interior<'a>) -> Interior<'a> { Interior { ..*b } }
pub struct Heap<'a> { value: &'a Vec<u8> }
pub fn heap<'a>(b: &Heap<'a>) -> Heap<'a> { Heap { ..*b } }
"""
        todos = self.translate(source)
        self.assertEqual({name for name, why in todos.items() if why},
                         {"slice", "interior", "heap"}, todos)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    for n in [0, 1, 15, 255, 65535] {
        let c = Cursor { value: &Count(n), at: n + 1 };
        let copy = indirect(&c);
        let next = advance(&c);
        println!("{n} {} {} {} {} {}", c.at, copy.value.0, copy.at, next.value.0, next.at);
    }
}
""")
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = ["namespace baport"]
        for row in subprocess.check_output([binary], text=True).splitlines():
            n, at, value, position, advanced_value, advanced_at = row.split()
            tests.append(f"""
test "inherited field {n}" {{
    let c = Cursor<Count> {{ value: Count {{ field0: {n} }}, at: {at} }}
    assert Count_clone(c.value).field0 == {int(n) + 1}
""")
            for i, call in enumerate(("Cursor_____T__clone<Count>", "Cursor_____T__clone__Count",
                                      "copy_cursor<Count>", "copy_cursor__Count", "direct", "indirect")):
                tests.append(f"    let r{i} = {call}(c)")
                tests.append(f"    assert r{i}.value.field0 == {value} && r{i}.at == {position}")
            tests.append(f"""
    let advanced = advance(c)
    assert advanced.value.field0 == {advanced_value} && advanced.at == {advanced_at}
    assert c.at == {at} && c.value.field0 == {n}
}}
""")
        (self.port / "update_test.blood").write_text("\n".join(tests))
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "update.db"],
                       cwd=self.port, check=True)

    def test_forwarded_loan_updates_before_early_exit(self):
        todos = self.translate(r"""
pub struct Buffer { values: Vec<i32> }
impl Buffer {
    pub fn add(&mut self, n: i32) -> &mut Self {
        self.values.push(n);
        self
    }
    pub fn forward(&mut self, n: i32) -> &mut Self { self.add(n + 1) }
    pub fn twice(&mut self, n: i32) -> &mut Self { self.forward(n) }
    pub fn flush(&mut self) -> Result<(), i32> {
        self.values.push(17);
        Err(-1)
    }
    pub fn run(&mut self, n: i32) -> Result<(), i32> {
        self.twice(n).flush()?;
        self.values.push(99);
        Ok(())
    }
    pub fn other<'a>(&'a mut self, y: &'a mut Self) -> &'a mut Self { y }
    pub fn wrong<'a>(&'a mut self, y: &'a mut Self) -> &'a mut Self { self.other(y) }
}
""")
        for method in ("add", "forward", "twice", "flush", "run"):
            self.assertIsNone(todos["Buffer_" + method], todos)
        self.assertTrue(todos["Buffer_wrong"], todos)
        (self.port / "forward_test.blood").write_text("""namespace baport
test "forward the same receiver and retain writes before an error" {
    let b = Buffer { values: [] }
    let copy = Buffer_twice(mut b, 2)
    assert copy[0].values[0] == 3 && b.values[0] == 3
    assert (try Buffer_run(mut b, 4)).ok().is_none()
    assert b.values.len() == 3u64 && b.values[1] == 5 && b.values[2] == 17
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "forward.db"],
                       cwd=self.port, check=True)

    def test_nested_partial_field_borrows(self):
        source = r"""
use std::rc::Rc;
pub struct Leaf<T> { count: T, hidden: Rc<u32> }
pub struct Holder<T> { leaf: Leaf<T>, flag: bool }
impl<T: Copy> Holder<T> {
    pub fn leaf(&self) -> &Leaf<T> { &self.leaf }
    pub fn leaf_mut(&mut self) -> &mut Leaf<T> { &mut self.leaf }
    pub fn side(&mut self) -> &mut Leaf<T> { self.flag = true; &mut self.leaf }
}
impl Leaf<u32> {
    pub fn bump(&mut self, n: u32) { self.count += n; }
    pub fn count(&self) -> u32 { self.count }
}
pub fn update(h: &mut Holder<u32>, n: u32) -> Result<u32, u32> {
    h.leaf_mut().bump(n);
    if n == 2 { return Err(2); }
    Ok(h.leaf().count())
}
pub fn hidden(h: &Holder<u32>) -> Rc<u32> { h.leaf().hidden.clone() }
pub struct Handle { shared: Rc<Leaf<u32>> }
pub fn escape(h: &Handle) -> &Leaf<u32> { &h.shared }
"""
        todos = self.translate(source)
        for name in ("Holder_T__leaf", "Holder_T__leaf_mut", "update"):
            self.assertIsNone(todos[name], todos)
        for name in ("Holder_T__side", "hidden", "escape"):
            self.assertTrue(todos[name], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    let mut h = Holder { leaf: Leaf { count: 3u32, hidden: Rc::new(5) }, flag: false };
    for n in [0, 2, 7] {
        let result = update(&mut h, n).unwrap_or(999);
        println!("{n} {result} {}", h.leaf.count);
    }
}
""")
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        lines = ['namespace baport', 'test "field loans survive both returns" {',
                 '    let h = HolderView<u32> { leaf: LeafView<u32> { count: 3 }, flag: false }']
        for row in subprocess.check_output([binary], text=True).splitlines():
            n, result, count = row.split()
            lines.extend([
                f"    let value{n} = update(mut h, {n}) catch {{ _ => 999u32 }}",
                f"    assert value{n} == {result}",
                f"    assert Holder_T__leaf<u32>(h).count == {count}",
                f"    assert Holder_T__leaf_mut<u32>(mut h)[0].count == {count}",
                "    assert !h.flag",
            ])
        (self.port / "fields_test.blood").write_text("\n".join(lines + ["}", ""]))
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "fields.db"],
                       cwd=self.port, check=True)

    def test_whole_or_hidden_uses_are_blocked(self):
        todos = self.translate(SOURCE + r"""
pub fn consume(s: State<u32>) -> u32 { s.counter.n }
pub fn return_owned(s: State<u32>) -> State<u32> { s }
pub fn return_ref(s: &State<u32>) -> &State<u32> { s }
pub fn escape(s: &State<u32>) -> Option<&Counter> { Some(&s.counter) }
pub fn replace(s: &mut State<u32>, t: &mut State<u32>) {
    std::mem::swap(&mut s.counter, &mut t.counter);
}
pub fn swap(s: &mut State<u32>, t: &mut State<u32>) { std::mem::swap(s, t); }
pub fn same(s: &State<u32>, t: &State<u32>) -> bool { std::ptr::eq(s, t) }
pub fn omitted(s: &State<u32>) -> u32 { *s.saved }
pub fn via_call(s: &State<u32>) -> u32 { omitted(s) }
pub fn ignored(s: &State<u32>) { let _ = &s.cache; }
pub fn capture(s: &State<u32>, xs: &[u32]) -> bool { xs.iter().any(|x| *x == *s.saved) }
pub fn hook(s: &State<u32>) -> u32 { (s.hook)("x") }
pub fn alias(s: &State<u32>) -> u32 { let r = s; *r.saved }
pub fn destructure(s: &State<u32>) -> u32 { let State { saved, .. } = s; **saved }
pub fn nested(s: &State<u32>) -> u32 { s.counter.ticket.0.get() }
pub fn hidden_mut(s: &mut State<u32>) { s.saved = Rc::new(4); }
pub fn aliased(x: &State<Cell<u32>>, y: &State<Cell<u32>>) -> u32 {
    x.value.set(6);
    y.value.get()
}
pub struct Buffer { storage: Vec<Cell<u32>>, tag: u32, handle: Rc<u32> }
pub fn tag(b: &Buffer) -> u32 { b.tag }
pub fn indirect(x: &Buffer, y: &Buffer) -> u32 {
    x.storage[0].set(7);
    y.storage[0].get()
}
pub fn same_buffer(x: &Buffer) -> u32 { indirect(x, x) }
pub fn aggregate(s: &State<u32>) -> usize { std::mem::size_of_val(s) }
pub fn hidden_drop(c: Counter) -> u32 { c.n }
""")
        for name in ("consume", "return_owned", "return_ref", "escape", "replace", "swap",
                     "same", "omitted", "via_call", "ignored", "capture", "hook", "alias",
                     "destructure", "nested", "hidden_mut", "aliased", "aggregate", "hidden_drop",
                     "indirect", "same_buffer"):
            self.assertTrue(todos[name], name)
        self.assertIsNone(todos["tag"])
        self.assertIn("Buffer.storage", todos["indirect"])
        self.assertIn("blocked by omitted", todos["via_call"])
        self.assertIn("Counter.ticket", todos["nested"])
        self.assertIn("State.saved", todos["alias"])
