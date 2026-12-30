import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


def translate(source_text, root, *flags):
    src = Path(root) / "probe.rs"
    src.write_text(source_text)
    out = Path(root) / "out"
    subprocess.run([*CLI, str(src), str(out), *flags], cwd=ROOT, check=True, capture_output=True)
    report = json.loads((out / "translation.json").read_text())
    return report, {f["name"]: f for f in report["functions"]}, out


# Literal copies of the serde_json MapKeySerializer writeback shape: a
# single-field carrier struct moving a mutable borrow onward, consumed by
# value. Mutations through the wrapper must land in the owner exactly once.
WRAPPER = '''
pub struct Inner { pub v: u64 }
struct Wrap<'a> { ser: &'a mut Inner }
impl<'a> Wrap<'a> {
    fn bump(self) { self.ser.v += 1; }
    fn bump_twice(self) { self.ser.v += 2; }
}
pub fn make(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump();
    x.v
}
pub fn make2(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump_twice();
    x.v * 10
}
pub fn entry(seed: u64) -> u64 {
    let mut i = Inner { v: seed % 100 };
    make(&mut i) + make2(&mut i)
}
'''

# Literal copy of the serde_json tri!/map_err handwritten propagation shape
# from ser.rs: the macro expands to a match on Ok/Err where the Err arm is a
# bare `return Err(e)` propagation, applied to a `.map_err(...)` receiver.
TRI = '''
pub mod io {
    pub struct Error;
    pub type Result<T> = std::result::Result<T, Error>;
}
pub struct Error { inner: io::Error }
impl Error {
    pub fn io(e: io::Error) -> Error { Error { inner: e } }
}
pub struct Fmt;
impl Fmt {
    pub fn write_i32(&self, v: i32) -> io::Result<()> { if v > 0 { Ok(()) } else { Err(io::Error) } }
}
pub struct Ser { pub formatter: Fmt }
struct Wrap<'a> { ser: &'a mut Ser }
macro_rules! tri {
    ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Err(e) } };
}
impl<'a> Wrap<'a> {
    pub fn serialize_i32(self, value: i32) -> Result<(), Error> {
        tri!(self.ser.formatter.write_i32(value).map_err(Error::io));
        self.ser.formatter.write_i32(value).map_err(Error::io)
    }
}
pub fn probe(v: i32) -> i32 {
    let mut s = Ser { formatter: Fmt };
    match (Wrap { ser: &mut s }).serialize_i32(v) {
        Ok(()) => 1,
        Err(_) => -1,
    }
}
'''

# Literal copy of the regex ReplacerRef::no_expansion delegation shape: a
# tuple struct carrying one mutable borrow, method delegating through it.
REPLACER = '''
pub trait Replacer {
    fn no_expansion(&mut self) -> Option<u32>;
}
pub struct ReplacerRef<'a, R>(&'a mut R);
impl<'a, R: Replacer> Replacer for ReplacerRef<'a, R> {
    fn no_expansion(&mut self) -> Option<u32> {
        self.0.no_expansion()
    }
}
pub struct Lit { pub v: u32 }
impl Replacer for Lit {
    fn no_expansion(&mut self) -> Option<u32> {
        self.v += 1;
        if self.v % 3 == 0 { Some(self.v) } else { None }
    }
}
pub fn probe(seed: u32) -> u32 {
    let mut lit = Lit { v: seed % 7 };
    let mut total = 0u32;
    for _ in 0..3 {
        let mut r = ReplacerRef(&mut lit);
        if let Some(v) = r.no_expansion() { total += v; }
    }
    total * 100 + lit.v
}
'''

