"""A mutable cursor on loan to a stateful Rust iterator."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

FIXTURE = """
pub struct Window<'a, F, I> {
    pub cb: F,
    pub source: &'a mut I,
}
#[derive(Copy)]
pub struct Counter {
    pub current: i32,
}
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        self.current += 1;
        Some(self.current)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, None)
    }
}
pub fn advance<I: Iterator + Clone>(x: &mut Window<'_, bool, I>) -> Option<I::Item> {
    let saved = x.source.clone();
    let value = x.source.next();
    if x.cb {
        value
    } else {
        *x.source = saved;
        None
    }
}
pub fn concrete(x: &mut Window<'_, bool, Counter>) -> Option<i32> {
    advance(x)
}
impl std::fmt::Debug for Counter {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.current == 10 { "ten" } else { "other" })
    }
}
pub fn display<I: std::fmt::Debug>(w: &Window<'_, bool, I>, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    f.debug_struct("Snapshot").field("value", &w.source).finish()
}
impl std::fmt::Debug for Window<'_, bool, Counter> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        display(self, f)
    }
}
pub struct Escape<'a, I>(pub Option<&'a &'a mut I>);
impl<'a, I> Escape<'a, I> {
    pub fn field(&mut self, _: &str, loan: &'a &'a mut I) {
        self.0 = Some(loan);
    }
}
pub fn expose<'a, F, I: Iterator>(x: &'a Window<'a, F, I>, out: &mut Escape<'a, I>) {
    out.field("saved", &x.source);
}
pub fn detach<I, F>(x: Window<'_, F, I>) -> &mut I {
    x.source
}
pub fn escape<'a, I, F>(x: &'a mut Window<'_, F, I>) -> &'a mut I {
    x.source
}
pub fn redirect<'a, I, F>(x: &mut Window<'a, F, I>, to: &'a mut I) {
    x.source = to;
}
pub fn replace<'a, I, F>(x: &mut Window<'a, F, I>, to: Window<'a, F, I>) {
    *x = to;
}
pub fn construct<F, I>(i: &mut I, cb: F) -> Window<'_, F, I> {
    Window { cb, source: i }
}
impl Clone for Counter {
    fn clone(&self) -> Self {
        Self {
            current: self.current + 100,
        }
    }
}
"""

ORACLE = """
use itertools::{Itertools, PeekingNext};
use std::cell::Cell;
struct Counter { at: i32, limit: i32, cloned: i32 }
impl std::fmt::Debug for Counter {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.at == self.limit { "empty" } else { "ready" })
    }
}
impl itertools::PeekingNext for Counter {
    fn peeking_next<F: FnOnce(&i32) -> bool>(&mut self, f: F) -> Option<i32> {
        if self.at == self.limit || !f(&self.at) { None } else { self.next() }
    }
}
impl Clone for Counter {
    fn clone(&self) -> Self {
        Counter { cloned: self.cloned + 1, ..*self }
    }
}
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.at == self.limit { return None; }
        let value = self.at;
        self.at += 1;
        Some(value)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = (self.limit - self.at) as usize;
        (remaining, Some(remaining))
    }
}
fn main() {
    for limit in [1, 2, 5, 9] {
        let mut input = Counter { at: 1, limit, cloned: 0 };
        let mut peekable = Counter { at: 1, limit, cloned: 0 };
        let peek = peekable.peeking_take_while(|_| true);
        let (lo, hi) = peek.size_hint();
        println!("{} {} {}", limit, lo, hi.unwrap());
        println!("{:?}", peek);
        let calls = Cell::new(0);
        let trace = Cell::new(0);
        {
            let mut state = input.take_while_ref(|v| {
                calls.set(calls.get() + 1);
                trace.set(trace.get() * 10 + *v);
                calls.get() % 3 != 1
            });
            for _ in 0..7 {
                let got = state.next();
                println!("{:?}", state);
                let (lo, hi) = state.size_hint();
                println!("{} {} {} {} {}", got.unwrap_or(-1), calls.get(), trace.get(), lo, hi.unwrap());
            }
        }
        let at = input.at;
        let cloned = input.cloned;
        println!("{} {} {}", at, cloned, input.next().unwrap_or(-1));
        calls.set(0);
        trace.set(0);
        let mut state = peekable.peeking_take_while(|v| {
            calls.set(calls.get() + 1);
            trace.set(trace.get() * 10 + *v);
            calls.get() % 3 != 1
        });
        for _ in 0..7 {
            let got = state.next().unwrap_or(-1);
            println!("{} {} {} {}", got, calls.get(), trace.get(), state.size_hint().1.unwrap());
        }
        let at = peekable.at;
        println!("{} {}", at, peekable.next().unwrap_or(-1));
        let mut inner = Counter { at: 1, limit, cloned: 0 };
        calls.set(0);
        trace.set(0);
        let mut second_trace = 0;
        let mut stream = inner.peeking_take_while(|v| {
            calls.set(calls.get() + 1);
            trace.set(trace.get() * 10 + *v);
            calls.get() % 3 != 1
        });
        for enabled in [true, false, true, false, true, true, false, true] {
            let got = stream.peeking_next(|v| {
                second_trace = second_trace * 10 + *v;
                enabled
            });
            println!("{} {} {} {} {} {}", enabled, got.unwrap_or(-1), calls.get(),
                trace.get(), second_trace, stream.size_hint().1.unwrap());
        }
        let at = inner.at;
        println!("{} {}", at, inner.next().unwrap_or(-1));
    }
    let mut stream = std::iter::from_fn(|| Some(1i32)).peekable();
    let (lo, hi) = stream.peeking_take_while(|_| false).size_hint();
    println!("{} {}", lo, hi.unwrap_or(99));
}
"""


def option(value):
    return "Option<i32>.None" if value == "-1" else f"Option<i32>.Some({value})"


@unittest.skipUnless(installed(), "requires Blood and rustc")
class CursorLoanTest(unittest.TestCase):
    def translate(self, source, root):
        out = root / "port"
        subprocess.run([*CLI, source, out], check=True, stdout=subprocess.PIPE)
        report = json.loads((out / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def native(self, root, tests, count):
        out = root / "port"
        with (out / "port.blood").open("a") as port:
            port.write("\n" + tests)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=out, check=True, env=env)
        result = subprocess.check_output(
            ["blood", "test", "port.blood", "--engine", "native", "--db", root / "test.db"],
            text=True, cwd=out, env=env,
        )
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", result)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_shared_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="rc_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::rciter;

fn main() {
    for end in [0, 1, 3, 8] {
        for actions in ["ffbfbbfb", "bffbbfff", "bbbbffff"] {
            let mut first = rciter(0..end);
            let mut second = first.clone();
            for (i, action) in actions.chars().enumerate() {
                let it = if i % 2 == 0 { &mut first } else { &mut second };
                let out = if action == 'f' { it.next() } else { it.next_back() };
                let (lo, hi) = second.size_hint();
                let state = first.rciter.borrow();
                println!("{end} {actions} {action} {} {lo} {} {} {}",
                    out.unwrap_or(-1), hi.unwrap(), state.start, state.end);
            }
        }
    }
    std::panic::set_hook(Box::new(|_| {}));
    let first = rciter(0..3);
    let mut second = first.clone();
    let reader = first.rciter.borrow();
    assert_eq!(second.size_hint(), (0, Some(3)));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| second.next())).is_err());
    drop(reader);
    let _writer = first.rciter.borrow_mut();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| second.size_hint())).is_err());
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 96)
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            prefix = "rciter_impl__RcIter_I__"
            for method in ("size_hint", "next", "next_back"):
                self.assertIsNone(items[prefix + method])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("pub struct ZipProbe")
            probe = fixtures[start:fixtures.index("pub struct OnceEmptyProbe", start)]
            tests = probe
            for i, row in enumerate(rows):
                end, actions, op, expected, lo, hi, front, back = row.split()
                if i % len(actions) == 0:
                    tests += f"""
