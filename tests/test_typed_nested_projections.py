import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub trait Unit: Copy { type Digit: Copy; }
impl Unit for i32 { type Digit = u16; }
impl Unit for i64 { type Digit = u32; }

pub trait Read: Copy {
    type Value: Unit;
    fn pack(&self, d: <Self::Value as Unit>::Digit) -> Vec<<Self::Value as Unit>::Digit> {
        vec![d]
    }
}
impl Read for u8 { type Value = i32; }
impl Read for u16 { type Value = i64; }

pub trait Store: Copy {
    type Stored: Copy;
    fn get(self) -> Self::Stored;
}
impl Store for u32 {
    type Stored = u16;
    fn get(self) -> u16 { self as u16 }
}
impl Store for u64 {
    type Stored = u32;
    fn get(self) -> u32 { (self as u32).wrapping_add(17) }
}

pub fn fetch<C, I: Read>(_r: I, c: C) -> <I::Value as Unit>::Digit
where C: Store<Stored = <I::Value as Unit>::Digit> {
    c.get()
}

pub fn forward<J: Read, S: Store<Stored = <J::Value as Unit>::Digit>>(r: J, s: S)
    -> <J::Value as Unit>::Digit {
    fetch(r, s)
}

pub fn narrow(c: u32) -> u16 { forward(0u8, c) }
pub fn wide(c: u64) -> u32 { forward(0u16, c) }
pub fn packed(c: u16) -> Vec<u16> { 0u8.pack(c) }
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! probe {
        ($reader:ty, $unit:ty, $store:ty, $digit:ty, $caller:ident) => {{
            let (reader, unit) = (stringify!($reader), stringify!($unit));
            let (store, digit) = (stringify!($store), stringify!($digit));
            for c in [0, 1, 65537, <$store>::MAX] {
                let d = fetch(0 as $reader, c);
                let forwarded = forward(0 as $reader, c);
                let expected = $caller(c);
                let packed = (0 as $reader).pack(d);
                println!("test \"projection {reader} {c}\" {{");
                println!("    assert fetch<{store}, {unit}, {reader}, {digit}>(move 0, move {c}{store}) == {d}{digit}");
                println!("    assert forward<{unit}, {reader}, {store}, {digit}>(move 0, move {c}{store}) == {forwarded}{digit}");
                println!("    assert fetch__{store}_{reader}(0, {c}{store}) == {d}{digit}");
                println!("    assert forward__{reader}_{store}(0, {c}{store}) == {forwarded}{digit}");
                println!("    assert {}({c}{store}) == {expected}{digit}", stringify!($caller));
                println!("    let values = pack<{unit}, {reader}, {digit}>(0, move {d}{digit})");
                println!("    assert values.len() == 1");
                println!("    assert values[0] == {}{digit}", packed[0]);
                println!("}}");
            }
        }}
    }
    probe!(u8, i32, u32, u16, narrow);
    probe!(u16, i64, u64, u32, wide);
    println!("test \"default method specialization\" {{");
    println!("    assert pack__u8(0, 19)[0] == {}u16", 0u8.pack(19)[0]);
    println!("    assert packed(19)[0] == {}u16", packed(19)[0]);
    println!("}}");
}
"""


DISPATCH = r"""
pub trait Component: Copy {
    type Word: Copy;
    fn remap<F: FnMut(Self::Word) -> Self::Word>(&self, f: F) -> Self;
}
impl Component for i32 {
    type Word = u16;
    fn remap<F: FnMut(u16) -> u16>(&self, mut f: F) -> Self {
        f(*self as u16) as i32
    }
}
impl Component for i64 {
    type Word = u32;
    fn remap<F: FnMut(u32) -> u32>(&self, mut f: F) -> Self {
        f(*self as u32) as i64
    }
}
pub trait Source: Copy {
    type Item: Component;
    fn size(&self) -> u32;
    fn build(&self, _n: u32) -> Vec<<Self::Item as Component>::Word> {
        vec![]
    }
    fn same(&self) -> Vec<<Self::Item as Component>::Word> {
        self.build(self.size())
    }
}
impl Source for u8 {
    type Item = i32;
    fn size(&self) -> u32 {
        *self as u32
    }
    fn build(&self, n: u32) -> Vec<u16> {
        vec![n as u16]
    }
}
impl Source for u16 {
    type Item = i64;
    fn size(&self) -> u32 {
        *self as u32
    }
}
pub fn make<T: Source>(r: T) -> Vec<<T::Item as Component>::Word> {
    r.build(17)
}
pub fn narrow(r: u8) -> Vec<u16> {
    make(r)
}
pub fn wide(r: u16) -> Vec<u32> {
    make(r)
}

