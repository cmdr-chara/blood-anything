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


    def test_concrete_repeated_trait_and_wide_default_method(self):
        source = """
pub trait Two<S> { fn two(self, s: S) -> u32; }
impl Two<u8> for u32 { fn two(self, s: u8) -> u32 { self.wrapping_add(s as u32) } }
impl Two<u16> for u32 { fn two(self, s: u16) -> u32 { self.wrapping_mul(s as u32) } }
pub fn both<S: Copy, T: Copy + Two<S> + Two<u16>>(x: T, s: S) -> u32 {
    x.two(s).wrapping_add(x.two(5u16))
}
pub fn concrete(x: u32, s: u8) -> u32 { both(x, s) }

pub trait Pair: Copy {
    fn low(self) -> u64;
    fn high(self) -> u64;
    fn words(self) -> (u64, u64) { (self.low(), self.high()) }
}
impl Pair for u128 {
    fn low(self) -> u64 { self as u64 }
    fn high(self) -> u64 { (self >> 64) as u64 }
}
impl Pair for i128 {
    fn low(self) -> u64 { self as u64 }
    fn high(self) -> u64 { !(self >> 64) as u64 }
}
impl Pair for u64 {
    fn low(self) -> u64 { self }
    fn high(self) -> u64 { 0 }
}
pub fn unsigned(a: u64, b: u64) -> u64 {
    let (lo, hi) = ((a as u128) * (b as u128)).words();
    lo ^ hi
}
pub fn signed(a: i64) -> u64 {
    let (lo, hi) = (a as i128).words();
    lo ^ hi
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            report = self.translate(root, source)
            self.assertCountEqual(report["verified_symbols"], ["concrete", "unsigned", "signed"])
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertEqual(todos["both"], "two instances of one parameterized trait")
            port = root / "port"
            (port / "generic_test.blood").write_text("""
namespace baport

test "concrete witnesses and generic default" {
    assert both__u8_u32(4, 3) == 27
    let pair = words<u64>(move 42u64)
    assert pair.0 == 42
    assert pair.1 == 0
    assert words__u128((1, 2)).1 == 2
    assert words__i128((1, 2)).1 == 18446744073709551613u64
}
""")
            run = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_view_method_name_and_stored_concrete_result(self):
        source = """
            pub struct Grid { data: Vec<u32> }
            impl Grid { fn view(&mut self) -> &mut [u32] { &mut self.data[1..] } }
            pub fn write(x: u32) -> u32 {
                let mut g = Grid { data: vec![1, 2, 3] };
                g.view()[1] = x;
                g.data[2]
            }
            fn make(x: u32) -> Result<Option<u32>, u32> { if x == 0 { Err(1) } else { Ok(Some(x)) } }
            fn first<T: Clone, E>(r: Result<Option<T>, E>, d: T) -> Result<T, E> { Ok(r?.unwrap_or(d)) }
            pub fn stored(x: u32) -> u32 { let r: Result<Option<u32>, u32> = make(x); match first(r, 8) { Ok(v) => v, Err(e) => e } }
        """
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            result = self.translate(root, source)
            functions = {f["name"]: f["todo"] for f in result["functions"]}
            self.assertIn("Grid_view", functions)
            self.assertIsNone(functions["write"])
            self.assertIsNone(functions["stored"])

    def test_impl_finds_associated_type_of_a_supertrait(self):
        source = """
            pub trait MinInt: Copy { type Unsigned; }
            pub trait Int: MinInt { fn distance(self, other: Self) -> Self::Unsigned; }
            impl MinInt for i32 { type Unsigned = u32; }
            impl Int for i32 { fn distance(self, other: i32) -> u32 { self.wrapping_sub(other) as u32 } }
            impl MinInt for u8 { type Unsigned = u8; }
            impl Int for u8 { fn distance(self, other: u8) -> u8 { self.wrapping_sub(other) } }
            pub fn gap<I: Int>(a: I, b: I) -> I::Unsigned { a.distance(b) }
            pub fn wide(a: i32, b: i32) -> u32 { gap(a, b) }
            pub fn narrow(a: u8, b: u8) -> u8 { gap(a, b) }
        """
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, source)
            # --verify keeps only the verified functions, so translate again.
            subprocess.run(
                [*CLI, root / "fixture.rs", root / "full"], check=True, capture_output=True
            )
            port = (root / "full/port.blood").read_text()
            self.assertRegex(port, r"impl \w+Int<u32> for i32 ")
            self.assertRegex(port, r"impl \w+Int<u8> for u8 ")
            test = root / "full/generic_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"generic gap\" {\n"
                "    assert gap<u32, i32>(-1, 1) == 4294967294u32\n"
                "    assert gap<u8, u8>(1, 3) == 254u8\n}\n"
            )
            run = subprocess.run(
                ["blood", "test"], cwd=root / "full", capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_unimplemented_literal_diverges_at_runtime(self):
        source = r"""
