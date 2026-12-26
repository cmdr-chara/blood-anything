import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TraitWitnesses(unittest.TestCase):
    def translate(self, root: Path, source: str, verify: bool = True):
        path = root / "fixture.rs"
        port = root / "port"
        path.write_text(source)
        result = subprocess.run(
            [*CLI, path, port, *(["--verify", "--edges", "--count", "100"] if verify else [])],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        check = subprocess.run(
            ["blood", "check"], cwd=port, capture_output=True, text=True
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_inherited_and_overridden_operations_and_independent_copy_bounds(self):
        source = r"""
pub struct Token(pub i32);
pub fn leaf<'a, T: Copy + 'a, U>(x: &'a T, y: U) -> (T, U, T) { (*x, y, *x) }
pub fn mid<T: Copy, U>(x: &T, y: U) -> (T, U, T) { leaf(x, y) }
pub fn top<T: Copy, U>(x: &T, y: U) -> (T, U, T) { mid(x, y) }
pub fn affine(x: i32) -> i32 {
    let mut n = x % 100;
    let t = top(&{ n += 2; n }, Token({ n *= 3; n }));
    t.0 * 1000 + t.1.0 * 10 + t.2 + n
}

pub trait Blocked {
    fn read(&self) -> i32 { std::process::id() as i32 }
    fn valid(&self) -> i32;
}
impl Blocked for i32 { fn valid(&self) -> i32 { *self } }
pub fn rejected<T: Blocked>(x: &T) -> i32 { x.read() }
pub fn accepted<T: Blocked>(x: &T) -> i32 { x.valid() }

pub trait Value: Copy {
    fn value(self) -> i32;
    fn mix(self, k: i32) -> i32 { self.value() * 5 + k }
}
impl Value for i32 { fn value(self) -> i32 { self } }
impl Value for i16 {
    fn value(self) -> i32 { self as i32 }
    fn mix(self, k: i32) -> i32 { self.value() - k }
}
pub fn calc<T: Value>(x: T, n: &mut i32) -> i32 {
    let v = { *n += 2; x }.mix({ *n *= 3; *n });
    v + x.mix(2) + *n
}
pub fn effects(x: i32) -> i32 {
    let mut n = x % 11;
    let a = calc(x % 100, &mut n);
    let b = calc((x % 100) as i16, &mut n);
    a * 1000 + b + n
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            port, report = self.translate(Path(temporary), source)
            self.assertCountEqual(report["verified_symbols"], ["affine", "effects"])
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["rejected"], "inherited trait operation witness")
            for name in ("accepted", "calc", "leaf", "mid", "top"):
                self.assertIsNone(todos[name], name)
            (port / "direct.blood").write_text("""
namespace baport

test "inherited operations" {
    assert accepted<i32>(7) == 7
    let n = 1
    assert calc<i32>(move 3, mut n) == 50 && n == 9
    assert calc<i16>(move 3i16, mut n) == 4 && n == 33
    let t = top<i32, Token>(2, move Token { field0: 8 })
    assert t.0 == 2 && t.1.field0 == 8 && t.2 == 2
}
""")
            blood = subprocess.run(
                ["blood", "test", "inherited operations"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr)

    def test_forwarded_supertraits_associated_types_and_projection_fields(self):
        source = r"""
pub trait Primitive: Copy + PartialEq {
    fn maximum() -> Self;
}
pub trait NumCast: Primitive {}
impl Primitive for u32 {
    fn maximum() -> Self { u32::MAX }
}
impl NumCast for u32 {}

fn inner<T: Primitive>(x: T) -> T {
    if T::maximum() == x { x } else { T::maximum() }
}
fn middle<T: Primitive>(x: T) -> T { inner(x) }
pub fn outer<T: NumCast>(x: T) -> T { inner(x) }
pub fn deep<T: NumCast>(x: T) -> T { middle(x) }
pub fn auto<T: Send + Sync + Unpin + Primitive>(x: T) -> T { inner(x) }
pub fn neg<T: core::ops::Neg<Output = T> + Copy>(x: T) -> T { -x }
pub fn unequal<T: Eq>(left: &[T], right: &[T]) -> bool { left[0] != right[0] }
pub trait UnusedLocal: Ord {}
pub fn unused_bounds<T: Ord + UnusedLocal>(x: T) -> T { x }
pub fn ordered_use<T: Ord>(left: T, right: T) -> bool { left < right }
pub struct Bag<T> { value: T }
impl<T: Ord + UnusedLocal> Bag<T> {
    pub fn into_inner(self) -> T { self.value }
}
pub fn use_outer() -> u32 { outer(17u32) }

pub trait Pixel: Copy {
    type Subpixel: Copy;
    fn first(&self) -> Self::Subpixel;
}
#[derive(Clone, Copy)]
pub struct One<T: Copy> { pub v: T }
impl Pixel for One<u32> {
    type Subpixel = u32;
    fn first(&self) -> u32 { self.v }
}
fn inner_pixel<P: Pixel>(x: P::Subpixel) -> P::Subpixel { x }
pub fn outer_pixel<P: Pixel>(x: P::Subpixel) -> P::Subpixel { inner_pixel::<P>(x) }
pub fn use_pixel() -> u32 { outer_pixel::<One<u32>>(23) }

pub trait Fl: Copy {
    type Int: Copy;
    fn to_int(self) -> Self::Int;
}
impl Fl for f32 {
    type Int = u32;
    fn to_int(self) -> u32 { self.to_bits() }
}
pub struct Norm<F: Fl> { pub m: F::Int, pub e: i32 }
pub fn make_norm<F: Fl>(x: F) -> Norm<F> { Norm { m: x.to_int(), e: 3 } }
pub fn use_norm() -> u32 { make_norm(1.5f32).m }

pub trait Unbounded {
    type Item;
}
pub struct UC;
impl Unbounded for UC { type Item = u32; }
pub fn duplicate_projection<T: Unbounded>(x: T::Item) -> (T::Item, T::Item)
where
    T::Item: Copy,
{
    (x, x)
}
pub fn use_duplicate() -> (u32, u32) { duplicate_projection::<UC>(5) }

pub trait Read {}
pub trait HeaderReader {
    fn magic(&mut self) -> u8 { 9 }
}
impl<R: Read> HeaderReader for R {}
pub struct R32(pub u8);
impl Read for R32 {}
pub fn uses_blanket<R: Read>(mut reader: R) -> u8 { reader.magic() }

pub struct Wrap<T>(pub T);
pub trait Get {
    fn get(&self) -> u8;
}
impl<T: Primitive> Get for Wrap<T> {
    fn get(&self) -> u8 { 0 }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, source)
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "outer",
                "deep",
                "auto",
                "neg",
                "unequal",
                "outer_pixel",
                "make_norm",
                "duplicate_projection",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertIsNone(functions["uses_blanket"]["todo"])
            self.assertCountEqual(
                report["verified_symbols"], ["use_outer", "use_pixel", "use_norm"]
            )
            (port / "direct_witnesses.blood").write_text(
                'namespace baport\n\n'
                'test "direct generic witnesses" {\n'
                "    assert outer<u32>(17u32) == 4294967295u32\n"
                "    assert outer<u32>(4294967295u32) == 4294967295u32\n"
                "    assert outer_pixel<u32, One<u32>>(23u32) == 23u32\n"
                "    let n = make_norm<u32, f32>(1.5)\n"
                "    assert n.m == 1069547520u32 && n.e == 3\n"
                "    let d = duplicate_projection<u32, UC>(4u32)\n"
                "    assert d.0 == 4u32 && d.1 == 4u32\n"
                "}\n"
            )
            generated = (port / "port.blood").read_text() + (port / "module.blood").read_text()
            def signature(name):
                line = next(line for line in generated.splitlines() if line.startswith(f"pub fn {name}<"))
                return line
            for name in ["outer", "deep"]:
                self.assertIn("BaTrait_Primitive", signature(name))
                self.assertNotIn("NumCast", signature(name))
            self.assertNotIn("marker", signature("auto"))
            self.assertIn("BaTrait_std_ops_Neg", signature("neg"))
            self.assertIn("BaTrait_std_cmp_PartialEq", signature("unequal"))
            self.assertNotIn("Ord", signature("unused_bounds"))
            self.assertNotIn("UnusedLocal", signature("unused_bounds"))
            self.assertIn("T: Ord + Eq", signature("ordered_use"))
            self.assertNotIn("Ord", signature("Bag_T__into_inner"))
            self.assertNotIn("UnusedLocal", signature("Bag_T__into_inner"))
            get_signature = next(
                line for line in generated.splitlines()
                if line.startswith("pub fn") and "__get<" in line
            )
            self.assertNotIn("BaTrait_Primitive", get_signature)
            blood = subprocess.run(
                ["blood", "test", "direct generic witnesses"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr)

    def test_affine_projection_fields_do_not_require_copy(self):
        source = r"""
pub trait Collect: Sized {
    type Item;
    type Buffer;
}
pub trait Homogeneous: Collect {}
impl<T: Collect> Homogeneous for T {}

pub struct Pair;
impl Collect for Pair {
    type Item = u32;
    type Buffer = Vec<Option<u32>>;
}

use std::iter::Fuse;
pub struct Hybrid<I: Iterator, T: Homogeneous> {
    pub iter: Fuse<I>,
    pub buf: T::Buffer,
}
pub fn into_buffer<I: Iterator, T: Homogeneous>(this: Hybrid<I, T>) -> T::Buffer {
    this.buf
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, source, verify=False)
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["into_buffer"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertNotIn("T_Buffer: Copy", generated)

    def test_affine_option_unwrap_and_tuple_destructuring_move(self):
        source = r"""
pub fn unwrap_owned<T>(x: Option<T>) -> T { x.unwrap() }
pub fn swap_owned<T>(x: (T, T)) -> (T, T) { let (a, b) = x; (b, a) }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, source, verify=False)
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["unwrap_owned"]["todo"])
            self.assertIsNone(functions["swap_owned"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("match move x", generated)
            self.assertIn("let (a, b)", generated)
            (port / "direct_affine_moves.blood").write_text(
                'namespace baport\n\n'
                'test "affine owned moves" {\n'
                "    let x = unwrap_owned<Vec<u8>>(Option<Vec<u8>>.Some([1, 2]))\n"
                "    assert x.len() == 2 && x[1] == 2\n"
                "    let y = swap_owned<Vec<u8>>(([1], [2, 3]))\n"
                "    assert y.0.len() == 2 && y.0[0] == 2\n"
                "    assert y.1.len() == 1 && y.1[0] == 1\n"
                "}\n"
            )
            blood = subprocess.run(
                ["blood", "test", "affine owned moves"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr)

    def test_generic_iterator_projections_and_nested_witness_bounds(self):
        source = r"""
pub struct M<I> { pub iter: I }
impl<I: Iterator> Iterator for M<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
    fn size_hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64 }
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 { None } else {
            self.left -= 1;
            self.value += 1;
            Some(self.value)
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.left, Some(self.left)) }
}

pub struct Pair<I, J> { pub i: I, pub j: J, pub use_j: bool }
pub fn pair_next<I: Iterator, J: Iterator<Item = I::Item>>(mut p: Pair<I, J>) -> Option<I::Item> {
    let out = if p.use_j { p.j.next() } else { p.i.next() };
    if out.is_some() { p.use_j = !p.use_j; }
    out
}


pub struct Is<I, J> { pub i: I, pub j: J }
pub fn is<I: Iterator, J: Iterator<Item = I::Item>>(i: I, j: J) -> Is<I, J> { Is { i, j } }
pub trait IntoIt: Iterator {
    fn go<J>(self, other: J) -> Is<Self, J::IntoIter>
    where J: IntoIterator<Item = Self::Item>, Self: Sized {
        is(self, other.into_iter())
    }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, source, verify=False)
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["M_I__next", "M_I__size_hint", "pair_next", "go"]:
                self.assertIsNone(functions[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            pair_signature = next(
                line for line in generated.splitlines()
                if line.startswith("pub fn pair_next<")
            )
            self.assertIn("I: BaTrait_std_iter_Iterator<I_Item>", pair_signature)
            self.assertIn("J: BaTrait_std_iter_Iterator<I_Item>", pair_signature)
            go_signature = next(
                line for line in generated.splitlines() if line.startswith("pub fn go<")
            )
            self.assertIn(
                "J_IntoIter: BaTrait_std_iter_Iterator<J_Item>", go_signature
            )
            self.assertIn("impl BaTrait_std_iter_Iterator<u64> for Counter {", generated)
            (port / "iterator_witnesses.blood").write_text(
                'namespace baport\n\n'
                'struct Manual { inner: Counter }\n'
                'impl BaTrait_std_iter_Iterator<u64> for Manual {\n'
                '    fn next(mut arg0: Self) -> Option<u64> { Counter_next(mut arg0.inner) }\n'
                '    fn size_hint(arg0: Self) -> (u64, Option<u64>) { Counter_size_hint(arg0.inner) }\n'
                '}\n\n'
                'test "generic iterator witnesses" {\n'
                '    let m = M<Counter> { iter: Counter { left: 2, value: 10 } }\n'
                '    let x0 = M_I__next<u64, Counter>(mut m)\n'
                '    assert x0 == Option<u64>.Some(11u64)\n'
                '    assert m.iter.left == 1 && m.iter.value == 11\n'
                '    let x1 = M_I__next<u64, Counter>(mut m)\n'
                '    assert x1 == Option<u64>.Some(12u64)\n'
                '    assert M_I__size_hint<u64, Counter>(m) == (0u64, Option<u64>.Some(0u64))\n'
                '    let manual = M<Manual> { iter: Manual { inner: Counter { left: 1, value: 20 } } }\n'
                '    assert M_I__next<u64, Manual>(mut manual) == Option<u64>.Some(21u64)\n'
                '    assert M_I__size_hint<u64, Manual>(manual) == (0u64, Option<u64>.Some(0u64))\n'
                '}\n'
            )
            blood = subprocess.run(
                ["blood", "test", "generic iterator witnesses"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr)
