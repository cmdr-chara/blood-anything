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

    def test_independent_receiver_lifetime(self):
        code = SOURCE + """
struct Converter<'a> {
    source: &'a Entry<u32>,
    total: u32,
}
impl Converter<'_> {
    fn record(&mut self, obj: &Rc<Entry<u32>>) -> u32 {
        self.total = self.total.wrapping_add(obj.count);
        self.total.wrapping_add(self.source.step)
    }
}
fn linked<'a, 'b>(obj: &'a Rc<Pair>, dst: &mut Option<&'b u32>) where 'a: 'b {
    *dst = Some(&obj.x);
}
fn permanent(obj: &'static Rc<Pair>, dst: &mut Option<&'static u32>) {
    *dst = Some(&obj.y);
}
"""
        todos = self.translate(code)
        self.assertIn("borrowed writeback", todos["linked"])
        self.assertIn("borrowed writeback", todos["permanent"])
        self.compare(code, r'''
fn main() {
    let drops = Rc::new(Cell::new(0));
    let make = |count, step| Rc::new(Entry {
        count, step, guard: Guard(drops.clone()), flags: vec![],
    });
    let src = make(10, 3);
    let mut converter = Converter { source: &src, total: u32::MAX };
    let result = converter.record(&make(5, 0));
    assert_eq!(drops.get(), 1);
    println!("namespace baport\ntest \"short Rc loan\" {{");
    println!("    let src = EntryView<u32> {{ count: 10, step: 3 }}");
    println!("    let c = ConverterView {{ source: src, total: {} }}", u32::MAX);
    println!("    let obj = EntryView<u32> {{ count: 5, step: 0 }}");
    println!("    assert Converter_____record(mut c, obj) == {result}");
    println!("    assert c.total == {}\n}}", converter.total);
}
''')

    def test_reborrow_and_forward_across_methods(self):
        code = SOURCE + """
use std::ops::Deref;
impl<T> Entry<T> {
    fn next(&self) -> u32 { self.step.wrapping_add(1) }
}
fn inspect(e: &Entry<u32>) -> u32 { e.count.wrapping_add(e.step) }
fn forward<T: Copy>(e: &Rc<Entry<T>>) -> T {
    let handle = &*e;
    value(handle)
}
fn reborrow(e: &Rc<Entry<u32>>) -> u32 {
    let handle = e;
    let a = handle.as_ref();
    let b = &**e;
    if a.count == 0 { return b.next(); }
    let n = handle.step().wrapping_add(inspect(e));
    let m = Rc::as_ref(e).next().wrapping_add(inspect(&**handle));
    n.wrapping_add(m).wrapping_add(handle.deref().count)
}
fn via_trait(e: &Rc<Entry<u32>>) -> u32 { inspect(Deref::deref(e)) }
fn via_generic(e: &Rc<Entry<u32>>) -> u32 { forward(e) }
"""
        todos = self.translate(code)
        for name in ("forward", "reborrow", "via_trait", "via_generic"):
            self.assertIsNone(todos[name], name)
        self.compare(code, r'''
fn main() {
    println!("namespace baport");
    for (i, (x, y)) in [(0, u32::MAX), (11, 31), (u32::MAX, 9)].into_iter().enumerate() {
        let drops = Rc::new(Cell::new(0));
        let e = Rc::new(Entry {
            count: x, step: y, guard: Guard(drops.clone()), flags: vec![],
        });
        println!("test \"Rc reborrows {i}\" {{");
        println!("    let e = EntryView<u32> {{ count: {x}, step: {y} }}");
        println!("    assert forward<u32>(e) == {}", forward(&e));
        println!("    assert via_generic(e) == {}", via_generic(&e));
        println!("    assert via_trait(e) == {}", via_trait(&e));
        println!("    assert Entry_T__next<u32>(e) == {}", e.next());
        println!("    assert reborrow(e) == {}", reborrow(&e));
        println!("}}");
        assert_eq!(Rc::strong_count(&e), 1);
        assert_eq!(drops.get(), 0);
        drop(e);
        assert_eq!(drops.get(), 1);
    }
}
''')

    def test_reject_unchecked_reborrows(self):
        todos = self.translate(SOURCE + """
fn hidden(e: &Rc<Entry<u32>>) -> u32 { let a = e.as_ref(); a.guard.0.get() }
fn interior(e: &Rc<Entry<u32>>) { let a = &**e; a.flags[0].set(9); }
fn escape(e: &Rc<Entry<u32>>) -> &u32 { &Rc::as_ref(e).step }
fn identity(a: &Rc<Pair>, b: &Rc<Pair>) -> bool { std::ptr::eq::<Pair>(a.as_ref(), b.as_ref()) }
fn count(a: &Rc<Pair>) -> usize { let b = &*a; Rc::strong_count(b) }
fn rebind<'a>(a: &'a Rc<Pair>, b: &'a Rc<Pair>, change: bool) -> u32 {
    let mut m = a; if change { m = b; } AsRef::<Pair>::as_ref(m).x
}
fn leak(a: &Rc<Pair>) -> &Pair { &**a }
fn call_leak(a: &Rc<Pair>) -> u32 { leak(a).x }
struct Other { x: u32 }
static OTHER: Other = Other { x: 79 };
impl AsRef<Other> for Rc<Pair> {
    fn as_ref(&self) -> &Other { &OTHER }
}
fn custom(a: &Rc<Pair>) -> u32 { AsRef::<Other>::as_ref(a).x }
fn effect(a: &Rc<Entry<u32>>, n: &mut u32) -> u32 {
    ({ *n = 8; Rc::as_ref })(a).step
}
""")
        for name in ("hidden", "interior", "escape", "identity", "count", "rebind",
                     "leak", "call_leak", "custom", "effect"):
            self.assertTrue(todos[name], name)
        self.assertIn("Entry.guard", todos["hidden"])
        self.assertIn("Entry.flags", todos["interior"])

    def test_reject_custom_deref_between_identical_views(self):
        todos = self.translate("""
use std::rc::Rc;
struct A;
struct B;
struct Item<T> { count: u32, hidden: Rc<T> }
impl std::ops::Deref for Item<A> {
    type Target = Item<B>;
    fn deref(&self) -> &Item<B> { panic!() }
}
impl Item<B> {
    fn value(&self) -> u32 { self.count }
}
fn read(x: &Item<B>) -> u32 { x.count }
fn field(x: &Rc<Item<A>>) -> u32 { x.as_ref().count }
fn method(x: &Rc<Item<A>>) -> u32 { x.value() }
fn direct(x: &Rc<Item<A>>) -> u32 { read(x) }
fn projected(x: &Rc<Item<A>>) -> u32 { read(x.as_ref()) }
fn alias(x: &Rc<Item<A>>) -> u32 { let y: &Item<B> = x; y.count }
fn chain(x: &Rc<Item<A>>) -> u32 { let y = x.as_ref(); y.value() }
""")
        self.assertIsNone(todos["field"])
        for name in ("method", "direct", "projected", "alias", "chain"):
            self.assertIn("custom deref", todos[name], name)

    def test_scalar_and_text_reborrows(self):
        code = """
use std::rc::Rc;
fn number(n: &u32) -> u32 { *n }
fn twice(n: &Rc<u32>) -> u32 { number(n).wrapping_add(**n) }
fn width(name: &Rc<str>) -> usize { name.len() }
fn prefix(s: &str) -> bool { s.starts_with("abc") }
fn named(name: &Rc<str>) -> bool { !name.as_ref().is_empty() && prefix(name) }
fn identity(a: &Rc<u32>, b: &Rc<u32>) -> bool { Rc::ptr_eq(a, b) }
fn escape(n: &Rc<u32>) -> &u32 { n.as_ref() }
fn whole(name: &Rc<str>) -> Rc<str> { name.clone() }
fn mutable(n: &mut Rc<u32>) -> u32 { **n }
fn interior(n: &Rc<std::cell::Cell<u32>>) -> u32 { n.get() }
"""
        todos = self.translate(code)
        for name in ("twice", "width", "named"):
            self.assertIsNone(todos[name], name)
        for name in ("identity", "escape", "whole", "mutable", "interior"):
            self.assertTrue(todos[name], name)
        self.compare(code, r'''
fn main() {
    println!("namespace baport");
    for (i, (n, s)) in [(u32::MAX, ""), (3, "abcé"), (7, "é")].into_iter().enumerate() {
        let text: Rc<str> = Rc::from(s);
        println!("test \"Rc values {i}\" {{");
        println!("    assert twice({n}) == {}", twice(&Rc::new(n)));
        println!("    assert width(\"{s}\") == {}", width(&text));
        println!("    assert named(\"{s}\") == {}", named(&text));
        println!("}}");
    }
}
''')