pub fn fix<T: Source>(_r: T, item: T::Item, _word: <T::Item as Component>::Word) -> T::Item {
    item.remap(|w| w)
}
pub fn first(x: u16) -> i32 {
    fix(0u8, 65541, x)
}
pub fn second(x: u32) -> i64 {
    fix(0u16, 4294967302, x)
}
pub fn relay<J: Source>(v: J) -> Vec<<J::Item as Component>::Word> {
    make(v)
}
"""

DISPATCH_ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! run {
        ($src:ty, $item:ty, $word:ty, $value:expr, $make:ident, $fix:ident) => {{
            let t = stringify!($src);
            let args = concat!(stringify!($item), ", ", stringify!($src), ", ", stringify!($word));
            let same = (37 as $src).same();
            let expected = $make(37);
            let narrowed = $fix(12);
            println!("test \"nested operation {t}\" {{");
            println!("    let sized = same<{args}>(37)");
            println!("    assert sized.len() == {}", same.len());
            for (i, x) in same.iter().enumerate() {
                println!("    assert sized[{i}] == {x}");
            }
            for (i, call) in [
                format!("make<{args}>(move 37)"),
                format!("relay<{args}>(move 37)"),
                format!("make__{t}(37)"),
                format!("{}(37)", stringify!($make)),
            ].iter().enumerate() {
                println!("    let v{i} = {call}");
                println!("    assert v{i}.len() == {}", expected.len());
                for (j, x) in expected.iter().enumerate() {
                    println!("    assert v{i}[{j}] == {x}");
                }
            }
            println!("    assert fix<{args}>(move 0, move {}, move 12) == {narrowed}", $value);
            println!("    assert fix__{t}(0, {}, 12) == {narrowed}", $value);
            println!("    assert {}(12) == {narrowed}", stringify!($fix));
            println!("}}");
        }}
    }
    run!(u8, i32, u16, 65541, narrow, first);
    run!(u16, i64, u32, 4294967302i64, wide, second);
}
"""


DEREF = r"""
use std::ops::Deref;
pub trait Unit: Copy { type Word: Copy; }
impl Unit for u16 { type Word = u8; }
impl Unit for u32 { type Word = u16; }
pub trait Read {
    type Item: Unit;
    fn build(&self, x: u32) -> Vec<<Self::Item as Unit>::Word>;
    fn get(&self, x: u32) -> Self::Item;
}
pub struct Wrapper<I> { pub inner: I, pub offset: u32 }
impl<I: Deref> Read for Wrapper<I> where I::Target: Read {
    type Item = <I::Target as Read>::Item;
    fn build(&self, x: u32) -> Vec<<Self::Item as Unit>::Word> {
        self.inner.build(x + self.offset)
    }
    fn get(&self, x: u32) -> Self::Item {
        self.inner.get(x + self.offset)
    }
}
#[derive(Copy, Clone)]
pub struct A { pub value: u8 }
#[derive(Copy, Clone)]
pub struct B { pub value: u16 }
impl Read for A {
    type Item = u16;
    fn build(&self, x: u32) -> Vec<u8> { vec![self.value, x as u8] }
    fn get(&self, x: u32) -> u16 { self.value as u16 + x as u16 }
}
impl Read for B {
    type Item = u32;
    fn build(&self, x: u32) -> Vec<u16> { vec![x as u16, self.value] }
    fn get(&self, x: u32) -> u32 { self.value as u32 + 3*x }
}
#[derive(Copy, Clone)]
pub struct PtrA { pub node: A }
#[derive(Copy, Clone)]
pub struct PtrB { pub node: B }
impl Deref for PtrA {
    type Target = A;
    fn deref(&self) -> &A { &self.node }
}
impl Deref for PtrB {
    type Target = B;
    fn deref(&self) -> &B { &self.node }
}
pub fn read<I: Deref>(p: &Wrapper<I>, x: u32) -> <I::Target as Read>::Item where I::Target: Read {
    p.get(x)
}
pub fn one(w: &Wrapper<PtrA>, x: u32) -> u16 { read(w, x) }
pub fn two(w: &Wrapper<PtrB>, x: u32) -> u32 { read(w, x) }
pub fn build<I: Deref>(w: &Wrapper<I>, x: u32) -> Vec<<<I::Target as Read>::Item as Unit>::Word>
where I::Target: Read { w.build(x) }
pub fn pack_a(w: &Wrapper<PtrA>, x: u32) -> Vec<u8> { build(w, x) }
pub fn pack_b(w: &Wrapper<PtrB>, x: u32) -> Vec<u16> { build(w, x) }
"""