# Literal copies of TheAlgorithms/Rust math/random.rs: IterMut carrying the
# generator borrow, with next() delegating into the owner.
RANDOM = '''
pub struct PCG32 {
    state: u64,
    multiplier: u64,
    increment: u64,
}
pub struct IterMut<'a> {
    pcg: &'a mut PCG32,
}
impl PCG32 {
    pub fn new(seed: u64, multiplier: u64, stream: u64) -> Self {
        let increment = (stream << 1) | 1;
        let mut pcg = PCG32 { state: 0, multiplier, increment };
        pcg.next();
        pcg.state = pcg.state.wrapping_add(seed);
        pcg.next();
        pcg
    }
    #[inline]
    pub fn next(&mut self) {
        self.state = self
            .state
            .wrapping_mul(self.multiplier)
            .wrapping_add(self.increment);
    }
    #[inline]
    pub fn get_u32(&mut self) -> u32 {
        self.next();
        let state = self.state;
        let xorshifted = (((state >> 18) ^ state) >> 27) as u32;
        let rot = (state >> 59) as u32;
        xorshifted.rotate_right(rot)
    }
}
impl Iterator for IterMut<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<Self::Item> {
        Some(self.pcg.get_u32())
    }
}
pub fn probe(seed: u64) -> u64 {
    let mut pcg = PCG32::new(seed, 6364136223846793005_u64, 1442695040888963407_u64 % (1u64 << 63));
    let mut it = IterMut { pcg: &mut pcg };
    let a = it.next().unwrap_or(0) as u64;
    let b = it.next().unwrap_or(0) as u64;
    (a << 20) ^ b
}
'''

NEGATIVES = '''
pub struct Inner { pub v: u64 }
struct Wrap<'a> { ser: &'a mut Inner }
struct Tup<'a>(&'a mut Inner);
struct SliceWrap<'a> { haystack: &'a mut [u8] }
impl<'a> Wrap<'a> {
    fn bump(self) { self.ser.v += 1; }
}
pub fn returned(x: &mut Inner) -> Wrap<'_> { Wrap { ser: x } }
pub fn returned_tup(x: &mut Inner) -> Tup<'_> { Tup(x) }
pub fn stored(x: &mut Inner) -> u64 {
    let mut v = Vec::new();
    if x.v > 100 { v.push(Wrap { ser: x }); }
    x.v
}
pub fn ok_use(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump();
    x.v
}
pub fn entry(seed: u64) -> u64 {
    let mut i = Inner { v: seed % 50 };
    ok_use(&mut i)
}
'''


