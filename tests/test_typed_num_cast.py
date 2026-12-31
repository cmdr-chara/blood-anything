import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


CHANNELS = """
use num_traits::NumCast;

pub trait Primitive: Copy + NumCast { const DEFAULT_MAX_VALUE: Self; }
impl Primitive for u8 { const DEFAULT_MAX_VALUE: Self = 255; }
impl Primitive for u32 { const DEFAULT_MAX_VALUE: Self = u32::MAX; }
impl Primitive for f32 { const DEFAULT_MAX_VALUE: Self = 1.0; }
pub trait Pixel: Copy { type Subpixel: Primitive; }
pub trait View: Copy { type Pixel: Pixel; }
impl Pixel for i8 { type Subpixel = u8; }
impl Pixel for i16 { type Subpixel = u32; }
impl Pixel for i32 { type Subpixel = f32; }
impl View for u8 { type Pixel = i8; }
impl View for u16 { type Pixel = i16; }
impl View for u32 { type Pixel = i32; }

pub fn contrast<I: View>(_image: I) -> f32 {
    let max = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    let max: f32 = NumCast::from(max).unwrap();
    max
}
pub fn brighten<I: View>(_image: I) -> Option<i32> {
    let max = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    NumCast::from(max)
}
"""

SOURCE = CHANNELS + """
pub fn read<I: View>(_image: I, b: <I::Pixel as Pixel>::Subpixel) -> Option<i32> {
    let _max = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    NumCast::from(b)
}
pub fn write_float<I: View>(_image: I, c: f32) -> Option<<I::Pixel as Pixel>::Subpixel> {
    let _max = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    NumCast::from(c)
}
pub fn write_int<I: View>(_image: I, c: i32) -> Option<<I::Pixel as Pixel>::Subpixel> {
    let _max = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    NumCast::from(c)
}
pub fn as_float<S: Primitive>(n: S) -> f32 { NumCast::from(n).unwrap() }
pub fn forward_float<T: Primitive>(n: T) -> f32 { as_float(n) }
pub fn forward<J: View>(x: J) -> f32 { contrast(x) }
pub fn first(x: u8) -> f32 { contrast(x) }
pub fn second(x: u16) -> Option<i32> { brighten(x) }
pub fn third(x: u32, b: f32) -> Option<i32> { read(x, b) }
pub fn fourth(x: u8, c: f32) -> Option<u8> { write_float(x, c) }
pub fn fifth(x: u8, c: i32) -> Option<u8> { write_int(x, c) }
pub fn signed(x: f64) -> Option<i32> { NumCast::from(x) }
pub fn unsigned(x: f64) -> Option<u64> { NumCast::from(x) }
pub fn narrow(x: f64) -> Option<f32> { NumCast::from(x) }
pub fn once(mut i: i32) -> (Option<u8>, i32) {
    let result = NumCast::from({ i += 1; i });
    (result, i)
}
pub fn literal() -> Option<i8> { NumCast::from(-128i32) }
"""

ORACLE = r"""
use channels::*;

fn check<T: std::fmt::Display>(call: &str, value: Option<T>, suffix: &str) {
    match value {
        Some(n) => println!("    assert match {call} {{ .Some(v) => v == {n}{suffix}, .None => false }}"),
        None => println!("    assert {call}.is_none()"),
    }
}

fn main() {
    println!("namespace baport");
    println!("{}", r#"impl BaTrait_num_traits_NumCast for u32 {
    fn baNumCastToF32(arg0: u32) -> Option<f32> { Option<f32>.Some(arg0.to_f32()) }
}"#);
    println!(r#"test "projected limits" {{"#);
    for call in ["contrast<i8, u8, u8>(move 0u8)",
                 "forward<i8, u8, u8>(move 0u8)", "contrast__u8(0u8)", "first(0u8)"] {
        println!("    assert {call}.to_bits() == {}", first(0).to_bits());
    }
    println!("    assert forward_float<u32>(move 33554435u32).to_bits() == {}", forward_float(33554435u32).to_bits());
    println!("    assert contrast<i16, u16, u32>(move 0u16).to_bits() == {}", contrast(0u16).to_bits());
    for call in ["brighten<i16, u16, u32>(move 0u16)", "brighten__u16(0u16)", "second(0u16)"] {
        check(call, second(0), "i32");
    }
    check("brighten<i32, u32, f32>(move 0u32)", brighten(0u32), "i32");
    println!("}}");

    for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX,
              -2147483649.0, -2147483648.75, -2147483648.0, -1.0, -0.5, -0.0,
              0.0, 1.25, 255.99, 256.0, 2147483647.99, 2147483648.0,
              18446744073709549568.0, 18446744073709551616.0] {
        println!(r#"test "float {}" {{"#, x.to_bits());
        let a = format!("f64.from_bits({})", x.to_bits());
        check(&format!("signed({a})"), signed(x), "i32");
        check(&format!("unsigned({a})"), unsigned(x), "u64");
        let n = narrow(x).unwrap();
        let predicate = if n.is_nan() { "v.is_nan()".into() }
                        else { format!("v.to_bits() == {}", n.to_bits()) };
        println!("    assert match narrow({a}) {{ .Some(v) => {predicate}, .None => false }}");
        let b = x as f32;
        let arg = format!("f32.from_bits({})", b.to_bits());
        check(&format!("read<i32, u32, f32>(move 0u32, move {arg})"), third(0,b), "i32");
        for name in ["read__u32", "third"] {
            check(&format!("{name}(0u32, {arg})"), third(0,b), "i32");
        }
        check(&format!("write_float<i8, u8, u8>(move 0u8, {arg})"), fourth(0,b), "u8");
        for name in ["write_float__u8", "fourth"] {
            check(&format!("{name}(0u8, {arg})"), fourth(0,b), "u8");
        }
        println!("}}");
    }

    for x in [i32::MIN, -2, -1, 0, 254, 255, 256, i32::MAX - 1] {
        println!(r#"test "signed {}" {{"#, x);
        check(&format!("write_int<i8, u8, u8>(move 0u8, {x}i32)"), fifth(0,x), "u8");
        for name in ["write_int__u8", "fifth"] {
            check(&format!("{name}(0u8, {x}i32)"), fifth(0,x), "u8");
        }
        let (result, counter) = once(x);
        println!("    let pair = once({x}i32)");
        check("pair.0", result, "u8");
        println!("    assert pair.1 == {counter}i32");
        check("literal()", literal(), "i8");
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NumCast(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        manifest = self.root / "Cargo.toml"
        manifest.write_text("""[package]