DEREF_ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! run {
        ($ptr:ident, $target:ident, $item:ty, $word:ty, $caller:ident, $pack:ident, $n:expr) => {{
            let w = Wrapper { inner: $ptr { node: $target { value: $n } }, offset: 11 };
            let p = stringify!($ptr);
            let t = stringify!($target);
            let args = format!("{t}, {p}, {}", stringify!($item));
            for x in [0, 5, 217] {
                let value = w.get(x);
                assert_eq!(value, read(&w, x));
                assert_eq!(value, $caller(&w, x));
                println!("test \"deref {p} {x}\" {{");
                println!("    let w = Wrapper<{p}> {{ inner: {p} {{ node: {t} {{ value: {} }} }}, offset: 11 }}", $n);
                println!("    assert Wrapper_I__get<{args}>(w, {x}) == {value}");
                println!("    assert Wrapper_I__get__{p}(w, {x}) == {value}");
                println!("    assert read<{args}>(w, {x}) == {value}");
                println!("    assert read__{p}(w, {x}) == {value}");
                println!("    assert {}(w, {x}) == {value}", stringify!($caller));
                let expected = w.build(x);
                assert_eq!(expected, build(&w, x));
                assert_eq!(expected, $pack(&w, x));
                let full = format!("{args}, {}", stringify!($word));
                for (i, call) in [
                    format!("Wrapper_I__build<{full}>"),
                    format!("Wrapper_I__build__{p}"),
                    format!("build<{full}>"),
                    format!("build__{p}"),
                    stringify!($pack).to_string(),
                ].iter().enumerate() {
                    println!("    let v{i} = {call}(w, {x})");
                    println!("    assert v{i}.len() == {}", expected.len());
                    for (j, word) in expected.iter().enumerate() {
                        println!("    assert v{i}[{j}] == {word}");
                    }
                }
                println!("}}");
            }
        }}
    }
    run!(PtrA, A, u16, u8, one, pack_a, 91);
    run!(PtrB, B, u32, u16, two, pack_b, 45919);
}
"""


SLICE = r"""
pub trait Pack: Copy {
    type Word: Copy;
    fn words(&mut self) -> &mut [Self::Word];
}
#[derive(Copy, Clone)]
pub struct Small(pub [u8; 3]);
#[derive(Copy, Clone)]
pub struct Big { pub extra: u16, pub data: [u16; 4] }
impl Pack for Small {
    type Word = u8;
    fn words(&mut self) -> &mut [u8] { &mut self.0 }
}
impl Pack for Big {
    type Word = u16;
    fn words(&mut self) -> &mut [u16] { &mut self.data }
}
pub trait Source {
    type Item: Pack;
    fn read(&self) -> Self::Item;
    fn write(&mut self, item: Self::Item);
}
impl Source for Small {
    type Item = Self;
    fn read(&self) -> Self { *self }
    fn write(&mut self, item: Self) { *self = item; }
}
impl Source for Big {
    type Item = Self;
    fn read(&self) -> Self { *self }
    fn write(&mut self, item: Self) { *self = item; }
}
pub fn swap<S: Source>(src: &mut S) {
    let mut item = src.read();
    let values = item.words();
    let first = values[0];
    values[0] = values[2];
    values[2] = first;
    src.write(item);
}
pub fn small(x: &mut Small) { swap(x); }
pub fn big(x: &mut Big) { swap(x); }
"""

SLICE_ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! verify {
        ($ty:ident, $scalar:ident, $caller:ident, $value:expr, $field:tt, $name:expr, $extra:expr) => {{
            let mut sample = $value;
            let before = sample.$field;
            $caller(&mut sample);
            let after = sample.$field;
            let ty = stringify!($ty);
            let scalar = stringify!($scalar);
            let field = $name;
            let extra = $extra;
            println!("test \"scoped slice {ty}\" {{");
            for (i, call) in [
                format!("swap<{ty}, {ty}, {scalar}>"),
                format!("swap__{ty}"),
                stringify!($caller).to_owned(),
            ].iter().enumerate() {
                println!("    let x{i} = {ty} {{ {extra}{field}: {before:?} }}");
                println!("    {call}(mut x{i})");
                println!("    assert x{i}.{field} == {after:?}");
                if !extra.is_empty() {
                    println!("    assert x{i}.extra == 91");
                }
            }
            println!("}}");
        }};
    }
    verify!(Small, u8, small, Small([0, 200, 255]), 0, "field0", "");
    verify!(Big, u16, big, Big { extra: 91, data: [65535, 0, 462, 831] }, data, "data", "extra: 91, ");
}
"""