class LoanWrapperTest(unittest.TestCase):
    def test_generic_reborrow(self):
        source = r"""
pub struct Lease<'a, T: ?Sized>(&'a mut T);
pub trait Count {
    fn borrow(&mut self) -> Lease<'_, Self> { Lease(self) }
    fn add(&mut self, n: u32);
}
impl<T: Count + ?Sized> Lease<'_, T> {
    pub fn touch(&mut self, n: u32) { self.0.add(n); }
}
#[derive(Copy, Clone)]
pub struct Acc { pub v: u32 }
impl Count for Acc {
    fn add(&mut self, n: u32) { self.v = self.v * 10 + n; }
}
pub fn loan<T>(v: &mut T) -> Lease<'_, T> { Lease(&mut *v) }
pub struct Container<T> { pub value: T, pub count: u32 }
pub struct View<'a, T> { pub source: &'a mut Container<T> }
pub fn lend<T>(v: &mut Container<T>) -> View<'_, T> { View { source: v } }
pub fn noisy<T>(v: &mut Container<T>) -> View<'_, T> {
    v.count += 1;
    View { source: v }
}
impl View<'_, u32> {
    fn bump(self) {
        self.source.count += 7;
        self.source.value += self.source.count;
    }
}
pub fn use_view(v: &mut Container<u32>) -> u32 {
    let w = lend(v);
    w.bump();
    v.value
}
pub fn wrapped(seed: u32) -> u32 {
    let mut v = Container { value: seed % 100, count: 1 };
    use_view(&mut v)
}
pub fn through<T: Count>(a: &mut T) {
    let mut r = loan(a);
    r.touch(8);
    r.touch(3);
}
pub fn run(x: u32) -> u32 {
    let mut a = Acc { v: x % 23 };
    let alias = &mut a;
    let mut w = alias.borrow();
    w.touch(6);
    through(&mut a);
    if x % 2 == 0 { return a.v; }
    let mut again = Count::borrow(&mut a);
    again.touch(7);
    a.v
}
pub fn generic<R: Count>(x: &mut R) {
    let mut y = x.borrow();
    y.touch(7)
}
pub fn concrete(x: u32) -> u32 {
    let mut a = Acc { v: x % 23 };
    generic(&mut a);
    a.v
}

#[derive(Copy, Clone)]
pub struct Bad { pub v: u32 }
impl Count for Bad {
    fn add(&mut self, n: u32) { self.v += n; }
    fn borrow(&mut self) -> Lease<'_, Self> {
        self.v += 67;
        Lease(self)
    }
}
pub fn via_bad(a: &mut Bad) {
    let mut w = a.borrow();
    w.touch(5);
}
pub fn capture(a: &mut Acc) {
    let r = a.borrow();
    let mut f = move || r.0.v += 1;
    f();
}
pub fn stored(a: &mut Acc) {
    let x = Some(a.borrow());
    if let Some(r) = x { r.0.v += 1; }
}
pub struct Guard<'a, T>(&'a mut T);
impl<T> Drop for Guard<'_, T> { fn drop(&mut self) { panic!() } }
pub fn guarded<T>(a: &mut T) -> Guard<'_, T> { Guard(a) }
pub fn effect<T>(a: &mut T) -> Lease<'_, T> {
    if std::mem::size_of::<T>() != 0 { panic!() }
    Lease(a)
}
pub fn computed(pair: &mut [Acc; 2], i: usize) {
    let mut r = loan(&mut pair[i]);
    r.touch(4);
}
"""
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(source, root, "--verify", "--edges", "--count", "64")
            self.assertTrue({"run", "concrete", "wrapped"} <= set(report["verified_symbols"]))
            self.assertGreaterEqual(report["verified_samples"], 192)
            for name in ("generic", "Bad_borrow", "via_bad", "capture", "stored", "noisy",
                         "guarded", "effect", "computed"):
                self.assertTrue(items[name]["todo"], name)
            (out / "direct.blood").write_text("""namespace baport
test "direct, specialized and in-place loans share one owner" {
    let owner: [Acc; 1] = [Acc { v: 1 }]
    let a = borrow<Acc>(mut owner)
    assert a[0].v == 1
    Lease_____T__touch<Acc>(mut owner[0], 6)
    let b = loan<Acc>(mut owner)
    assert b[0].v == owner[0].v
    through<Acc>(mut owner[0])
    let c = borrow__Acc(mut owner)
    Lease_____T__touch__Acc(mut c[0], 7)
    assert owner[0].v == 16837
    assert run(1) == owner[0].v
    let d = loan__Acc(mut owner)
    generic__Acc(mut d[0])
    assert owner[0].v == 168377
    let state: [Container<u32>; 1] = [Container<u32> { value: 4, count: 1 }]
    let first = lend<u32>(mut state)
    assert first[0].count == 1
    state[0].count += 7
    let second = lend<u32>(mut state)
    assert second[0].count == 8
    state[0].value += state[0].count
    assert state[0].value == wrapped(4)
    assert state[0].count == 8
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(root) / "fresh.db"],
                cwd=out, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_partial_loan_adapters(self):
        source = r"""
#![allow(dead_code)]
use std::rc::Rc;
pub struct Node { value: i32, parent: Option<u32> }
pub struct Layer { nodes: Vec<Node>, hidden: Box<dyn Fn()> }
pub struct Graph { left: Layer, right: Layer, cache: Rc<u32> }
pub struct A<'a> { graph: &'a mut Graph }
pub struct B<'a>(&'a mut Graph);
pub trait Visit {
    fn value(&self, at: u32) -> i32;
    fn update(&mut self, at: u32, value: i32, edge: Option<u32>);
}
impl Visit for A<'_> {
    fn value(&self, at: u32) -> i32 { self.graph.left.nodes[at as usize].value }
    fn update(&mut self, at: u32, value: i32, edge: Option<u32>) {
        self.graph.left.nodes[at as usize].value = value;
        self.graph.left.nodes[at as usize].parent = edge;
    }
}
impl Visit for B<'_> {
    fn value(&self, at: u32) -> i32 { self.0.right.nodes[at as usize].value }
    fn update(&mut self, at: u32, value: i32, edge: Option<u32>) {
        self.0.right.nodes[at as usize].parent = edge;
        self.0.right.nodes[at as usize].value = value;
    }
}
impl Graph {
    fn lookup(&self, at: u32) -> i32 { self.right.nodes[at as usize].value }
}
pub fn read(a: &A, at: u32) -> i32 { a.graph.lookup(at) }
pub fn maybe(a: &mut A, at: u32, edge: Option<u32>) -> bool {
    if edge.is_none() { return false; }
    a.graph.left.nodes[at as usize].parent = edge;
    true
}
pub fn hidden(a: &A) { (a.graph.left.hidden)() }
pub fn escape<'a>(a: &'a A) -> &'a Node { &a.graph.left.nodes[0] }
pub fn redirect<'a>(a: &mut A<'a>, g: &'a mut Graph) { a.graph = g; }
pub fn replace(a: &mut A, b: &mut A) { std::mem::swap(a.graph, b.graph); }
pub fn select<T: Visit>(v: &T) -> i32 { v.value(0) }
pub fn dispatch(a: &A) -> i32 { select(a) }
pub fn keep<'a, 'b>(a: &'b A<'a>) -> &'b A<'a> { a }
pub fn stash<'a, 'b>(a: &'b A<'a>) -> (&'b A<'a>,) { (a,) }
pub fn array<'a, 'b>(a: &'b A<'a>) -> [&'b A<'a>; 1] { [a] }
pub fn capture<'a, 'b>(a: &'b A<'a>) -> impl Fn() -> i32 + 'b {
    move || a.graph.lookup(0)
}
pub fn overwrite(a: &mut A, g: Graph) { *a.graph = g; }
pub fn alias(a: &mut A, at: u32) { let other = a; other.graph.left.nodes[at as usize].value += 1; }
pub fn indirect(a: &A, at: u32) -> i32 { read(a, at) }
pub struct Bad<'a> { graph: &'a mut Graph }
impl Drop for Bad<'_> {
    fn drop(&mut self) { (self.graph.left.hidden)(); }
}
pub fn drop_adapter(a: Bad) -> i32 { a.graph.lookup(0) }
pub struct Target { data: Layer }
impl std::ops::Deref for Graph {
    type Target = Target;
    fn deref(&self) -> &Target { panic!("read") }
}
impl std::ops::DerefMut for Graph {
    fn deref_mut(&mut self) -> &mut Target { panic!("write") }
}
pub fn custom(a: &mut A) { a.graph.data.nodes[0].value = 9; }
pub struct Pair<'a>(pub &'a mut Graph, pub &'a mut Graph);
pub fn second(a: &mut Pair) { a.1.left.nodes[0].value = 5; }
impl Graph {
    fn swap(&mut self, other: &mut Graph) { std::mem::swap(self, other); }
}
pub fn forward(a: &mut A, other: &mut Graph) { a.graph.swap(other); }
"""
        bridge = r"""