test "shared cursor {end} {actions}" {{
    let guard = Option<ZipProbe>.Some(zip_probe_len(0, {end}u32))
"""
                method = "next" if op == "f" else "next_back"
                tests += f"""
    assert {prefix}{method}<i32, ZipProbe>(mut guard) == {option(expected)}
    assert {prefix}size_hint<i32, ZipProbe>(guard) == ({lo}u64, Option<u64>.Some({hi}u64))
    assert match guard {{
        .Some(s) => s.front == {front}u32 && s.back == {back}u32,
        .None => false,
    }}
"""
                if (i + 1) % len(actions) == 0:
                    tests += "}\n"
            self.native(root, tests, 12)
            port = root / "port"
            (port / "conflict.blood").write_text(f"""namespace baport
test "shared guard prevents mutation" {{
    let guard = Option<ZipProbe>.None
    let ignored = {prefix}next<i32, ZipProbe>(mut guard)
}}
test "exclusive guard prevents reading" {{
    let ignored = {prefix}size_hint<i32, ZipProbe>(Option<ZipProbe>.None)
}}
""")
            result = subprocess.run(
                ["blood", "test", "conflict.blood", "--engine", "native", "--db", root / "conflict.db"],
                text=True, cwd=port, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("failed=2", output, output)
            self.assertIn("assertion_failed", output, output)

    def test_shared_cursor_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text("""
#![allow(dead_code)]
use std::{rc::Rc, cell::RefCell};
pub struct Handle<I>(Rc<RefCell<I>>);
pub fn poll<I: Iterator>(cx: &Handle<I>) -> Option<I::Item> { cx.0.borrow_mut().next() }
pub struct Cursor(u8);
impl Iterator for Cursor {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { self.0 += 1; Some(self.0) }
}
pub fn call(cx: &Handle<Cursor>) -> Option<u8> { poll(cx) }
pub fn twice<I: Iterator>(cx: &Handle<I>) -> Option<I::Item> {
    cx.0.borrow_mut().next();
    cx.0.borrow_mut().next()
}
pub trait Other { fn next(&mut self) -> Option<u8>; }
pub fn fake<I: Other>(cx: &Handle<I>) -> Option<u8> { cx.0.borrow_mut().next() }
pub struct Pair<I>(Rc<RefCell<I>>, Rc<RefCell<I>>);
pub fn ambiguous<I: Iterator>(cx: &Pair<I>) -> Option<I::Item> { cx.1.borrow_mut().next() }
""")
            items = self.translate(src, root)
            self.assertIsNone(items["poll"])
            self.assertIsNone(items["Cursor_next"])
            for name in ("call", "twice", "fake", "ambiguous"):
                self.assertIsNotNone(items[name], name)
            self.native(root, """
test "custom cursor through a shared handle" {
    let guard = Option<Cursor>.Some(Cursor { field0: 3u8 })
    assert poll<u8, Cursor>(mut guard) == Option<u8>.Some(4u8)
    assert poll<u8, Cursor>(mut guard) == Option<u8>.Some(5u8)
}
""", 1)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_tagged_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "oracle.rs"
            # Observe the shared queue and its owner inside the pinned module.
            source.write_text(f"""
extern crate alloc;
#[path = "{(ITERTOOLS / 'src/size_hint.rs').resolve().as_posix()}"]
mod size_hint;
mod halves {{
include!("{(ITERTOOLS / 'src/tee.rs').resolve().as_posix()}");
""" + """
struct Item(i32);
impl Clone for Item {
    fn clone(&self) -> Self { Item(self.0 + 100) }
}
pub fn run() {
    for limit in [0, 1, 3, 6] {
        for actions in ["abaaabbabbab", "bbbbbbbaaaaa", "aaaaaabbbbbb"] {
            let (mut a, mut b) = new((0..limit).map(Item));
            assert!(Rc::ptr_eq(&a.rcbuffer, &b.rcbuffer));
            assert_eq!(Rc::strong_count(&a.rcbuffer), 2);
            assert!(a.id && !b.id);
            {
                let state = a.rcbuffer.borrow_mut();
                assert!(!state.owner && state.backlog.is_empty());
                assert!(b.rcbuffer.try_borrow().is_err());
            }
            for action in actions.chars() {
                let current = if action == 'a' { &mut a } else { &mut b };
                let value = current.next().map(|x| x.0).unwrap_or(-1);
                let (lo, hi) = current.size_hint();
                let state = current.rcbuffer.borrow();
                print!("{limit} {actions} {} {value} {lo} {} {} {}", current.id,
                       hi.unwrap(), state.owner, limit - state.iter.len() as i32);
                for x in &state.backlog { print!(" {}", x.0); }
                println!();
            }
        }
    }
}
}
fn main() { halves::run() }
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-Awarnings",
                            source, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 144)
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            report = json.loads((root / "port/translation.json").read_text())
            new, = [f["name"] for f in report["functions"] if f["rust"] == "tee::new"]
            for method in (new, "tee", "tee__Tee_I__next", "tee__Tee_I__size_hint"):
                self.assertIsNone(items[method], method)
            self.assertEqual(next(f["calls"] for f in report["functions"] if f["name"] == "tee"), [new])
            fixtures, _ = self.group_fixtures()
            start = fixtures.index("@derive(Copy)\npub struct RangeProbe")
            probe = fixtures[start:fixtures.index("impl baport.BaTrait_std_iter_IntoIterator", start)]
            tests = probe.replace("fn item_clone(arg0: i32) -> i32 { arg0 }",
                                  "fn item_clone(arg0: i32) -> i32 { arg0 + 100 }")
            tests += "impl BaTrait_Itertools<i32> for RangeProbe {}\n"
            for i, row in enumerate(rows):
                limit, actions, tag, value, lo, hi, owner, at, *pending = row.split()
                step = i % len(actions)
                if step == 0:
                    constructor = new if actions.startswith("b") else "tee"
                    tests += f"""
test "shared backlog {limit} {actions}" {{
    let pair = {constructor}<i32, RangeProbe>(move range_probe(0, {limit}))
    let BaTaggedRcPair {{ state: state, first: a, second: b }} = move pair
    assert a && !b && !state.owner && state.backlog.len() == 0u64 && state.iter.at == 0
"""
                contents = "".join(f" && state.backlog[{j}] == {x}" for j, x in enumerate(pending))
                tests += f"""
    let loan{i} = Option<(TeeBuffer<i32, RangeProbe>, bool)>.Some((move state, {actions[step]}))
    assert tee__Tee_I__next<i32, RangeProbe>(mut loan{i}) == {option(value)}
    assert tee__Tee_I__size_hint<i32, RangeProbe>(loan{i}) == ({lo}u64, Option<u64>.Some({hi}u64))
    state = match move loan{i} {{
        .Some(pair) => {{ assert pair.1 == {tag}; move pair.0 }},
        .None => {{ assert false }},
    }}
    assert state.iter.at == {at} && state.owner == {owner}
    assert state.backlog.len() == {len(pending)}u64{contents}
"""
                if (i + 1) % len(actions) == 0:
                    tests += "}\n"
            self.native(root, tests, 12)

    def test_tagged_pair_transfer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            base = """
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};

pub struct Shared<T> { cursor: T, ready: bool }
pub struct Half<T> { first: bool, slot: Rc<RefCell<Shared<T>>> }
"""
            constructor = """
pub fn split<T>(cursor: T) -> (Half<T>, Half<T>) {
    let value = Shared { cursor, ready: true };
    let a = Half { first: false, slot: Rc::new(RefCell::new(value)) };
    let b = Half { slot: a.slot.clone(), first: true };
    (a, b)
}
"""
            forward = """
pub fn relay<T>(cursor: T) -> (Half<T>, Half<T>) { split(cursor) }
pub fn detach<T>(cursor: T) -> bool { split(cursor).0.first }
pub fn discarded<T>(cursor: T) { split(cursor); }
"""
            # Preserve the resolved identity and effects of every operation.
            bad = {
                "other": ("a.slot.clone()", "Rc::new(RefCell::new(Shared { cursor: a.slot.borrow().cursor.clone(), ready: false }))"),
                "effect": ("ready: true", 'ready: { println!("created"); true }'),
                "observe": ("first: true", "first: Rc::strong_count(&a.slot) == 1"),
                "reborrow": ("a.slot.clone()", "{ let _g = a.slot.borrow(); a.slot.clone() }"),
            }
            variants = "".join(constructor.replace("fn split", "fn " + name).replace(*change)
                               for name, change in bad.items())
            variants = variants.replace("fn other<T>", "fn other<T: Clone>")
            variants += """
#[no_implicit_prelude]
mod no_clone {
    use super::{Shared, Half, Rc, RefCell};
    trait Other { fn clone(&self) -> Self; }
    impl<T> Other for Rc<RefCell<Shared<T>>> {
        fn clone(&self) -> Self { loop {} }
    }
""" + constructor.replace("fn split", "fn fake") + "}"
            variants += """
mod drop_handle {
    use super::*;
    pub struct Half<T> { first: bool, slot: Rc<RefCell<Shared<T>>> }
    impl<T> Drop for Half<T> {
        fn drop(&mut self) { self.slot.borrow_mut().ready = false; }
    }
""" + constructor.replace("fn split", "fn dropped") + "}"
            src.write_text(base + constructor + forward + variants)
            items = self.translate(src, root)
            for name in ("split", "relay"):
                self.assertIsNone(items[name], items)
            report = json.loads((root / "port/translation.json").read_text())
            reasons = {f["rust"].split("::")[-1]: f["todo"] for f in report["functions"]}
            for name in (*bad, "fake", "dropped", "detach", "discarded"):
                self.assertTrue(reasons[name], name)

            oracle = root / "oracle.rs"
            oracle.write_text(base + constructor + forward + """
fn main() {
    let (a, b) = relay(47u32);
    assert!(Rc::ptr_eq(&a.slot, &b.slot));
    assert_eq!(Rc::strong_count(&a.slot), 2);
    let s = a.slot.borrow();
    println!("{} {} {} {}", s.cursor, s.ready, a.first, b.first);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary],
                           check=True)
            cursor, ready, left, right = subprocess.check_output([binary], text=True).split()
            self.native(root, f"""
test "adopt a single fresh cell and two tags" {{
    let pair = relay<u32>(move 47u32)
    let BaTaggedRcPair {{ state: s, first: a, second: b }} = move pair
    assert s.cursor == {cursor}u32 && s.ready == {ready} && a == {left} && b == {right}
}}
""", 1)

    def test_tagged_cursor_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text("""
use std::{rc::Rc, cell::RefCell};
pub struct Data<I> { cursor: I, owner: bool }
pub struct Half<I> { side: bool, state: Rc<RefCell<Data<I>>> }
pub fn read<I: Iterator>(h: &mut Half<I>) -> Option<I::Item> {
    let mut cell = h.state.borrow_mut();
    cell.owner = !h.side;
    cell.cursor.next()
}
pub fn early<I: Iterator>(h: &mut Half<I>) -> Option<I::Item> {
    let mut cell = h.state.borrow_mut();
    if cell.owner == h.side { return cell.cursor.next(); }
    None
}
pub fn reborrow<I: Iterator>(h: &mut Half<I>) -> Option<I::Item> {
    let mut cell = h.state.borrow_mut();
    if cell.owner == h.side { drop(h.state.borrow()); }
    cell.cursor.next()
}
pub fn overwrite<I: Iterator>(h: &mut Half<I>) -> Option<I::Item> {
    let mut cell = h.state.borrow_mut();
    h.side = cell.owner;
    cell.cursor.next()
}
pub fn captured<I: Iterator>(h: &mut Half<I>) -> Option<I::Item> {
    let mut cell = h.state.borrow_mut();
    cell.owner = !h.side;
    (|| cell.cursor.next())()
}
pub struct Cursor(u8);
impl Iterator for Cursor {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { self.0 += 2; Some(self.0) }
}
pub fn call(h: &mut Half<Cursor>) -> Option<u8> { read(h) }
""")
            items = self.translate(src, root)
            for name in ("read", "Cursor_next"):
                self.assertIsNone(items[name])
            for name in ("early", "reborrow", "overwrite", "captured", "call"):
                self.assertTrue(items[name], name)
            self.native(root, """
test "local cursor in a tagged guard" {
    let data = Data<Cursor> { cursor: Cursor { field0: 3u8 }, owner: false }
    let loan = Option<(Data<Cursor>, bool)>.Some((move data, false))
    assert read<u8, Cursor>(mut loan) == Option<u8>.Some(5u8)
    assert read<u8, Cursor>(mut loan) == Option<u8>.Some(7u8)
    assert match loan {
        .Some(pair) => pair.0.owner && pair.0.cursor.field0 == 7u8 && !pair.1,
        .None => false,
    }
}
""", 1)

    def group_oracle(self, root, main):
        # Include the pinned module so the oracle can call the private methods
        # and inspect the actual RefCell after the guard goes out of scope.
        source = root / "oracle.rs"
        source.write_text(f"""
extern crate alloc;
#[macro_use]
#[path = "{(ITERTOOLS / 'src/impl_macros.rs').resolve().as_posix()}"]
mod impl_macros;
include!("{(ITERTOOLS / 'src/groupbylazy.rs').resolve().as_posix()}");
""" + main)
        binary = root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-Awarnings",
                        source, "-o", binary], check=True)
        return subprocess.check_output([binary], text=True).splitlines()

    def group_fixtures(self):
        fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
        start = fixtures.index("@derive(Copy)\npub struct RangeProbe")
        return fixtures, fixtures[start:fixtures.index("@derive(Copy)\npub struct CloneProbe", start)]

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_drop_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = self.group_oracle(root, """
fn main() {
    for start in [0, 3, 7] {
        let groups = new(10..14, |x| x / 2);
        let chunks = new_chunks(10..14, 2);
        for client in [start, 0, 4, 3, 4, 8, usize::MAX, 1] {
            groups.drop_group(client);
            chunks.drop_group(client);
            let g = groups.inner.try_borrow_mut().unwrap();
            let c = chunks.inner.try_borrow_mut().unwrap();
            println!("{start} {client} {} {} {} {}", g.dropped_group,
                     c.dropped_group, g.iter.start, c.iter.start);
        }
    }
}
""")
            self.assertEqual(len(rows), 24)
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            group = "groupbylazy__ChunkBy_K__I__F__drop_group"
            chunk = "groupbylazy__IntoChunks_I__drop_group"
            for name in (group, chunk):
                self.assertIsNone(items[name])
            fixtures, tests = self.group_fixtures()
            start = fixtures.index("@derive(Copy)\npub struct PairKey")
            tests += fixtures[start:fixtures.index('test "group constructors', start)]
            for i, row in enumerate(rows):
                initial, client, g, c, pos_g, pos_c = row.split()
                if i % 8 == 0:
                    tests += f"""
test "drop group starting at {initial}" {{
    let groups = new<i32, i32, RangeProbe, RangeProbe, PairKey>(
        move range_probe(10, 14), move PairKey {{ calls: 0 }})
    let chunks = new_chunks<i32, RangeProbe, RangeProbe>(move range_probe(10, 14), 2)
    let g = Option<GroupInner<i32, RangeProbe, PairKey, i32>>.Some(move groups.inner.value.value)
    let c = Option<GroupInner<u64, RangeProbe, ChunkIndex, i32>>.Some(move chunks.inner.value.value)
"""
                tests += f"""
    {group}<i32, i32, RangeProbe, PairKey>(mut g, {client}u64)
    {chunk}<i32, RangeProbe>(mut c, {client}u64)
    assert match g {{
        .Some(s) => s.dropped_group == {g}u64 && s.iter.at == {pos_g} && s.key.calls == 0u32,
        .None => false,
    }}
    assert match c {{
        .Some(s) => s.dropped_group == {c}u64 && s.iter.at == {pos_c} && s.key.index == 0u64,
        .None => false,
    }}
"""
                if i % 8 == 7:
                    tests += "}\n"
            self.native(root, tests, 3)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_group_step(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = self.group_oracle(root, """
fn main() {
    for limit in [0, 1, 3, 7, 9] {
        let trace = Cell::new(0u64);
        let groups = new(0..limit, |x| {
            trace.set(trace.get() * 10 + *x as u64 + 1);
            x / 2
        });
        for client in [0, 1, 2, 1, 0, 1, 0, 2, 2, 3, 3, 4, 1, 0, 4, 4, 3] {
            let value = groups.step(client);
            let s = groups.inner.try_borrow_mut().unwrap();
            let queues: Vec<_> = s.buffer.iter().map(|it| it.as_slice()).collect();
            println!("{} {} {} {} {} {} {} {} {} {} {} {:?}", limit, client,
                value.unwrap_or(-1), trace.get(), s.iter.start, s.current_key.unwrap_or(-1),
                s.current_elt.unwrap_or(-1), s.done, s.top_group, s.bottom_group,
                s.oldest_buffered_group, queues);
        }
    }
}
""")
            self.assertEqual(len(rows), 85)
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            step = "groupbylazy__ChunkBy_K__I__F__step"
            self.assertIsNone(items[step])
            _, tests = self.group_fixtures()
            tests += """
@derive(Copy)
pub struct TraceKey { trace: u64 }
impl baport.BaTrait_groupbylazy_KeyFunction<i32, i32> for TraceKey {
    fn call_mut_ref_A(mut arg0: Self, arg1: i32) -> i32 {
        arg0.trace = arg0.trace * 10 + arg1.to_u64() + 1
        arg1 / 2
    }
}
"""
            for i, row in enumerate(rows):
                (limit, client, value, trace, at, key, pending, done, top, bottom,
                 oldest, queues) = row.split(maxsplit=11)
                if i % 17 == 0:
                    tests += f"""
test "step through groups to {limit}" {{
    let groups = new<i32, i32, RangeProbe, RangeProbe, TraceKey>(
        move range_probe(0, {limit}), move TraceKey {{ trace: 0 }})
    let g = Option<GroupInner<i32, RangeProbe, TraceKey, i32>>.Some(move groups.inner.value.value)
"""
                buffer = json.loads(queues)
                checks = [f"s.buffer.len() == {len(buffer)}u64"]
                for j, queue in enumerate(buffer):
                    checks.append(f"s.buffer[{j}].len() == {len(queue)}u64")
                    for k, elt in enumerate(queue):
                        checks.append(f"s.buffer[{j}][{k}] == {elt}")
                tests += f"""
    assert {step}<i32, i32, RangeProbe, TraceKey>(mut g, {client}u64) == {option(value)}
    assert match g {{
        .Some(s) => s.iter.at == {at} && s.key.trace == {trace}u64
            && s.current_key == {option(key)} && s.current_elt == {option(pending)}
            && s.done == {done} && s.top_group == {top}u64 && s.bottom_group == {bottom}u64
            && s.oldest_buffered_group == {oldest}u64 && {" && ".join(checks)},
        .None => false,
    }}
"""
                if i % 17 == 16:
                    tests += "}\n"
            self.native(root, tests, 5)

    def test_cell_forwarding_poll(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text("""
#![allow(dead_code)]
use std::cell::RefCell;
pub struct State<I> { iter: I }
impl<I: Iterator> State<I> {
    pub fn read(&mut self, enabled: bool) -> Option<I::Item> {
        if enabled { self.iter.next() } else { None }
    }
}
pub struct Owner<I>(RefCell<State<I>>);
pub fn read<I: Iterator>(o: &Owner<I>, enabled: bool) -> Option<I::Item> {
    o.0.borrow_mut().read(enabled)
}
pub fn discard<I: Iterator>(o: &Owner<I>, enabled: bool) {
    o.0.borrow_mut().read(enabled);
}
pub fn twice<I: Iterator>(o: &Owner<I>, enabled: bool) -> Option<I::Item> {
    o.0.borrow_mut().read(enabled);
    o.0.borrow_mut().read(enabled)
}
pub struct Cursor(u8);
impl Iterator for Cursor {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { self.0 += 2; Some(self.0) }
}
pub fn internal(o: &Owner<Cursor>) -> Option<u8> { read(o, true) }
""")
            items = self.translate(src, root)
            for name in ("read", "Cursor_next"):
                self.assertIsNone(items[name], name)
            for name in ("discard", "twice", "internal"):
                self.assertIsNotNone(items[name], name)
            self.native(root, """
test "owned item survives guard writeback" {
    let guard = Option<State<Cursor>>.Some(State<Cursor> { iter: Cursor { field0: 3u8 } })
    assert read<u8, Cursor>(mut guard, true) == Option<u8>.Some(5u8)
    assert read<u8, Cursor>(mut guard, false) == Option<u8>.None
    assert read<u8, Cursor>(mut guard, true) == Option<u8>.Some(7u8)
}
""", 1)

    def test_cell_forwarding(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text("""
#![allow(dead_code)]
use std::cell::RefCell;
pub struct State { x: i32 }
impl State {
    pub fn set(&mut self, v: i32) { self.x = v; }
}
pub struct Owner { state: RefCell<State> }
impl Owner {
    pub fn update(&self, v: i32) { self.state.borrow_mut().set(v); }
    pub fn computed(&self, v: i32) { self.state.borrow_mut().set(v+1); }
    pub fn twice(&self, v: i32) {
        self.state.borrow_mut().set(3);
        self.state.borrow_mut().set(v);
    }
}
pub struct Pair(RefCell<State>, RefCell<State>);
pub fn ambiguous(pair: &Pair, v: i32) { pair.1.borrow_mut().set(v); }
pub fn call(owner: &Owner) { owner.update(2); }
""")
            items = self.translate(src, root)
            self.assertIsNone(items["Owner_update"])
            for name in ("Owner_computed", "Owner_twice", "ambiguous", "call"):
                self.assertIsNotNone(items[name], name)
            self.native(root, """
test "concrete state mutation" {
    let guard = Option<State>.Some(State { x: 3 })
    Owner_update(mut guard, 9)
    assert match guard { .Some(s) => s.x == 9, .None => false }
}
""", 1)

    def test_deque_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            fixture = """
use std::collections::VecDeque;
pub struct ReadAhead<I: Iterator> { pub data: VecDeque<I::Item>, pub cursor: usize, pub iter: I }
impl<I: Iterator> ReadAhead<I> {
    pub fn inspect(&mut self) -> Option<&I::Item> {
        if self.cursor >= self.data.len() { return None }
        let value = Some(&self.data[self.cursor]);
        self.cursor += 1;
        value
    }
    pub fn test_one<F: FnOnce(&I::Item) -> bool>(&mut self, f: F) -> bool {
        if let Some(x) = self.inspect() { f(x) } else { false }
    }
    pub fn other(&mut self) -> Option<&I::Item> {
        if self.cursor == 0 { return self.data.back() }
        Some(&self.data[self.cursor])
    }
    pub fn change(&mut self) -> Option<&mut I::Item> {
        Some(&mut self.data[self.cursor])
    }
}
pub struct Digits;
impl Iterator for Digits {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { None }
}
pub fn run(s: &mut ReadAhead<Digits>) -> bool { s.test_one(|x| *x == 7) }
pub fn direct(s: &mut ReadAhead<Digits>) -> Option<u8> { s.inspect().copied() }
pub struct NotCopy;
impl Iterator for NotCopy {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> { None }
}
pub fn unsupported(s: &mut ReadAhead<NotCopy>) -> bool { s.test_one(|x| x.is_empty()) }
"""
            src.write_text(fixture)
            main = root / "main.rs"
            main.write_text(fixture + """
fn main() {
    for cursor in 0..=3 {
        let mut s = ReadAhead { data: VecDeque::from([4, 7, 8]), cursor, iter: Digits };
        let accepted = run(&mut s);
        let digit = direct(&mut s).unwrap_or(99);
        println!("{cursor} {accepted} {digit} {}", s.cursor);
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            items = self.translate(src, root)
            for name in ("ReadAhead_I__inspect", "ReadAhead_I__test_one", "run", "direct"):
                self.assertIsNone(items[name])
            for name in ("ReadAhead_I__other", "ReadAhead_I__change", "unsupported"):
                self.assertTrue(items[name])
            self.assertIn("ReadAhead_I__inspect__Digits", (root / "port/port.blood").read_text())
            tests = ""
            for row in rows:
                start, accepted, digit, after = row.split()
                tests += f"""
test "deque index {start}" {{
    let state = ReadAhead<Digits, u8> {{ data: [4u8, 7u8, 8u8], cursor: {start}, iter: Digits {{}} }}
    assert run(mut state) == {accepted}
    assert direct(mut state).unwrap_or(99u8) == {digit}u8
    assert state.cursor == {after}u64
}}
"""
            self.native(root, tests, 4)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_multipeek(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="multipeek_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::{multipeek, PeekingNext};

fn main() {
    for end in [1, 2, 4, 9] {
        for actions in ["ppdrppayappp", "ddpaparypapd", "paayypprdypp", "ppppprppydya"] {
            let mut it = multipeek(1..end);
            let mut calls = 0;
            let mut trace = 0u64;
            for action in actions.chars() {
                let out = match action {
                    'p' => it.peek().copied(),
                    'r' => { it.reset_peek(); None },
                    'y' => it.next(),
                    _ => it.peeking_next(|&x| {
                        calls += 1;
                        trace = trace * 10 + x as u64;
                        action == 'a'
                    }),
                };
                let rest = it.clone().fold(0u64, |s, x| s*10 + x as u64);
                println!("{end} {actions} {action} {} {calls} {trace} {rest}", out.unwrap_or(-1));
            }
        }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            prefix = "multipeek_impl__MultiPeek_I__"
            for method in ("peek", "peeking_next"):
                self.assertIsNone(items[prefix + method])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("@derive(Copy)\npub struct RangeProbe")
            tests = fixtures[start:fixtures.index("@derive(Copy)\npub struct CloneProbe", start)]
            tests += f"""
fn mp_rest(mut state: MultiPeek<RangeProbe, i32>) -> u64 {{
    let acc = 0u64
    while {prefix}next<i32, RangeProbe>(mut state) is .Some(value) {{
        acc = acc * 10 + value.to_u64()
    }}
    acc
}}
"""
            for i, row in enumerate(rows):
                end, actions, op, expected, calls, trace, rest = row.split()
                if i % len(actions) == 0:
                    tests += f"""
test "multipeek end {end} actions {actions}" {{
    let state = MultiPeek<RangeProbe, i32> {{
        iter: Ext_std__iter__Fuse<RangeProbe> {{ iter: .Some(range_probe(1, {end})) }},
        buf: [], index: 0
    }}
    let calls = 0u64
    let trace = 0u64
"""
                if op == "r":
                    tests += f"    {prefix}reset_peek<i32, RangeProbe>(mut state)\n"
                else:
                    if op in "py":
                        method = "peek" if op == "p" else "next"
                        call = f"{prefix}{method}<i32, RangeProbe>(mut state)"
                    else:
                        call = f"""{prefix}peeking_next<i32, RangeProbe>(mut state, {{ (x: i32) -> bool => {{
        calls += 1
        trace = trace * 10 + x.to_u64()
        {str(op == 'a').lower()}
    }} }})"""
                    tests += f"    assert {call}.unwrap_or(-1i32) == {expected}i32\n"
                tests += f"""    assert calls == {calls}u64 && trace == {trace}u64
    let snapshot{i} = state.clone()
    assert mp_rest(mut snapshot{i}) == {rest}u64
"""
                if (i + 1) % len(actions) == 0:
                    tests += "}\n"
            self.native(root, tests, 16)

    def test_bounded_deque(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            fixture = """
use std::collections::VecDeque;
pub struct Cache<I: Iterator> {
    pub source: std::iter::Fuse<I>,
    pub buf: VecDeque<I::Item>,
}
impl<I: Iterator> Cache<I> {
    pub fn read(&mut self, n:usize) -> Option<&I::Item> {
        self.buf.extend(self.source.by_ref().take(n));
        self.buf.get(n / 2)
    }
    pub fn at(&mut self, n:usize) -> Option<&I::Item> { self.buf.get(n) }
    pub fn first(&mut self) -> Option<&I::Item> { self.read(1) }
    pub fn if_ok<F: FnOnce(&I::Item) -> bool>(&mut self, f:F) -> Option<I::Item> {
        self.first().filter(|x| f(x))?;
        self.buf.pop_front()
    }
    pub fn exclusive(&mut self, n:usize) -> Option<&mut I::Item> { self.buf.get_mut(n) }
}
pub struct Count {pub n:u8}
impl Iterator for Count {
    type Item = u8;
    fn next(&mut self)->Option<u8> { self.n+=1; Some(self.n) }
}
pub struct Custom;
impl Iterator for Custom {
    type Item = u8;
    fn next(&mut self)->Option<u8> { None }
    fn size_hint(&self) -> (usize,Option<usize>) { (0, Some(0)) }
}
pub struct Affine;
impl Iterator for Affine {
    type Item = Vec<u8>;
    fn next(&mut self)->Option<Vec<u8>> { None }
}
pub fn direct(x:&mut Cache<Count>) -> Option<u8> { x.at(1).copied() }
pub fn read(x:&mut Cache<Count>) -> Option<u8> { x.read(2).copied() }
pub fn run(x:&mut Cache<Count>) -> Option<u8> { x.if_ok(|a| *a < 7) }
pub fn lost(x:&mut Cache<Custom>) -> Option<u8> { x.if_ok(|_| true) }
pub fn invalid(x:&mut Cache<Affine>) -> Option<Vec<u8>> { x.if_ok(|_| true) }
"""
            src.write_text(fixture)
            main = root / "main.rs"
            main.write_text(fixture + """
fn main() {
    for n in [0, 5, 6, 9] {
        let mut x = Cache { source: Count { n }.fuse(), buf: VecDeque::new() };
        let a = read(&mut x).unwrap();
        let b = run(&mut x).unwrap_or(0);
        let c = direct(&mut x).unwrap();
        println!("{n} {a} {b} {c} {}", x.buf.len());
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            items = self.translate(src, root)
            for name in ("Cache_I__at", "Cache_I__first", "Cache_I__read", "Cache_I__if_ok",
                         "read", "run", "direct"):
                self.assertIsNone(items[name])
            for name in ("Cache_I__exclusive", "invalid", "lost"):
                self.assertTrue(items[name])
            tests = ""
            for row in rows:
                n, a, b, c, length = row.split()
                tests += f"""
test "extend and filter {n}" {{
    let state = Cache<Count, u8> {{
        source: Ext_std__iter__Fuse<Count> {{ iter: .Some(Count {{ n: {n}u8 }}) }}, buf: []
    }}
    assert read(mut state).unwrap_or(0u8) == {a}u8
    assert run(mut state).unwrap_or(0u8) == {b}u8
    assert direct(mut state).unwrap_or(0u8) == {c}u8
    assert state.buf.len() == {length}u64
}}
"""
            self.native(root, tests, 4)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_peek_nth(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="peek_nth_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::{peek_nth, PeekingNext};
use std::cell::Cell;

#[derive(Clone)]
struct Cursor<'a> { at: i32, end: i32, polls: &'a Cell<i32> }
impl Iterator for Cursor<'_> {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        self.polls.set(self.polls.get() + 1);
        let current = self.at;
        self.at += 1;
        (current < self.end).then_some(current)
    }
}
fn main() {
    for end in [1, 2, 4, 9] {
        for actions in ["03pp0daa9apa", "dd5ap2yyp9ad", "yyaaa2p0daay", "990ydapa1ypp"] {
            let polls = Cell::new(0);
            let mut it = peek_nth(Cursor { at: 1, end, polls: &polls });
            let mut trace = 0u64;
            for op in actions.chars() {
                let out = match op {
                    'p' => it.peek().copied(),
                    'y' => it.next(),
                    '0'..='9' => it.peek_nth(op.to_digit(10).unwrap() as usize).copied(),
                    _ => it.peeking_next(|&x| {
                        trace = trace * 10 + x as u64;
                        op == 'a'
                    }),
                };
                let before = polls.get();
                let rest = it.clone().fold(0u64, |s, x| s*10 + x as u64);
                polls.set(before);
                println!("{end} {actions} {op} {} {before} {trace} {rest}", out.unwrap_or(-1));
            }
        }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            items = self.translate(ITERTOOLS / "Cargo.toml", root)
            prefix = "peek_nth__PeekNth_I__"
            for method in ("peek", "peek_nth", "peeking_next"):
                self.assertIsNone(items[prefix + method])
            for method in ("peek_mut", "peek_nth_mut"):
                self.assertTrue(items[prefix + method])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("@derive(Copy)\npub struct RangeProbe")
            tests = fixtures[start:fixtures.index("@derive(Copy)\npub struct CloneProbe", start)]
            tests += f"""
fn verify_residual(mut state: PeekNth<RangeProbe, i32>, end: i32, polls: i32, rest: u64) {{
    let actual = match state.iter.iter {{ .Some(inner) => inner.at - 1, .None => end }}
    assert actual == polls
    let acc = 0u64
    while {prefix}next<i32, RangeProbe>(mut state) is .Some(value) {{
        acc = acc * 10 + value.to_u64()
    }}
    assert acc == rest
}}
"""
            for i, row in enumerate(rows):
                end, actions, op, expected, polls, trace, rest = row.split()
                if i % len(actions) == 0:
                    tests += f"""
test "peek nth end {end} actions {actions}" {{
    let state = PeekNth<RangeProbe, i32> {{
        iter: Ext_std__iter__Fuse<RangeProbe> {{ iter: .Some(range_probe(1, {end})) }}, buf: []
    }}
    let trace = 0u64
"""
                if op.isdigit():
                    call = f"{prefix}peek_nth<i32, RangeProbe>(mut state, {op}u64)"
                elif op in "py":
                    method = "peek" if op == "p" else "next"
                    call = f"{prefix}{method}<i32, RangeProbe>(mut state)"
                else:
                    call = f"""{prefix}peeking_next<i32, RangeProbe>(mut state, {{ (x: i32) -> bool => {{
        trace = trace * 10 + x.to_u64()
        {str(op == 'a').lower()}
    }} }})"""
                tests += f"""    assert {call}.unwrap_or(-1i32) == {expected}i32
    assert trace == {trace}u64
    let snapshot{i} = state.clone()
    verify_residual(mut snapshot{i}, {end}, {polls}, {rest}u64)
"""
                if (i + 1) % len(actions) == 0:
                    tests += "}\n"
            self.native(root, tests, 16)

    def test_lending_and_restoring(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(FIXTURE)
            main = root / "main.rs"
            main.write_text(FIXTURE + """
fn main() {
    for cb in [false, true] {
        let mut source = Counter { current: 9 };
        let value = concrete(&mut Window { cb, source: &mut source });
        let current = source.current;
        println!("{} {} {} {:?}", cb, value.unwrap_or(-1), current,
            Window { cb, source: &mut source });
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(src, root)
            for name in ("concrete", "advance", "display"):
                self.assertIsNone(todo[name], name)
            for name in ("expose", "detach", "escape", "redirect", "replace", "construct"):
                self.assertTrue(todo[name], name)
            tests = """
impl BaTrait_std_fmt_Debug for Counter {
    fn debug_text(value: Self) -> str { Counter_fmt_debug(value) }
}
"""
            for row in rows:
                cb, got, current, description = row.split(maxsplit=3)
                for index, fn in enumerate(["advance<i32, Counter>", "advance__Counter", "concrete"]):
                    tests += f"""
test "custom Clone {cb} via {index}" {{
    let state = WindowView<bool, Counter> {{ cb: {cb}, source: Counter {{ current: 9 }} }}
    assert {fn}(mut state) == {option(got)}
    assert state.source.current == {current}
    assert display<Counter>(state) == {json.dumps(description)}
    assert display__Counter(state) == {json.dumps(description)}
    assert Window_____bool__Counter__fmt_debug(state) == {json.dumps(description)}
}}
"""
            self.native(root, tests, 6)

    def test_local_predicate_dispatch(self):
        source = """
pub struct State<'a, F, I> { pub predicate: F, pub cursor: &'a mut I }
pub trait Select: Iterator {
    fn choose<P: FnOnce(&Self::Item) -> bool>(&mut self, p: P) -> Option<Self::Item>;
}
pub fn step<I: Select, F: FnMut(&I::Item) -> bool>(w: &mut State<'_, F, I>) -> Option<I::Item> {
    w.cursor.choose(&mut w.predicate)
}
pub fn either<I: Select, F: FnMut(&I::Item) -> bool, G: FnOnce(&I::Item) -> bool>(
    w: &mut State<'_, F, I>, accept: G
) -> Option<I::Item> {
    let first = &mut w.predicate;
    w.cursor.choose(|n| first(n) || accept(n))
}
pub fn unrelated<I: Select, F: FnMut(&I::Item) -> bool>(
    w: &mut State<'_, F, I>, count: &mut u32
) -> Option<I::Item> {
    let first = &mut w.predicate;
    w.cursor.choose(|n| { *count += 1; first(n) })
}
#[derive(Clone, Copy)]
pub struct Count { pub at: i32 }
impl Iterator for Count {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.at += 1; Some(self.at) }
}
impl Select for Count {
    fn choose<P: FnOnce(&i32) -> bool>(&mut self, p: P) -> Option<i32> {
        if p(&self.at) { self.next() } else { None }
    }
}
pub fn even(n: &i32) -> bool { *n % 2 == 0 }
pub fn typed<C: Select<Item=i32>>(c: &mut C) -> Option<i32> { c.choose(even) }
pub fn run(c: &mut Count) -> Option<i32> { typed(c) }
pub trait Many: Iterator {
    fn choose<P: FnMut(&Self::Item) -> bool>(&mut self, p: P) -> Option<Self::Item>;
}
pub fn repeated<I: Many, F: FnMut(&I::Item) -> bool>(w: &mut State<'_, F, I>) -> Option<I::Item> {
    w.cursor.choose(&mut w.predicate)
}
pub trait ReturnsRef: Iterator {
    fn lend<P: FnOnce(&Self::Item) -> bool>(&mut self, p: P) -> Option<&Self::Item>;
}
pub fn leak<'a, I: ReturnsRef, F: FnMut(&I::Item) -> bool>(w: &'a mut State<'_, F, I>) -> Option<&'a I::Item> {
    w.cursor.lend(&mut w.predicate)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(source)
            main = root / "main.rs"
            main.write_text(source + """
fn main() {
    for at in 0..4 {
        let mut c = Count { at };
        let mut seen = -1;
        let result = step(&mut State { predicate: |x: &i32| { seen = *x; even(x) }, cursor: &mut c });
        let mut other = Count { at };
        assert_eq!(run(&mut other), result);
        assert_eq!(other.at, c.at);
        let mut third = Count { at };
        let mut extra = -1;
        let accepted = either(&mut State { predicate: even, cursor: &mut third },
            |x| { extra = *x; true });
        println!("{} {} {} {} {} {} {}", at, result.unwrap_or(-1), c.at, seen,
            accepted.unwrap_or(-1), third.at, extra);
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(src, root)
            self.assertIsNone(todo["step"])
            self.assertIsNone(todo["either"])
            self.assertTrue(todo["unrelated"])
            self.assertIsNone(todo["run"])
            self.assertTrue(todo["repeated"])
            self.assertTrue(todo["leak"])
            tests = """
@derive(Copy)
pub struct Seen { value: i32 }
impl BaFnMutR<i32, bool> for Seen {
    fn invoke(mut this: Self, n: i32) -> bool { this.value = n; even(n) }
}
"""
            for row in rows:
                at, got, after, seen, accepted, end, extra = row.split()
                tests += f"""
test "predicate loan at {at}" {{
    let state = StateView<Seen, Count> {{ predicate: Seen {{ value: -1 }}, cursor: Count {{ at: {at} }} }}
    assert step<i32, Count, Seen>(mut state) == {option(got)}
    assert state.cursor.at == {after} && state.predicate.value == {seen}
    let direct = Count {{ at: {at} }}
    assert typed__Count(mut direct) == {option(got)}
    assert direct.at == {after}
    let other = Count {{ at: {at} }}
    assert run(mut other) == {option(got)}
    assert other.at == {after}
    let third = StateView<Seen, Count> {{ predicate: Seen {{ value: -1 }}, cursor: Count {{ at: {at} }} }}
    let seen = -1i32
    assert either<i32, Count, Seen>(mut third, {{ (n: i32) -> bool => {{
        seen = n
        true
    }} }}) == {option(accepted)}
    assert third.cursor.at == {end} && third.predicate.value == {seen} && seen == {extra}
}}
"""
            self.native(root, tests, 4)

    def test_slice_predicate(self):
        source = """
pub trait Predicate {
    fn decide(&mut self, x: &i32, y: &i32) -> bool;
}
#[derive(Copy, Clone)]
pub struct Probe { pub calls: i32 }
impl Predicate for Probe {
    fn decide(&mut self, x: &i32, y: &i32) -> bool {
        self.calls += 1;
        x < y && self.calls % 2 == 1
    }
}
pub struct Bag<P> { pub data: Vec<i32>, pub gate: P }
pub fn change<F: FnMut(&i32, &i32) -> bool>(xs: &mut [i32], mut check: F) {
    if check(&xs[0], &xs[1]) { xs.swap(0, 1); }
    if check(&xs[1], &xs[2]) { xs.swap(1, 2); }
}
pub fn step<P: Predicate>(s: &mut Bag<P>) {
    let gate = &mut s.gate;
    change(&mut s.data, |l, r| gate.decide(l, r))
}
pub fn concrete(s: &mut Bag<Probe>) { step(s) }
pub fn multi<P: Predicate>(s: &mut Bag<P>, counter: &mut i32) {
    let gate = &mut s.gate;
    change(&mut s.data, |l, r| { *counter += 1; gate.decide(l, r) })
}
pub fn different<P: Predicate>(a: &mut Bag<P>, b: &mut Bag<P>) {
    let gate = &mut a.gate;
    change(&mut b.data, |l, r| gate.decide(l, r))
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(source)
            main = root / "main.rs"
            main.write_text(source + """
fn main() {
    for calls in 0..4 {
        let mut s = Bag { data: vec![1, 2, 3], gate: Probe { calls } };
        concrete(&mut s);
        println!("{} {} {} {} {}", calls, s.data[0], s.data[1], s.data[2], s.gate.calls);
    }
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            todo = self.translate(src, root)
            self.assertIsNone(todo["step"])
            self.assertIsNone(todo["concrete"])
            self.assertTrue(todo["different"])
            self.assertTrue(todo["multi"])
            tests = ""
            for row in rows:
                calls, a, b, c, end = row.split()
                for function in ("step<Probe>", "step__Probe", "concrete"):
                    tests += f"""
test "slice predicate {function} at {calls}" {{
    let state = Bag<Probe> {{ data: [1, 2, 3], gate: Probe {{ calls: {calls} }} }}
    {function}(mut state)
    assert state.data[0] == {a} && state.data[1] == {b} && state.data[2] == {c}
    assert state.gate.calls == {end}
}}
"""
            self.native(root, tests, 12)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_heap_predicate(self):
        cases = [
            [], [(3, 3)], [(3, 6)], [(4, 6), (2, 5)], [(1, 3), (1, 5), (1, 3)],
            [(4, 7), (2, 2), (2, 7), (1, 4), (3, 8), (5, 6)],
        ]
        oracle = """
use std::cell::Cell;
use itertools::Itertools;
fn check(ranges: &[(i32, i32)]) {
    let calls = Cell::new(0);
    let trace = Cell::new(0i64);
    let mut heap = ranges.iter().map(|&(a,b)| a..b).kmerge_by(|a: &i32, b: &i32| {
        calls.set(calls.get() + 1);
        trace.set(trace.get() * 100 + i64::from(10 * a + b));
        a < b || (a == b && calls.get() % 2 == 0)
    });
    println!("{} {}", calls.get(), trace.replace(0));
    for _ in 0..heap.size_hint().0 + 2 {
        let value = heap.next().unwrap_or(-1);
        let (lo, hi) = heap.size_hint();
        println!("{} {} {} {} {}", value, calls.get(), trace.replace(0), lo, hi.unwrap());
    }
}
fn main() {
""" + "".join(f"check(&{case});\n" for case in cases) + "}"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="heap_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(oracle)
            rows = iter(subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines())
            todo = self.translate(ITERTOOLS / "Cargo.toml", root)
            step = "kmerge_impl__KMergeBy_I__F__next"
            self.assertIsNone(todo[step])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("@derive(Copy)\npub struct CloneProbe")
            tests = fixtures[:fixtures.index('test "')] + fixtures[start:fixtures.index('test "', start)]
            tests += """
@derive(Copy)
pub struct HeapProbe { calls: i32, trace: i64 }
impl BaTrait_kmerge_impl_KMergePredicate<i32> for HeapProbe {
    fn kmerge_pred_T(mut this: Self, a: i32, b: i32) -> bool {
        this.calls += 1
        this.trace = this.trace * 100 + (10 * a + b).to_i64()
        a < b || (a == b && this.calls % 2 == 0)
    }
}
"""
            for i, case in enumerate(cases):
                calls, trace = next(rows).split()
                tests += f"""
test "heap predicate {i}" {{
    let data: Vec<HeadTail<CloneProbe, i32>> = []
    let probe = HeapProbe {{ calls: 0, trace: 0 }}
"""
                for a, b in case:
                    if a < b:
                        tests += f"    data.push(HeadTail<CloneProbe, i32> {{ head: {a}, tail: clone_probe({a + 1}, {b}) }})\n"
                tests += f"""
    heapify<HeadTail<CloneProbe, i32>>(mut data, {{ (a: HeadTail<CloneProbe, i32>, b: HeadTail<CloneProbe, i32>) -> bool =>
        BaTrait_kmerge_impl_KMergePredicate.kmerge_pred_T(mut probe, a.head, b.head) }})
    assert probe.calls == {calls} && probe.trace == {trace}
    let state = KMergeBy<CloneProbe, HeapProbe, i32> {{ heap: move data, less_than: probe }}
"""
                for _ in range(sum(b - a for a, b in case) + 2):
                    got, calls, trace, lo, hi = next(rows).split()
                    tests += f"""
    state.less_than.trace = 0
    assert {step}<i32, CloneProbe, HeapProbe>(mut state) == {option(got)}
    assert state.less_than.calls == {calls} && state.less_than.trace == {trace}
    assert kmerge_impl__KMergeBy_I__F__size_hint<i32, CloneProbe, HeapProbe>(state) == ({lo}u64, Option<u64>.Some({hi}u64))
"""
                tests += "}\n"
            self.assertIsNone(next(rows, None))
            self.native(root, tests, len(cases))

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_borrowed_iterators(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="loan_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = iter(subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines())
            todo = self.translate(ITERTOOLS / "Cargo.toml", root)
            step = "adaptors__TakeWhileRef_____I__F__next"
            hint = "adaptors__TakeWhileRef_____I__F__size_hint"
            peek = "peeking_take_while__PeekingTakeWhile_____I__F__size_hint"
            peek_step = "peeking_take_while__PeekingTakeWhile_____I__F__next"
            composed = "peeking_take_while__PeekingTakeWhile_____I__F__peeking_next"
            debug = "adaptors__TakeWhileRef_____I__F__fmt_debug"
            peek_debug = "peeking_take_while__PeekingTakeWhile__a__I__F__fmt_debug"
            for name in (step, hint, peek, peek_step, composed, debug, peek_debug):
                self.assertIsNone(todo[name], name)
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            start = fixtures.index("@derive(Copy)\npub struct CloneProbe")
            tests = fixtures[:fixtures.index('test "')] + fixtures[start:fixtures.index('test "', start)]
            tests += """
impl BaTrait_Itertools<i32> for CloneProbe {}
impl BaTrait_std_fmt_Debug for CloneProbe {
    fn debug_text(value: Self) -> str {
        if value.at == value.limit { "empty" } else { "ready" }
    }
}
impl BaTrait_peeking_take_while_PeekingNext<i32> for CloneProbe {
    fn peeking_next_F(mut this: Self, accept: (i32) -> bool) -> Option<i32> {
        if this.at == this.limit || !accept(this.at) { .None }
        else { BaTrait_std_iter_Iterator.next(mut this) }
    }
}
@derive(Copy)
pub struct EveryThird { calls: i32, trace: i32 }
impl BaTrait_std_clone_Clone for EveryThird {
    fn clone_op(arg0: Self) -> Self { arg0 }
}
impl BaFnMutR<i32, bool> for EveryThird {
    fn invoke(mut this: Self, arg0: i32) -> bool {
        this.calls = this.calls + 1
        this.trace = this.trace * 10 + arg0
        this.calls % 3 != 1
    }
}
"""
            for n in range(4):
                suffix = "_2" if n % 2 else ""
                item = "i32, " if suffix else ""
                make_take = "take_while_ref" + suffix
                make_peek = "peeking_take_while" + suffix
                self.assertIsNone(todo[make_take])
                self.assertIsNone(todo[make_peek])
                limit, lo, hi = next(rows).split()
                tests += f"""
test "rollback and resume at limit {limit}" {{
    let owner = [clone_probe(1, {limit})]
    let cursor = {make_take}<{item}CloneProbe, EveryThird>(mut owner, EveryThird {{ calls: 0, trace: 0 }})
    let state = TakeWhileRefView<CloneProbe, EveryThird> {{ iter: cursor.iter[0], f: cursor.f }}
    let peek = PeekingTakeWhileView<CloneProbe, bool> {{ iter: clone_probe(1, {limit}), f: true }}
    assert {peek_debug}<CloneProbe, bool>(peek) == {json.dumps(next(rows))}
    assert {peek}<i32, CloneProbe, bool>(peek) == ({lo}u64, Option<u64>.Some({hi}u64))
"""
                for _ in range(7):
                    description = next(rows)
                    got, calls, trace, lo, hi = next(rows).split()
                    tests += f"""
    assert {step}<i32, CloneProbe, EveryThird>(mut state) == {option(got)}
    assert {debug}<CloneProbe, EveryThird>(state) == {json.dumps(description)}
    assert state.f.calls == {calls} && state.f.trace == {trace}
    assert {hint}<i32, CloneProbe, EveryThird>(state) == ({lo}u64, Option<u64>.Some({hi}u64))
"""
                at, cloned, resumed = next(rows).split()
                tests += f"""
    assert state.iter.at == {at} && state.iter.cloned == {cloned}
    cursor.iter[0] = state.iter
    assert BaTrait_std_iter_Iterator.next(mut owner[0]) == {option(resumed)}
}}
test "predicate state at limit {limit}" {{
    let owner = [clone_probe(1, {limit})]
    let cursor = {make_peek}<{item}CloneProbe, EveryThird>(mut owner, EveryThird {{ calls: 0, trace: 0 }})
    let state = PeekingTakeWhileView<CloneProbe, EveryThird> {{ iter: cursor.iter[0], f: cursor.f }}
"""
                for _ in range(7):
                    got, calls, trace, hi = next(rows).split()
                    tests += f"""
    assert {peek_step}<i32, CloneProbe, EveryThird>(mut state) == {option(got)}
    assert state.f.calls == {calls} && state.f.trace == {trace}
    assert {peek}<i32, CloneProbe, EveryThird>(state) == (0u64, Option<u64>.Some({hi}u64))
"""
                at, resumed = next(rows).split()
                tests += f"""
    assert state.iter.at == {at}
    cursor.iter[0] = state.iter
    assert BaTrait_std_iter_Iterator.next(mut owner[0]) == {option(resumed)}
}}
test "ordered predicate callbacks at limit {limit}" {{
    let state = PeekingTakeWhileView<CloneProbe, EveryThird> {{
        iter: clone_probe(1, {limit}), f: EveryThird {{ calls: 0, trace: 0 }}
    }}
    let other = 0i32
"""
                for _ in range(8):
                    enabled, got, calls, trace, second, hi = next(rows).split()
                    tests += f"""
    assert {composed}<i32, CloneProbe, EveryThird>(mut state, {{ (n: i32) -> bool => {{
        other = other * 10 + n
        {enabled}
    }} }}) == {option(got)}
    assert state.f.calls == {calls} && state.f.trace == {trace} && other == {second}
    assert {peek}<i32, CloneProbe, EveryThird>(state) == (0u64, Option<u64>.Some({hi}u64))
"""
                at, resumed = next(rows).split()
                tests += f"""
    assert state.iter.at == {at}
    assert BaTrait_std_iter_Iterator.next(mut state.iter) == {option(resumed)}
}}
"""
            lo, hi = next(rows).split()
            self.assertEqual(hi, "99")
            tests += f"""
test "missing upper bound" {{
    let peek = PeekingTakeWhileView<InexactProbe, bool> {{ iter: inexact_probe(1), f: false }}
    assert {peek}<i32, InexactProbe, bool>(peek) == ({lo}u64, Option<u64>.None)
}}
"""
            self.native(root, tests, 13)