RECEIVER = r"""
pub trait Width { fn width(&self) -> u32; }
impl Width for u32 {
    fn width(&self) -> u32 { *self + 7 }
}
pub struct Buffer<T> { pub data: Vec<T>, pub cols: u32 }
impl<T> Width for Buffer<T> {
    fn width(&self) -> u32 { self.cols + 7 }
}
impl<T> Width for &Buffer<T> {
    fn width(&self) -> u32 { self.cols + 91 }
}
pub fn read_width<S: Width + ?Sized>(source: &S) -> u32 {
    source.width()
}
impl<T> Buffer<T> {
    pub fn change(&mut self, next: u32) -> u32 {
        let old = read_width(self);
        self.cols = next;
        old + read_width(self)
    }
    pub fn by_reference(&self) -> u32 { read_width(&self) }
}
pub fn call(data: Vec<u8>, cols: u32) -> u32 {
    let mut buffer = Buffer { data, cols };
    let answer = buffer.change(6);
    answer + buffer.cols
}
pub fn indirect(cols: u32) -> u32 { call(vec![3, 5], cols) }
pub fn call_ref(data: Vec<u8>, cols: u32) -> u32 {
    let buffer = Buffer { data, cols };
    buffer.by_reference()
}
"""

RECEIVER_ORACLE = r"""
fn main() {
    println!("namespace baport");
    for cols in [0, 6, 12345] {
        let mut buffer = Buffer { data: vec![3u8, 5], cols };
        assert_ne!(read_width(&buffer), call_ref(buffer.data.clone(), cols));
        println!("test \"shared receiver {cols}\" {{");
        println!("    let b = Buffer<u8> {{ data: [3, 5], cols: {cols} }}");
        println!("    assert read_width<u32>({cols}) == {}", read_width(&cols));
        println!("    assert Buffer_T__width<u8>(b) == {}", buffer.width());
        println!("    assert _Buffer_T__width<u8>(b) == {}", buffer.by_reference());
        println!("    assert Buffer_T__width__u8(b) == {}", buffer.width());
        println!("    assert read_width__Buffer_u8_(b) == {}", read_width(&buffer));
        println!("    assert Buffer_T__change__u8(mut b, 6) == {}", buffer.change(6));
        println!("    assert b.cols == {} && b.data == [3u8, 5u8]", buffer.cols);
        println!("    assert call(move [3u8, 5u8], {cols}) == {}", call(buffer.data, cols));
        println!("    assert indirect({cols}) == {}", indirect(cols));
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NestedProjections(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        path = self.root / "lib.rs"
        path.write_text(source)
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=self.port,
                       check=True, stdout=subprocess.DEVNULL)
        return json.loads((self.port / "translation.json").read_text())

    def test_nested_result_and_equality(self):
        self.check_native(SOURCE, ORACLE, 9)

    def test_default_override_and_projected_callback(self):
        self.check_native(DISPATCH, DISPATCH_ORACLE, 2)

    def test_projected_deref_read(self):
        self.check_native(DEREF, DEREF_ORACLE, 6)

    def test_scoped_slice_dispatch(self):
        self.check_native(SLICE, SLICE_ORACLE, 2)

    def test_scoped_slice_rejects_effectful_projection(self):
        report = self.translate(SLICE.replace(
            "{ &mut self.0 }", "{ self.0[1] = 5; &mut self.0 }",
        ))
        blocked = [f["name"] for f in report["functions"] if f["todo"]]
        self.assertIn("small", blocked)
        self.assertNotIn("big", blocked)
        code = (self.port / "port.blood").read_text()
        self.assertNotIn("BaSlice_BaTrait_Pack_words<u8> for Small", code)

    def test_scoped_slice_rejects_escaping_local(self):
        report = self.translate(SLICE.replace(
            "src.write(item);", "src.write(item); let _ = first;",
        ))
        self.assertIn("swap", [f["name"] for f in report["functions"] if f["todo"]])

    def test_ambiguous_projected_implementor(self):
        report = self.translate(DEREF + r"""
