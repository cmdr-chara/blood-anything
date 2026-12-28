"""Trait bounds on reified associated-type implementors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, TOOLCHAIN, installed


SOURCE = r'''
pub trait Pix { type Sub: Copy; }
pub fn conv<P: Pix, K: Copy>(x: P::Sub) -> K where P::Sub: Into<K> {
    x.into()
}
pub struct Luma;
impl Pix for Luma { type Sub = u8; }
pub fn caller(x: u8) -> u32 { conv::<Luma, u32>(x) }
pub fn ident<P: Pix>(x: P::Sub) -> P::Sub { x }
pub trait Convert<A, B> { fn convert(self) -> A; }
pub fn conv2<P: Pix, K: Copy>(x: P::Sub) -> K where P::Sub: Convert<K, u8> {
    x.convert()
}
#[derive(Copy, Clone)]
pub struct Sub(pub u8);
pub struct Multi;
impl Pix for Multi { type Sub = Sub; }
impl Convert<u32, u8> for Sub {
    fn convert(self) -> u32 { self.0 as u32 * 2 }
}
pub fn caller2(x: Sub) -> u32 { conv2::<Multi, u32>(x) }
'''

NEGATIVE = r'''
pub trait Pix { type Sub: Copy; }
pub trait ConvertAssoc<T> { type Out; fn convert(self) -> Self::Out; }
pub fn conv<P: Pix, K: Copy>(x: P::Sub) -> K
where
    P::Sub: ConvertAssoc<K, Out = K>,
{
    x.convert()
}
'''

ACCUMULATE_SOURCE = '''fn accumulate<P, K>(acc: &mut [K], pixel: &P, weight: K)
where
    P: Pixel,
    P::Subpixel: Into<K>,
    K: Num + Copy,
{
    acc.iter_mut().zip(pixel.channels()).for_each(|(a, &c)| {
        *a = *a + c.into() * weight;
    });
}'''

PIXEL_WITNESS = '''
impl BaTrait_std_clone_Clone for Ext_image__Luma<u8> {
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 1
        Ext_image__Luma<u8> { field0: [data[0]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0], move b.field0[0])] }
    }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
}
impl BaTrait_std_convert_Into<u32> for u8 {
    fn into_T(move x: u8) -> u32 { x.to_u32() }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ProjectedIntoBound(unittest.TestCase):
    def translate(self, root, source):
        fixture = root / "fixture.rs"
        fixture.write_text(source)
        port = root / "port"
        subprocess.run([*CLI, fixture, port], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_direct_generic_specialization_and_caller_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, SOURCE)
            self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn main() { println!("{}|{}", caller(9), caller2(Sub(9))); }
''')
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
                check=True,
            )
            expected, expected2 = subprocess.check_output([root / "oracle"], text=True).strip().split("|")
            with (port / "port.blood").open("a") as output:
                output.write('''
impl BaTrait_std_convert_Into<u32> for u8 {
    fn into_T(move x: u8) -> u32 { x.to_u32() }
}
impl BaTrait_std_marker_Copy for Sub {
fn copy_value(value: Self) -> Self { value }
}
impl BaTrait_Convert<u32, u8> for Sub {
    fn convert_A_B(move x: Sub) -> u32 { x.field0.to_u32() * 2u32 }
}
''')
            (port / "projected_test.blood").write_text(f'''namespace baport
test "projection implementor conversion" {{
    assert conv<u8,Luma,u32>(9u8) == {expected}u32
    assert conv__Luma_u32(9u8) == {expected}u32
    assert caller(9u8) == {expected}u32
    assert ident<u8,Luma>(7u8) == 7u8
    assert conv2<Sub,Multi,u32>(Sub {{ field0: 9u8 }}) == {expected2}u32
    assert conv2__Multi_u32(Sub {{ field0: 9u8 }}) == {expected2}u32
    assert caller2(Sub {{ field0: 9u8 }}) == {expected2}u32
}}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "projected_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_associated_output_trait_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["conv"]["todo"], "generic trait operation")

    def test_imageproc_accumulate_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        filter_source = (checkout / "src/filter/mod.rs").read_text()
        self.assertIn(ACCUMULATE_SOURCE, filter_source)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["accumulate"]["todo"])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-accumulate-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
num-traits = "0.2"
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::image::{Luma, Pixel};
use num_traits::Num;

''' + ACCUMULATE_SOURCE + r'''
fn main() {
    let mut acc = [1u32, 7];
    accumulate::<Luma<u8>, u32>(&mut acc, &Luma([3]), 5);
    println!("namespace baport");
    println!("test \"projected accumulate\" {{");
    println!("    let acc: Vec<u32> = [1u32, 7u32]");
    println!("    accumulate<u8, Ext_image__Luma<u8>, u32>(mut acc, Ext_image__Luma<u8> {{ field0: [3u8] }}, 5u32)");
    println!("    assert acc[0] == {}u32", acc[0]);
    println!("    assert acc[1] == {}u32", acc[1]);
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "accumulate_test.blood").write_text(oracle.stdout)
            with (port / "port.blood").open("a") as output:
                output.write(PIXEL_WITNESS)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "accumulate_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