fn always_unimplemented() -> u32 { unimplemented!("intentionally not implemented") }
pub fn use_valid(x: u32) -> u32 { if x == 123456789 { always_unimplemented() } else { x } }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            report = self.translate(root, source)
            self.assertEqual(report["verified_symbols"], ["use_valid"])
            (root / "port" / "divergence.blood").write_text(
                'namespace baport\n\ntest "unimplemented divergence" {\n'
                "    let x = always_unimplemented()\n"
                "    assert x == x\n"
                "}\n"
            )
            blood = subprocess.run(
                ["blood", "test", "unimplemented divergence", "--engine", "native"],
                cwd=root / "port",
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(blood.returncode, 0)
            self.assertIn("assertion_failed", blood.stdout + blood.stderr)
            runner = root / "runner.rs"
            runner.write_text(
                'fn main() { let _ = always_unimplemented(); }\n'
                'fn always_unimplemented() -> u32 { unimplemented!("intentionally not implemented") }\n'
            )
            binary = root / "runner"
            compile_result = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", runner, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertNotEqual(rust.returncode, 0)
            self.assertIn("intentionally not implemented", rust.stderr)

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

    def test_trait_generic_and_projection(self):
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
            self.assertIsNone(todos.get("generic_conversion"))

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



    def test_method_level_output_projection_is_not_a_trait_operation(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub trait Visitor {
    type Value;
    fn visit(self) -> Self::Value;
}
pub trait Deserializer {
    fn deserialize_any<V: Visitor>(self, visitor: V) -> V::Value;
    fn deserialize_bool<V: Visitor>(self, visitor: V) -> V::Value;
}
#[derive(Copy, Clone)]
pub struct Number;
impl Deserializer for Number {
    fn deserialize_any<V: Visitor>(self, visitor: V) -> V::Value { visitor.visit() }
    fn deserialize_bool<V: Visitor>(self, visitor: V) -> V::Value {
        self.deserialize_any(visitor)
    }
}
#[derive(Copy, Clone)]
struct Flag;
impl Visitor for Flag {
    type Value = u64;
    fn visit(self) -> u64 { 1 }
}
pub fn use_bool() -> u64 { Number.deserialize_bool(Flag) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_bool"])

    def test_static_from_and_shift_operand_names(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::{BitXor, Shl};
pub trait Shift: Copy
    + BitXor<Output = Self>
    + Shl<u32, Output = Self>
    + Shl<i32, Output = Self>
    + From<u8>
{
}
impl Shift for u32 {}
pub fn shifts<I: Shift>(x: I) -> I {
    (I::from(3u8) << 1u32) ^ (x << 1i32)
}
pub fn use_shifts(x: u32) -> u32 { shifts(x) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_shifts"])

    def test_static_cast_through_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub trait CastInto<T: Copy>: Copy {
    fn cast(self) -> T;
}
pub trait CastFrom<T: Copy>: Copy {
    fn cast_from(value: T) -> Self;
}
impl CastInto<u32> for u32 {
    fn cast(self) -> u32 { self }
}
impl<T: Copy, U: CastInto<T> + Copy> CastFrom<U> for T {
    fn cast_from(value: U) -> Self { value.cast() }
}
pub trait Fl: Copy {
    type Int: Copy + CastInto<u32> + core::ops::Shr<u32, Output = Self::Int>;
    const SIG_BITS: u32;
    const EXP_SAT: u32;
    fn bits(self) -> Self::Int;
}
impl Fl for f32 {
    type Int = u32;
    const SIG_BITS: u32 = 23;
    const EXP_SAT: u32 = 255;
    fn bits(self) -> u32 { self.to_bits() }
}
pub fn exponent<F: Fl>(x: F) -> u32 {
    u32::cast_from(x.bits() >> F::SIG_BITS) & F::EXP_SAT
}
pub fn use_exponent(x: f32) -> u32 { exponent(x) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_exponent"])

    def test_copy_closure_arguments_and_formatted_panic_shapes(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::{Add, Div, Sub};
pub trait Scale: Copy + Add<Output = Self> + Sub<Output = Self> + Div<Output = Self> {
    const BITS: u32;
    const ONE: Self;
    const EPSILON: Self;
}
impl Scale for f32 {
    const BITS: u32 = 32;
    const ONE: Self = 1.0;
    const EPSILON: Self = f32::EPSILON;
}
fn close_round<F: Scale>(x: F) -> F {
    let toint = F::ONE / F::EPSILON;
    let force = |x| if F::BITS == 32 { x } else { x };
    force(force(x) + toint) - toint
}
pub struct ParseError(&'static str);
fn parse_positive(x: u32) -> Result<f32, ParseError> {
    if x == 0 { Err(ParseError("not positive")) } else { Ok(x as f32) }
}
fn parse_or_panic(x: u32) -> f32 {
    match parse_positive(x) {
        Ok(value) => value,
        Err(ParseError(message)) => panic!("{}", message),
    }
}
fn unimplemented_shape() -> u32 { unimplemented!("only used in unreachable cases") }
fn valid_or_unreachable(x: u32) -> u32 {
    if x == 123456789 { unimplemented_shape() } else { x }
}
pub fn use_valid(x: u32) -> u32 { valid_or_unreachable(x) ^ parse_or_panic(if x == 0 { 1 } else { x }) as u32 }
pub fn use_round(x: f32) -> f32 { close_round(x) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertCountEqual(report["verified_symbols"], ["use_valid", "use_round"])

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

    def test_primitive_shift_checks_the_original_count(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            self.translate(
                root,
                r"""
use std::ops::{Mul, Shl};
pub fn shift<T: Shl<i32, Output = T> + Copy>(a: T, b: i32) -> T { a << b }
pub fn scale<T: Mul<f32, Output = T> + Copy>(a: T) -> T { a * 2.5 }
pub fn use_shift(a: i32) -> i32 { shift(a, 3) }
pub fn use_scale(a: f32) -> f32 { scale(a) }
""",
            )
            port = root / "port"
            for expression, passes in [
                ("shift(3u8, 7i32)", True),
                ("shift(3u8, 256i32)", False),
                ("shift(3u8, -1i32)", False),
                ("shift(3i8, 256i32)", False),
            ]:
                kind = "u8" if "u8" in expression else "i8"
                (port / "shift_test.blood").write_text(
                    f'namespace baport\ntest "case" {{ let v: {kind} = {expression}\n assert v == v }}\n'
                )
                run = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
                self.assertIn("passed=1" if passes else "failed=1", run.stdout + run.stderr)

    def test_fixed_and_open_associated_types_share_one_operation(self):
        source = r"""
pub trait Fl: Copy { type Int: Copy + From<u8> + std::ops::Add<Output = Self::Int> + PartialOrd; fn bits(self) -> Self::Int; fn of(i: Self::Int) -> Self; } impl Fl for f32 { type Int = u32; fn bits(self) -> u32 { self.to_bits() } fn of(i: u32) -> f32 { f32::from_bits(i) } } impl Fl for f64 { type Int = u64; fn bits(self) -> u64 { self.to_bits() } fn of(i: u64) -> f64 { f64::from_bits(i) } }
pub fn nx<F: Fl>(x: F) -> F { if x.bits() < F::Int::from(9u8) { F::of(x.bits() + F::Int::from(1u8)) } else { x } } pub fn mix<A: Fl, B: Fl<Int = u64>>(a: A, b: B) -> u64 { if a.bits() < A::Int::from(3u8) { b.bits() } else { b.bits() + B::Int::from(2u8) } }
pub fn go(a: i32, b: i32) -> i32 { nx(a as f32).to_bits() as i32 ^ nx((b & 1) as f64) as i32 ^ mix(a as f32, b as f64) as i32 }
"""
        ports = set()
        for _ in range(4):
            with tempfile.TemporaryDirectory() as temporary:
                report = self.translate(Path(temporary), source)
                self.assertEqual([i["name"] for i in report["functions"] if i["todo"]], [])
                ports.add((Path(temporary) / "port/module.blood").read_text())
        self.assertEqual(len(ports), 1)

    def test_projection_operations_accept_nested_projection_types(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
use std::ops::{Add, Div, Mul};
pub trait NumCast32: Copy { fn cast32(n: u32) -> Option<Self>; }
pub trait Enlargeable: Copy {
    type Larger: Copy
        + NumCast32
        + Add<Output = Self::Larger>
        + Mul<Output = Self::Larger>
        + Div<Output = Self::Larger>;
    fn to_larger(self) -> Self::Larger;
    fn clamp_from(n: Self::Larger) -> Self;
}
impl NumCast32 for u32 { fn cast32(n: u32) -> Option<Self> { Some(n) } }
impl Enlargeable for u16 {
    type Larger = u32;
    fn to_larger(self) -> u32 { self as u32 }
    fn clamp_from(n: u32) -> u16 { if n > u16::MAX as u32 { u16::MAX } else { n as u16 } }
}
pub fn weighted<T: Enlargeable>(a: T, b: T) -> T {
    let l = T::Larger::cast32(2).unwrap() * a.to_larger()
        + T::Larger::cast32(3).unwrap() * b.to_larger();
    T::clamp_from(l / T::Larger::cast32(5).unwrap())
}
pub fn use_weighted(a: u16, b: u16) -> u16 { weighted(a, b) }
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_weighted"])

    def test_structural_tuple_array_and_option_float_equality(self):
        with tempfile.TemporaryDirectory() as temporary:
            report = self.translate(
                Path(temporary),
                r"""
pub fn nested_eq(a: (i32, [u8; 2]), b: (i32, [u8; 2])) -> bool { a == b }
pub fn nested_ne(a: (i32, [u8; 2]), b: (i32, [u8; 2])) -> bool { a != b }
fn float_tuple_nan() -> bool { (f32::NAN, [1u8; 1]) == (f32::NAN, [1u8; 1]) }
fn float_tuple_eq() -> bool { (1.5f32, [1u8; 1]) == (1.5f32, [1u8; 1]) }
fn option_float_nan() -> bool { Some(f32::NAN) == Some(f32::NAN) }
fn option_float_zero() -> bool { Some(-0.0f32) == Some(0.0f32) }
fn option_str_eq() -> bool { Some("é") == Some("é") }
pub fn use_nested(a: i32, b: i32) -> u32 {
    (nested_eq((a, [1, 2]), (b, [1, 2])) as u32)
        | ((nested_ne((a, [1, 2]), (b, [1, 2])) as u32) << 1)
        | ((float_tuple_nan() as u32) << 2)
        | ((float_tuple_eq() as u32) << 3)
        | ((option_float_nan() as u32) << 4)
        | ((option_float_zero() as u32) << 5)
        | ((option_str_eq() as u32) << 6)
}
""",
            )
            todos = {
                item["name"]: item["todo"] for item in report["functions"] if item["todo"]
            }
            self.assertEqual(todos, {})
            self.assertEqual(report["verified_symbols"], ["use_nested"])