name = "channels"
version = "0.1.0"
edition = "2024"

[dependencies]
num-traits = "=0.2.19"
""")
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(source)
        subprocess.run([*CLI, manifest, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_channel_and_concrete_casts(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
        (self.root / "src/main.rs").write_text(ORACLE)
        oracle = subprocess.check_output(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                                         cwd=self.root)
        (self.port / "oracle_test.blood").write_bytes(oracle)
        result = subprocess.run(["blood", "test"], cwd=self.port, capture_output=True, text=True)
        self.assertIn("passed=27 failed=0 skipped=0 refused=0", result.stdout, result.stderr)

    def test_reflexive_cast_on_a_projected_copy_type(self):
        report = self.translate(r"""
use num_traits::NumCast;
pub trait Channel { type Acc: Copy + NumCast; }
pub fn repeat<C: Channel>(v: C::Acc) -> Option<C::Acc> { NumCast::from(v) }
pub fn forward_cast<C: Channel>(v: C::Acc) -> Option<C::Acc> { repeat::<C>(v) }
pub trait Owned { type Acc: NumCast; }
pub fn noncopy<C: Owned>(v: C::Acc) -> Option<C::Acc> { NumCast::from(v) }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["repeat"])
        self.assertIsNone(todos["forward_cast"])
        self.assertEqual(todos["noncopy"], "ambiguous projected operation argument")
        (self.root / "src/main.rs").write_text(r"""
include!("lib.rs");
#[derive(Clone, Copy)]
pub struct Special;
impl num_traits::ToPrimitive for Special {
    fn to_i64(&self) -> Option<i64> { None }
    fn to_u64(&self) -> Option<u64> { None }
}
impl num_traits::NumCast for Special {
    fn from<T: num_traits::ToPrimitive>(_: T) -> Option<Self> { None }
}
impl Channel for u8 { type Acc = u32; }
impl Channel for u16 { type Acc = Special; }
fn main() {
    println!("{} {}", repeat::<u8>(u32::MAX).unwrap(), forward_cast::<u16>(Special).is_none());
}
""")
        oracle = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=self.root, text=True,
        )
        self.assertEqual(oracle.strip(), "4294967295 true")
        (self.port / "repeat_test.blood").write_text("""namespace baport
@derive(Copy)
struct Special { marker: bool }
impl BaTrait_Channel<u32> for u8 {}
impl BaTrait_Channel<Special> for u16 {}
impl BaTrait_num_traits_NumCast for u32 {
    fn baNumCastSelf(v: Self) -> Option<Self> { .Some(v) }
}
impl BaTrait_num_traits_NumCast for Special {
    fn baNumCastSelf(v: Self) -> Option<Self> { .None }
}
test "a projected cast can fail even when both types match" {
    assert match repeat<u32, u8>(move 4294967295u32) { .Some(v) => v == 4294967295u32, .None => false }
    assert forward_cast<Special, u16>(move Special { marker: false }).is_none()
}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "repeat_test.blood"],
            cwd=self.port, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_custom_channel_cannot_use_primitive_casts(self):
        report = self.translate(CHANNELS + """
#[derive(Clone, Copy)]
pub struct Special;
impl num_traits::ToPrimitive for Special {
    fn to_i64(&self) -> Option<i64> { Some(-17) }
    fn to_u64(&self) -> Option<u64> { None }
}
impl NumCast for Special {
    fn from<T: num_traits::ToPrimitive>(_: T) -> Option<Self> { None }
}
impl Primitive for Special { const DEFAULT_MAX_VALUE: Self = Special; }
""")
        blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
        for name in ("contrast", "brighten"):
            self.assertEqual(blocked.get(name), "unsupported channel conversion")
