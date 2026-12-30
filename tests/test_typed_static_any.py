import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StaticAny(unittest.TestCase):
    def translate(self, code, *, verify=False, native=None, oracle=None):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "objects.rs"
            source.write_text(code)
            port = source.parent / "port"
            args = ["--verify", "--edges", "--count", "64"] if verify else []
            subprocess.run([*CLI, source, port, *args], check=True, stdout=subprocess.PIPE)
            subprocess.run(["blood", "check", "--db", port.parent / "check-db"], cwd=port, check=True)
            if oracle:
                runner = source.parent / "oracle.rs"
                runner.write_text(code + oracle)
                binary = source.parent / "oracle"
                subprocess.run(["rustc", "+" + TOOLCHAIN, runner, "-o", binary], check=True)
                native += subprocess.check_output([binary], text=True)
            if native:
                (port / "objects_test.blood").write_text(native)
                subprocess.run(["blood", "test", "--engine", "native", "--db", port.parent / "native-db"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            if verify:
                self.assertIn("probe", report["verified_symbols"])
                self.assertGreaterEqual(report["verified_samples"], 64)
            return {f["name"]: f["todo"] for f in report["functions"]}

    def test_record_callback_and_independent_closure(self):
        todos = self.translate(r"""
#[derive(Clone, Copy)]
pub struct Point { x: i32, y: i32 }
#[derive(Clone)]
pub struct Reading { value: i32, valid: bool }
pub struct Shared { inner: &'static u32 }
pub trait Lookup {
    fn lookup(&self, pos: Point) -> Option<Reading>;
    fn shared(&self) -> Shared;
}
pub fn evaluate(source: &dyn Lookup, n: i32) -> i32 {
    let found = source.lookup(Point { x: n, y: 7 });
    found.map(|v| if v.valid { v.value } else { n }).unwrap_or(-1)
}
pub fn hidden(source: &dyn Lookup) -> u32 { *source.shared().inner }
pub fn escapes(source: &dyn Lookup, pos: Point) -> Option<Reading> {
    (|| source.lookup(pos))()
}
""", native="namespace baport\n", oracle=r"""
struct Map;
impl Lookup for Map {
    fn lookup(&self, pos: Point) -> Option<Reading> {
        if pos.x < 0 { None }
        else { Some(Reading { value: pos.x + pos.y, valid: pos.x != 0 }) }
    }
    fn shared(&self) -> Shared { Shared { inner: &9 } }
}
fn main() {
    println!("test \"record callback\" {{");
    for n in [-2, 0, 13] {
        println!("    assert evaluate(|p| if p.x < 0 {{ .None }} else {{ .Some(Reading {{ value: p.x + p.y, valid: p.x != 0 }}) }}, {n}) == {}", evaluate(&Map, n));
    }
    println!("}}");
}
""")
        self.assertIsNone(todos["evaluate"])
        self.assertTrue(todos["hidden"])
        self.assertTrue(todos["escapes"])

    def test_bound_virtual_method(self):
        todos = self.translate(r"""
use std::rc::Rc;
pub trait Measure {
    fn read(&self, n: i32) -> i32;
    fn ready(&self) -> bool;
    fn update(&mut self) -> bool;
    fn enter(&mut self, point: (i32, i32));
    fn previous(&mut self, key: &str) -> Option<String>;
    fn label(&self) -> &str;
}
pub struct Source { inner: Rc<dyn Measure>, other: Rc<dyn Measure> }
pub fn decide(source: &Source, n: i32) -> i32 {
    if n == 0 { return 0; }
    source.inner.read(n) + source.inner.read(n + 1)
}
pub fn check(source: &Source) -> bool { source.inner.ready() }
pub fn direct(source: &dyn Measure, n: i32) -> i32 { source.read(n) }
pub fn exclusive(source: &mut dyn Measure) -> bool { source.ready() }
pub struct Context<'a> { inner: &'a mut dyn Measure, count: i32 }
pub fn reborrow(source: &mut Context<'_>) -> i32 { source.inner.read(3) }
pub fn update(source: &mut Context<'_>) -> bool { source.inner.update() }
pub fn write(source: &mut dyn Measure) -> bool { source.update() }
pub fn twice(source: &mut dyn Measure, x: i32) {
    source.enter((x, 1));
    source.enter((2, x));
}
pub fn pop(source: &mut dyn Measure) -> Option<String> { source.previous("last") }
pub fn two(source: &Source) -> bool { source.inner.ready() && source.other.ready() }
pub fn mixed(source: &Source) -> bool { source.inner.ready() && source.inner.read(4) > 0 }
pub fn leak(source: &Source) -> &str { source.inner.label() }
pub fn alias(source: &Source) -> bool {
    let other = &source.inner;
    other.ready()
}
pub fn capture(source: &Source) -> bool { (|| source.inner.ready())() }
pub fn call(source: &Source) -> bool { check(source) }
""", native=r"""
namespace baport
test "bound virtual methods" {
    assert decide(|n| n * 2, 4) == 18
    assert decide(|n| 1 / n, 0) == 0
    assert check(|| true)
    assert !check(|| false)
    assert direct(|n| n + 1, 12) == 13
    assert exclusive(|| true)
    assert reborrow(|n| n * 4) == 12
}

""", oracle=r"""
struct Recorder(i32);
impl Measure for Recorder {
    fn read(&self, n: i32) -> i32 { n }
    fn ready(&self) -> bool { true }
    fn update(&mut self) -> bool { self.0 += 1; self.0 == 1 }
    fn enter(&mut self, (a, b): (i32, i32)) { self.0 = self.0 * 100 + a * 10 + b; }
    fn previous(&mut self, key: &str) -> Option<String> {
        (key == "last").then(|| "ok".to_owned())
    }
    fn label(&self) -> &str { "recorder" }
}
fn main() {
    let mut source = Recorder(0);
    println!("test \"exclusive virtual methods\" {{");
    println!("    let state = 0i32");
    let first = update(&mut Context { inner: &mut source, count: 0 });
    println!("    assert update(|| {{ state += 1; state == 1 }}) == {first}");
    println!("    assert state == {}", source.0);
    let second = write(&mut source);
    println!("    assert write(|| {{ state += 1; state == 1 }}) == {second}");
    println!("    assert state == {}", source.0);
    twice(&mut source, 5);
    println!("    twice(|p| {{ state = state * 100 + p.0 * 10 + p.1 }}, 5)");
    println!("    assert state == {}", source.0);
    println!("    assert pop(|key| if key == \"last\" {{ .Some(\"ok\") }} else {{ .None }}).unwrap_or(\"\") == {:?}",
        pop(&mut source).unwrap());
    println!("}}");
}
""")
        for name in ("decide", "check", "direct", "exclusive", "reborrow", "update", "write", "twice", "pop"):
            self.assertIsNone(todos[name], (name, todos[name]))
        for name in ("two", "mixed", "leak", "alias", "capture", "call"):
            self.assertIsNotNone(todos[name], name)

    def test_dynamic_callback_input(self):
        todos = self.translate(r"""
pub fn repeat(f: &mut dyn FnMut(i32) -> i32, n: i32) -> i32 {
    if n == 0 { return 0; }
    f(n) * 10 + f(n + 1)
}
pub fn accepts(f: &dyn Fn(&str) -> bool, s: &str) -> bool {
    f(s) || f("fallback")
}
pub fn name(f: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    f(&String::from("item"))
}
pub fn returns_ref<'a>(f: &dyn Fn() -> &'a str) -> &'a str { f() }
pub fn mutates(f: &dyn Fn(&mut i32), n: &mut i32) { f(n); }
pub fn stored(f: &dyn Fn(i32) -> i32) -> i32 { let g = f; g(3) }
pub fn forwarded(f: &mut dyn FnMut(i32) -> i32) -> i32 { repeat(f, 3) }
""", native=r"""
namespace baport
test "dynamic callbacks" {
    let calls = 0i32
    let value = repeat(|n| { calls += 1; n + calls }, 2)
    assert value == 35
    assert calls == 2
    assert repeat(|n| 1 / n, 0) == 0
    assert accepts(|s| s == "fallback", "other")
    assert !accepts(|s| s == "no", "other")
    assert name(|s| if s == "item" { .Some("ok") } else { .None }).unwrap_or("") == "ok"
}
""")
        for key in ("repeat", "accepts", "name"):
            self.assertIsNone(todos[key], (key, todos[key]))
        for key in ("returns_ref", "mutates", "stored", "forwarded"):
            self.assertIsNotNone(todos[key], key)

    def test_static_trait_objects(self):
        items = self.translate(r"""
pub trait Action<I> { fn code(&self) -> i32; }
pub struct Active;
impl<I> Action<I> for Active { fn code(&self) -> i32 { 5 } }
static ACTIVE: Active = Active;
pub fn active<I: 'static>() -> &'static dyn Action<I> { &ACTIVE }
pub fn alias<I: 'static>() -> &'static dyn Action<I> { &ACTIVE }
pub fn local<I: 'static>() -> &'static dyn Action<I> {
    static INNER: Active = Active;
    &INNER
}
pub fn effect<I: 'static>() -> &'static dyn Action<I> {
    std::hint::black_box(1);
    &ACTIVE
}
pub struct Other(i32);
impl<I> Action<I> for Other { fn code(&self) -> i32 { self.0 } }
static OTHER: Other = Other(7);
pub fn data<I: 'static>() -> &'static dyn Action<I> { &OTHER }
pub struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!() } }
impl<I> Action<I> for Guard { fn code(&self) -> i32 { 9 } }
static GUARD: Guard = Guard;
pub fn guarded<I: 'static>() -> &'static dyn Action<I> { &GUARD }
pub fn dispatch<I: 'static>() -> i32 { active::<I>().code() }
""", native="""
namespace baport
test "static identity is tied to the definition across instantiations" {
    let a = active<u32>()
    assert Active_code<u32>(a.value) == 5
    assert a.slot == active<i32>().slot
    assert a.slot == alias<u32>().slot
    assert local<i32>().slot != a.slot
}
""")
        for name in ("active", "alias", "local"):
            self.assertIsNone(items[name])
        for name in ("effect", "data", "guarded", "dispatch"):
            self.assertTrue(items[name], name)

    def test_rust_identity_and_receiver_order(self):
        items = self.translate(r"""
use std::any::Any;
#[derive(Copy, Clone)] struct A(u32);
#[derive(Copy, Clone)] struct B(u32);
#[derive(Copy, Clone)] struct Wrap<T>(T);
type Alias = A;
fn read(a: &A) -> Option<A> { (a as &dyn Any).downcast_ref::<Alias>().copied() }
pub fn choose<T: Copy>(yes: T, no: T, n: &usize) -> T {
    if (n as &dyn Any).is::<u64>() { no } else { yes }
}
pub fn probe(x: u32) -> u32 {
    let a = A(x % 256);
    let mut calls = 0u32;
    let good = (&{ calls += 1; a } as &dyn Any).is::<Alias>();
    let bad = (&{ calls = calls * 10 + 2; a } as &dyn Any).downcast_ref::<B>().copied();
    let hit = (&{ calls = calls * 10 + 3; a } as &dyn Any).downcast_ref::<A>().copied();
    let miss = (&{ calls = calls * 10 + 4; a } as &dyn Any).is::<B>();
    let w = (&Wrap(4usize) as &dyn Any).is::<Wrap<u64>>();
    let y = (&3u64 as &dyn Any).downcast_ref::<usize>().is_none();
    let n = match read(&a) { Some(z) => z.0, None => 999 };
    let m = match hit { Some(z) => z.0, None => 888 };
    n + m + calls * 1000 + good as u32 + 2 * bad.is_some() as u32 + 4 * miss as u32
        + 8 * w as u32 + 16 * y as u32 + choose(32u32, 64u32, &42)
}
""", verify=True, native=r"""namespace baport
test "generic body compares Rust types even when both lower to u64" {
    assert choose<u32>(7, 9, 42) == 7
    assert choose__u32(5, 8, 1) == 5
    assert probe(17) == 1234083
}
""")
        self.assertFalse(any(items.values()), items)

    def test_concrete_object_projection(self):
        items = self.translate(r"""
use std::any::Any;
trait LuaObject: Any { fn as_any(&self) -> &dyn Any; }
#[derive(Clone, Copy)]
struct ImmutableColor { r: f32, g: f32, b: f32, a: f32 }
impl LuaObject for ImmutableColor { fn as_any(&self) -> &dyn Any { self } }
struct LuaBindingSet { generation: u64, index: usize }
impl LuaObject for LuaBindingSet { fn as_any(&self) -> &dyn Any { self } }
fn erase(color: &ImmutableColor) -> &dyn Any { color }
fn color(o: &ImmutableColor) -> Option<ImmutableColor> {
    o.as_any().downcast_ref::<ImmutableColor>().copied()
}
fn binding(o: &LuaBindingSet) -> bool {
    o.as_any().is::<LuaBindingSet>() && o.as_any().downcast_ref::<ImmutableColor>().is_none()
}
pub fn probe(x: u32) -> u32 {
    let c = ImmutableColor { r: (x % 256) as f32, g: 0.0, b: 0.0, a: 1.0 };
    let set = LuaBindingSet { generation: 1, index: x as usize };
    let mut calls = 0;
    let absent = { calls += 1; &set }.as_any().downcast_ref::<ImmutableColor>().is_none();
    let v = match color(&c) { Some(v) => v.r as u32, None => 999 };
    v + 1000 * binding(&set) as u32 + 2000 * c.as_any().downcast_ref::<ImmutableColor>().is_some() as u32
        + 4000 * calls + 8000 * absent as u32 + (set.index % 7) as u32
}
""", verify=True, native="""
namespace baport
test "identity and concrete type across Any coercions" {
    let first = BaObjectRef { token: 7u64 }
    let second = BaObjectRef { token: 29u64 }
    let a = ImmutableColor_as_any(first)
    let b = erase(second)
    let c = LuaBindingSet_as_any(second)
    assert a.object.token == 7u64
    assert b.object.token == 29u64
    assert c.object.token == 29u64
    assert a.tag == b.tag
    assert a.tag != c.tag
}
""")
        self.assertFalse(any(items.values()), items)

    def test_any_borrow_retains_origin(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "objects.rs"
            source.write_text("""
pub struct Owned(String);
pub fn erase(x: &Owned) -> &dyn std::any::Any { x }
""")
            port = source.parent / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            (port / "escape_test.blood").write_text("""
namespace baport
test "live erased object" {
    let object = BaObjectRef { token: 3u64 }
    let erased = erase(object)
    object.token = 9u64
    assert erased.object.token == 3u64
}
""")
            result = subprocess.run(["blood", "check"], cwd=port, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("live_view", result.stdout + result.stderr)

    def test_non_copy_places_and_typed_temporaries(self):
        items = self.translate(r"""
use std::any::Any;
struct Payload(Vec<u32>);
type Alias = Payload;
struct Other(Vec<u32>);
pub fn probe(n: u32) -> u32 {
    let mut calls = 0u32;
    let mut obj = Payload(vec![n % 64]);
    let alias = &obj;
    let hit = (alias as &dyn Any).downcast_ref::<Alias>().is_some();
    let miss = ({ calls += 1; alias } as &dyn Any).downcast_ref::<Other>().is_some();
    obj.0.push(7);
    let empty = (&Vec::<Payload>::new() as &dyn Any).downcast_ref::<Vec<Alias>>().is_some();
    let temp = (&{ calls = calls * 10 + 2; Vec::<Alias>::new() } as &dyn Any)
        .downcast_ref::<Vec<Other>>().is_some();
    obj.0[0] + obj.0[1] + 1000 * calls + hit as u32 + 2 * miss as u32
        + 4 * empty as u32 + 8 * temp as u32
}
""", verify=True)
        self.assertIsNone(items["probe"])

    def test_reject_deref_hidden_by_alias_or_callback(self):
        # A direct Blood field access would read Outer.field0 (100),
        # while Rust follows two Deref calls and reads Inner.0 (1).
        items = self.translate(r"""
use std::any::Any;
use std::ops::Deref;
#[derive(Clone, Copy)] struct A(u32);
type Alias = A;
struct Inner(A);
struct Mid { inner: Inner }
struct Outer { field0: A, mid: Mid }
impl Deref for Mid {
    type Target = Inner;
    fn deref(&self) -> &Inner { assert!(self.inner.0.0 > 0); &self.inner }
}
impl Deref for Outer {
    type Target = Mid;
    fn deref(&self) -> &Mid { &self.mid }
}
pub fn aliases() -> Option<A> {
    let outer = Outer { field0: A(100), mid: Mid { inner: Inner(A(1)) } };
    let a = &outer.0;
    let b = a;
    (b as &dyn Any).downcast_ref::<Alias>().copied()
}
pub fn coerced(outer: &Outer) -> bool {
    let inner: &Inner = outer;
    (&inner.0 as &dyn Any).is::<Alias>()
}
pub fn pattern(outer: &Outer) -> bool {
    let (a, _) = (&outer.0, 2);
    (a as &dyn Any).downcast_ref::<Alias>().is_some()
}
pub fn rebind(outer: &Outer, flag: bool) -> bool {
    let mut a = outer.field0;
    if flag { a = outer.0; }
    (&a as &dyn Any).is::<Alias>()
}
pub fn callback(outer: &Outer) -> Option<A> {
    (&Some(1u32).map(|_| outer.0).unwrap() as &dyn Any).downcast_ref::<Alias>().copied()
}
pub fn argument(outer: &Outer) -> bool {
    Some(outer.0).map(|a| (&a as &dyn Any).is::<Alias>()).unwrap_or(false)
}
""")
        for name in ["aliases", "coerced", "pattern", "rebind", "callback", "argument"]:
            self.assertEqual(items[name], "Any projection through custom dereference", name)

    def test_reject_unproven_identity_and_escaping_views(self):
        items = self.translate(r"""
use std::any::Any;
trait Object: Any { fn as_any(&self) -> &dyn Any; }
struct Redirect(u32);
impl Object for Redirect { fn as_any(&self) -> &dyn Any { &self.0 } }
struct Effect(u32);
impl Object for Effect { fn as_any(&self) -> &dyn Any { assert!(self.0 > 0); self } }
pub fn redirect(x: &Redirect) -> bool { x.as_any().is::<Redirect>() }
pub fn effect(x: &Effect) -> bool { x.as_any().downcast_ref::<Effect>().is_some() }
pub fn dynamic(x: &dyn Object) -> bool { x.as_any().is::<Effect>() }
pub fn upcast(x: &dyn Object) -> bool { (x as &dyn Any).is::<Effect>() }
pub fn stored(x: &Effect) -> bool { let a = x as &dyn Any; a.is::<Effect>() }
pub fn mutable(x: &mut u32) -> bool { (x as &mut dyn Any).is::<u32>() }
pub fn modify(x: &mut u32) -> bool { (x as &mut dyn Any).downcast_mut::<u32>().is_some() }
pub fn erased(x: &dyn Any) -> bool { x.downcast_ref::<u32>().is_none() }
pub fn conditional(x: &u32, y: &usize, flag: bool) -> bool {
    (if flag { x as &dyn Any } else { y as &dyn Any }).is::<u32>()
}
pub fn escape(x: &u32) -> Option<&u32> { (x as &dyn Any).downcast_ref::<u32>() }
pub fn cell(x: &std::cell::Cell<u32>) -> bool { (x as &dyn Any).is::<std::cell::Cell<u32>>() }
pub fn generic<T: 'static>(x: &u32) -> bool { (x as &dyn Any).is::<T>() }
struct Inner { value: u32 }
struct Outer { inner: Inner }
impl std::ops::Deref for Outer {
    type Target = Inner;
    fn deref(&self) -> &Inner { assert!(self.inner.value != 0); &self.inner }
}
pub fn custom(x: &Outer) -> bool { (&x.value as &dyn Any).is::<u32>() }
""")
        for name in [
            "redirect", "effect", "dynamic", "upcast", "stored", "escape", "cell",
            "generic", "mutable", "modify", "erased", "conditional", "Redirect_as_any", "Effect_as_any",
        ]:
            self.assertTrue(items[name], (name, items))
        self.assertEqual(items["custom"], "Any projection through custom dereference")
