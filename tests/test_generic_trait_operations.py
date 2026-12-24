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
class GenericTraitOperations(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str = "fixture.rs"):
        path = root / name
        port = root / "port"
        path.write_text(source)
        result = subprocess.run(
            [*CLI, path, port, "--verify", "--edges", "--count", "200"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        check = subprocess.run(
            ["blood", "check"], cwd=port, capture_output=True, text=True
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_constants_static_methods_and_projection_operators(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub trait Sign: Copy {
    const ONE: Self;
    fn copysign(self, other: Self) -> Self;
    fn sign(self) -> Self { Self::ONE.copysign(self) }
}
impl Sign for f32 {
    const ONE: Self = 1.0;
    fn copysign(self, other: Self) -> Self { self.copysign(other) }
}

pub trait Fl: Copy {
    type Int: Copy
        + PartialEq
        + core::ops::Not<Output = Self::Int>
        + core::ops::BitAnd<Output = Self::Int>
        + core::ops::BitOr<Output = Self::Int>
        + core::ops::BitAndAssign
        + core::ops::BitOrAssign;
    const SIGN_MASK: Self::Int;
    fn to_bits(self) -> Self::Int;
    fn from_bits(x: Self::Int) -> Self;
}
impl Fl for f32 {
    type Int = u32;
    const SIGN_MASK: u32 = 0x8000_0000;
    fn to_bits(self) -> u32 { self.to_bits() }
    fn from_bits(x: u32) -> Self { f32::from_bits(x) }
}

pub fn abs_bits<F: Fl>(x: F) -> F {
    let abs_mask = !F::SIGN_MASK;
    F::from_bits(x.to_bits() & abs_mask)
}
pub fn copy_sign<F: Fl>(x: F, y: F) -> F {
    let mut ux = x.to_bits();
    let uy = y.to_bits();
    ux &= !F::SIGN_MASK;
    ux |= uy & F::SIGN_MASK;
    F::from_bits(ux)
}
pub fn same_bits<F: Fl>(x: F, y: F) -> bool { x.to_bits() == y.to_bits() }

pub fn use_sign(x: f32) -> f32 { x.sign() }
pub fn use_abs(x: f32) -> f32 { abs_bits(x) }
pub fn use_copy(x: f32, y: f32) -> f32 { copy_sign(x, y) }
pub fn use_same(x: f32, y: f32) -> i32 { if same_bits(x, y) { 1 } else { 0 } }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertCountEqual(
                report["verified_symbols"], ["use_sign", "use_abs", "use_copy", "use_same"]
            )

    def test_static_default_uses_result_type_parameter(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub fn pair<A: Copy + Default, B: Copy + Default>(x: A) -> (A, B) {
    (x, B::default())
}
pub fn use_pair() -> u64 {
    let p = pair::<u32, u64>(5);
    p.0 as u64 + p.1
}
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_pair"])

    def test_negative_trait_generic_and_nested_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub trait Narrow<F> {
    fn narrow(self) -> F;
}
pub trait Outer: Copy {
    type Int: Copy;
    fn bits(self) -> Self::Int;
}
pub fn nested<F: Outer>(x: F) -> Option<F::Int> { Some(x.bits()) }
pub fn generic_conversion<T: Narrow<u32>>(x: T) -> u32 { x.narrow() }
pub fn dummy(n: i32) -> i32 { n }
""",
            )
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos.get("nested"))
            self.assertIn(todos.get("generic_conversion"), {"unresolved trait argument", "call to Narrow::narrow"})

    def test_mutable_parameters_and_compound_trait_assignment(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::MulAssign;
pub trait Unit: Copy { fn unit() -> Self; }
impl Unit for u32 { fn unit() -> Self { 3 } }
fn scale<T: Unit + MulAssign>(mut x: T, mut n: i32) -> T {
    x *= T::unit();
    n -= 1;
    if n == 0 { x } else { T::unit() }
}
pub fn use_scale() -> u32 { scale(5u32, 1) + scale(7u32, 2) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_scale"])

    def test_later_argument_cannot_change_a_copied_aggregate(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::Sub;
#[derive(Clone, Copy)]
pub struct P { pub a: i32, pub b: i32 }
fn mix(p: P, b: i32) -> i32 { p.a.wrapping_mul(5).wrapping_sub(p.b ^ b) }
fn keep(a: i32, b: i32) -> i32 { a.wrapping_mul(7).wrapping_sub(b) }
pub fn changed(a: i32, b: i32) -> i32 { let mut p = P { a, b }; mix(p, { p.a = 3; p.a }) }
pub fn generic<T: Sub<Output = T> + Copy>(a: T, b: T) -> T { let mut x = a; x - { x = b; x } }
pub fn scalar(a: i32, b: i32) -> i32 { let mut x = a; keep(x, { x = b; x }) }
pub fn after(a: i32, b: i32) -> i32 { let mut p = P { a, b }; let r = mix(p, b / 3); p.a = 3; r ^ p.a }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            reason = "argument changed by a later argument"
            self.assertEqual(todos, {"changed": reason, "generic": reason})
            self.assertCountEqual(report["verified_symbols"], ["scalar", "after"])

    def test_projected_operator_with_several_operands(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::Add;
#[derive(Clone, Copy)]
pub struct P { pub a: i32 }
impl Add<i32> for P { type Output = P; fn add(self, o: i32) -> P { P { a: self.a.wrapping_sub(o) } } }
impl Add<P> for P { type Output = P; fn add(self, o: P) -> P { P { a: self.a.wrapping_add(o.a) } } }
pub trait Source {
    type Out: Add<Self::Out, Output = Self::Out> + Add<i32, Output = Self::Out> + Copy;
    fn get(&self) -> Self::Out;
}
#[derive(Clone, Copy)]
pub struct S { pub v: i32 }
impl Source for S { type Out = P; fn get(&self) -> P { P { a: self.v } } }
pub fn twice<T: Source>(t: T) -> T::Out { (t.get() + t.get()) + 5 }
pub fn use_twice(a: i32) -> i32 { twice(S { v: a }).a }
""",
            )
            self.assertEqual([i["name"] for i in report["functions"] if i["todo"]], [])
            self.assertEqual(report["verified_symbols"], ["use_twice"])
