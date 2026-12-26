import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub trait Primitive: Copy { const DEFAULT_MAX_VALUE: Self; }
impl Primitive for u8 { const DEFAULT_MAX_VALUE: Self = 230; }
impl Primitive for u16 { const DEFAULT_MAX_VALUE: Self = 60001; }
impl Primitive for f32 { const DEFAULT_MAX_VALUE: Self = 1.0; }

pub trait Pixel: Copy { type Subpixel: Primitive; }
impl Pixel for i8 { type Subpixel = u8; }
impl Pixel for i16 { type Subpixel = u16; }
impl Pixel for i32 { type Subpixel = f32; }

pub trait View: Copy { type Pixel: Pixel; }
impl View for u8 { type Pixel = i8; }
impl View for u16 { type Pixel = i16; }
impl View for u32 { type Pixel = i32; }

pub fn limit<I: View>(_i: I) -> <I::Pixel as Pixel>::Subpixel {
    <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE
}

pub fn forward<J: View>(x: J) -> <J::Pixel as Pixel>::Subpixel { limit(x) }
pub fn pair<I: View, J: View>(left: I, right: J) ->
    (<I::Pixel as Pixel>::Subpixel, <J::Pixel as Pixel>::Subpixel) {
    (limit(left), forward(right))
}
pub fn first(x: u8) -> u8 { limit(x) }
pub fn second(x: u16) -> u16 { forward(x) }
pub fn third(x: u32) -> f32 { limit(x) }
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! run {
        ($view:ty, $pixel:ty, $out:ty, $caller:ident) => {{
            let view = stringify!($view);
            let out = stringify!($out);
            let args = format!("{}, {view}, {out}", stringify!($pixel));
            for value in [0, 1, <$view>::MAX] {
                let x = format!("{value}{view}");
                println!("test \"nested constant {x}\" {{");
                println!("    assert limit<{args}>(move {x}) == {:?}{out}", limit(value));
                println!("    assert forward<{args}>(move {x}) == {:?}{out}", forward(value));
                println!("    assert limit__{view}({x}) == {:?}{out}", limit(value));
                println!("    assert {}({x}) == {:?}{out}", stringify!($caller), $caller(value));
                println!("}}");
            }
        }}
    }
    run!(u8, i8, u8, first);
    run!(u16, i16, u16, second);
    run!(u32, i32, f32, third);
    let (a, b) = pair(5u16, 7u8);
    println!("test \"independent nested projections\" {{");
    println!("    let both = pair<i16, u16, i8, u8, u16, u8>(move 5u16, move 7u8)");
    println!("    assert both.0 == {a}u16");
    println!("    assert both.1 == {b}u8");
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NestedConstants(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_nested_constant_and_forwarded_witnesses(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=10 failed=0 skipped=0 refused=0", result)

    def test_unrepresentable_nested_constants(self):
        report = self.translate(SOURCE.split("pub fn limit")[0] + r"""
pub trait OtherPixel { type Subpixel: Primitive; }
pub fn ambiguous<I: View>(_v: I) where I::Pixel: OtherPixel {
    let _a = <I::Pixel as Pixel>::Subpixel::DEFAULT_MAX_VALUE;
    let _b = <I::Pixel as OtherPixel>::Subpixel::DEFAULT_MAX_VALUE;
}
pub trait Format<T>: Copy { const LIMIT: Self; }
pub fn extra_argument<I: View>(_v: I) where <I::Pixel as Pixel>::Subpixel: Format<u8> {
    let _a = <<I::Pixel as Pixel>::Subpixel as Format<u8>>::LIMIT;
}
pub trait Value: Sized { const LIMIT: Self; }
pub trait Channel { type Item: Value; }
pub trait Source { type Channel: Channel; }
pub fn non_copy<I: Source>() -> <I::Channel as Channel>::Item {
    <I::Channel as Channel>::Item::LIMIT
}
""")
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertEqual(blocked, {"ambiguous", "extra_argument", "non_copy"})