pub trait Other { type Word: Copy; }
pub fn collide<I: Deref>(
    _w: &Wrapper<I>,
    _a: <<I::Target as Read>::Item as Unit>::Word,
    _b: <<I::Target as Read>::Item as Other>::Word,
) where I::Target: Read, <I::Target as Read>::Item: Other {}
""")
        self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], ["collide"])

    def test_mutable_deref_is_not_a_shared_view(self):
        source = DEREF + r"""
pub trait Edit: Read {
    fn set(&mut self, x: u32, value: Self::Item);
}
pub fn write<I: std::ops::DerefMut>(w: &mut Wrapper<I>, x: u32, v: <I::Target as Read>::Item)
where I::Target: Edit {
    w.inner.set(x + w.offset, v)
}
"""
        self.check_native(source, r"""
impl std::ops::DerefMut for PtrA {
    fn deref_mut(&mut self) -> &mut A { &mut self.node }
}
impl Edit for A {
    fn set(&mut self, x: u32, value: u16) { self.value += (x + value as u32) as u8; }
}
fn main() {
    let mut w = Wrapper { inner: PtrA { node: A { value: 1 } }, offset: 3 };
    println!(r#"namespace baport
impl BaTrait_Edit<u16> for A {{
    fn set(mut arg0: Self, move arg1: u32, move arg2: u16) {{
        arg0.value += (arg1 + arg2.to_u32()).to_u8()
    }}
}}
priv fn whole<T>(mut nodes: [T]) -> [T] from {{ nodes }} {{ nodes }}
priv fn lend(mut nodes: Vec<A>) -> Wrapper<[A]> from {{ nodes }} {{
    Wrapper<[A]> {{ inner: whole(mut nodes[..1]), offset: 3u32 }}
}}
test "mutable deref writes through the same target" {{
    let nodes: Vec<A> = [A {{ value: 1u8 }}]
    let w = lend(mut nodes)"#);
    for (x, v) in [(2, 7), (8, 11)] {
        write(&mut w, x, v);
        println!("    write<A, u16>(mut w, {x}u32, move {v}u16)");
        println!("    assert w.inner[0].value == {}u8 && w.offset == 3u32", w.inner.value);
    }
    println!("    assert nodes[0].value == {}u8", w.inner.value);
    println!("}}");
}
""", 1)

    def test_shared_receiver_keeps_reference_impl_distinct(self):
        self.check_native(RECEIVER, RECEIVER_ORACLE, 3, blocked={
            "Buffer_T__by_reference", "call_ref",
        })

    def check_native(self, rust, oracle, count, blocked=()):
        report = self.translate(rust)
        self.assertCountEqual([f["name"] for f in report["functions"] if f["todo"]], blocked)
        source = self.root / "oracle.rs"
        source.write_text(rust + oracle)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                        source, "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / "check.db"],
            cwd=self.port, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(json.loads(check.stdout)["ok"])
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=self.port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output)
        self.assertIn(f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output)

    def test_colliding_associated_names(self):
        report = self.translate(SOURCE + r"""
pub trait Other { type Digit; }
pub fn collide<I: Read>(a: <I::Value as Unit>::Digit, b: <I::Value as Other>::Digit)
    -> (<I::Value as Unit>::Digit, <I::Value as Other>::Digit)
where I::Value: Other {
    (a, b)
}
""")
        blocked = [f["name"] for f in report["functions"] if f["todo"]]
        self.assertEqual(blocked, ["collide"])