namespace baport
extern service Probe {
    fn observe(value: i32, edge: i32) = "observe"
}
@export("visit")
pub fn visit(mode: i32, at: u32, value: i32, linked: bool) -> i32 {
    let g = GraphView {
        left: LayerView { nodes: [Node { value: 3, parent: .Some(1) }, Node { value: 4, parent: .None }] },
        right: LayerView { nodes: [Node { value: 5, parent: .None }, Node { value: 6, parent: .Some(0) }] }
    }
    let edge: Option<u32> = if linked { .Some(7u32) } else { .None }
    let result = if mode == 0 {
        A_____update(mut g, at, value, edge)
        A_____value(g, at)
    } else if mode == 1 {
        B_____update(mut g, at, value, edge)
        B_____value(g, at)
    } else if mode == 2 {
        if maybe(mut g, at, edge) { 1 } else { 0 }
    } else if mode == 3 {
        read(g, at)
    } else {
        A_____value(g, at)
    }
    provide { Probe } {
        for n in g.left.nodes { Probe.observe(n.value, n.parent.unwrap_or(100u32).to_i32()) }
        for n in g.right.nodes { Probe.observe(n.value, n.parent.unwrap_or(100u32).to_i32()) }
    }
    result
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, items, out = translate(source, root)
            for name in ("hidden", "escape", "redirect", "replace", "dispatch",
                         "keep", "stash", "array", "capture", "overwrite", "alias",
                         "indirect", "drop_adapter", "custom", "second", "forward"):
                self.assertTrue(items[name]["todo"], name)
            for name in ("A_____value", "B_____value", "A_____update", "B_____update", "read", "maybe"):
                self.assertIsNone(items[name]["todo"], items[name])
            package = out / "package.blood"
            package.write_text(package.read_text().replace(
                "\n}", '\n    ffi: Ffi { symbols: ["observe", "visit"] }\n}'))
            (out / "bridge.blood").write_text(bridge)
            subprocess.run(["blood", "build", "baport", "--db", root / "ffi.db", "--release",
                            "--emit", "staticlib", "-o", root / "libprobe.a"], cwd=out, check=True)
            host = root / "host.rs"
            host.write_text(source + Path(__file__).with_name("partial_loan_host.rs").read_text())
            subprocess.run(["rustc", "+nightly-2026-10-01", "--edition=2024", host,
                            "-L", root, "-o", root / "host"], check=True)
            run = subprocess.run([root / "host"], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)

    def test_writeback_exactness_against_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(WRAPPER, root, "--verify", "--edges", "--count", "40")
            for name in ("make", "make2", "entry"):
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_tri_map_err_handwritten_propagation(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(TRI, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)
            (out / "port_test.blood").write_text('''namespace baport
test "tri map_err propagation converts once on the failure path" {
    assert probe(5) == 1
    assert probe(0) == -1
    assert probe(-3) == -1
    assert probe(1) == 1
}
''')
            result = subprocess.run(["blood", "test"], cwd=out, capture_output=True, text=True)
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)

    def test_replacer_ref_delegation_literal_copy(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(REPLACER, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertIsNone(items["ReplacerRef__a__R__no_expansion"]["todo"],
                              items["ReplacerRef__a__R__no_expansion"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_iter_mut_next_literal_copy(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(RANDOM, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["IterMut_____next"]["todo"], items["IterMut_____next"]["todo"])
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_returned_reborrows_and_stored_wrappers(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(NEGATIVES, root)
            self.assertIsNone(items["returned"]["todo"])
            self.assertIsNone(items["returned_tup"]["todo"])
            (out / "returned_test.blood").write_text("""namespace baport
test "both constructors retain the lender" {
    let owner = [Inner { v: 7 }]
    let named = returned(mut owner)
    named[0].v += 9
    let tuple = returned_tup(mut owner)
    tuple[0].v *= 3
    assert owner[0].v == 48
}
""")
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", Path(root) / "native.db"],
                cwd=out, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
            )
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)
            self.assertEqual(items["stored"]["todo"], "stored loan wrapper")
            self.assertIsNone(items["ok_use"]["todo"], items["ok_use"]["todo"])
            # A single-field carrier of a mutable slice borrow is not a sized
            # owned referent, so it keeps the classic diagnosis instead of
            # becoming transparent.
            diagnostics = "\\n".join(report.get("diagnostics", []))
            self.assertNotIn("SliceWrap", json.dumps({f["name"]: f.get("instances") for f in report["functions"]}))



# Hostile wrapper uses from review: field reassignment, returns, enum/tuple/
# container storage must all stay todo; direct receiver, write-through and
# re-aliased receivers verify bit-exact against Rust.
HOSTILE_W = '''pub struct W<'a> {
    pub r: &'a mut u32,
}
impl<'a> W<'a> {
    pub fn add(self, n: u32) {
        *self.r = self.r.wrapping_add(n);
    }
    pub fn bump(&mut self) {
        *self.r = self.r.wrapping_add(1);
    }
}

// case 1: field reassignment must be TODO
pub fn case_reassign(seed: u32) -> u32 {
    let mut a = seed % 7;
    let mut b = 5u32;
    let mut w = W { r: &mut a };
    w.bump();
    w.r = &mut b;
    w.bump();
    a
}

// case 2: return-through-function must be TODO
fn idw<'a>(w: W<'a>) -> W<'a> {
    w
}
pub fn case_identity(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let w2 = idw(w);
    w2.add(3);
    a
}

// case 3: wrapper inside Option must be TODO
pub fn case_option(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let o = Some(w);
    if let Some(q) = o {
        q.add(5);
    }
    a
}

// case 4: wrapper inside tuple must be TODO
pub fn case_tuple(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let t = (w, 1u32);
    t.0.add(t.1);
    a
}

// case container: wrapper in Vec must be TODO
pub fn case_vec(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let mut v = Vec::new();
    v.push(w);
    for q in v {
        q.add(5);
    }
    a
}

// positive: direct receiver use and write-through still translate exactly
pub fn case_direct(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    w.add(seed % 5);
    a
}

// positive: write through the field
pub fn case_write_through(seed: u32) -> u32 {
    let mut a = seed % 11;
    let mut w = W { r: &mut a };
    w.bump();
    *w.r = w.r.wrapping_add(2);
    a
}

// positive: let re-alias chains as receivers
pub fn case_realias(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    let w2 = w;
    w2.add(4);
    a
}
'''

POSITIVE_W = '''pub struct W<'a> {
    pub r: &'a mut u32,
}
impl<'a> W<'a> {
    pub fn add(self, n: u32) {
        *self.r = self.r.wrapping_add(n);
    }
    pub fn bump(&mut self) {
        *self.r = self.r.wrapping_add(1);
    }
}

pub fn case_direct(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    w.add(seed % 5);
    a
}

pub fn case_write_through(seed: u32) -> u32 {
    let mut a = seed % 11;
    let mut w = W { r: &mut a };
    w.bump();
    *w.r = w.r.wrapping_add(2);
    a
}

pub fn case_realias(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    let w2 = w;
    w2.add(4);
    a
}
'''

class HostileWrapperTest(unittest.TestCase):
    def translate(self, text, verify):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        src = Path(tmp.name) / "input.rs"
        out = Path(tmp.name) / "out"
        src.write_text(text)
        extra = ["--verify", "--edges", "--count", "40"] if verify else []
        result = subprocess.run([*CLI, str(src), str(out), *extra], capture_output=True, text=True)
        return result, out

    def test_escape_shapes_stay_todo(self):
        result, out = self.translate(HOSTILE_W, False)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((out / "translation.json").read_text())
        fs = report["functions"] if isinstance(report, dict) else report
        items = {f["name"]: f for f in fs}
        for name in ["case_reassign", "case_option", "case_tuple", "case_vec", "idw", "case_identity"]:
            self.assertIsNotNone(items[name].get("todo"), f"{name} must stay todo")

    def test_exact_positions_verify_against_rust(self):
        result, out = self.translate(POSITIVE_W, True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((out / "translation.json").read_text())
        verified = set(report.get("verified_symbols", []))
        for name in ["case_direct", "case_write_through", "case_realias"]:
            self.assertIn(name, verified, f"{name} not verified against rust")
        self.assertGreaterEqual(report.get("verified_samples", 0), 120)


if __name__ == "__main__":
    unittest.main()
