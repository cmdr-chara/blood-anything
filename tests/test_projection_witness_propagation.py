"""Witness propagation through equality-constrained projection callers."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed


APP_RS = r'''
use imageproc::image::{ImageBuffer, Luma, Pixel};

pub fn map_any<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, mut f: F)
where
    P: Pixel,
    F: FnMut(P) -> P,
{
    image.pixels_mut().for_each(|pixel| *pixel = f(*pixel));
}
pub fn map_u8<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel<Subpixel = u8>,
    F: FnMut(P) -> P,
{
    map_any(image, f);
}
pub fn map_outer<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel<Subpixel = u8>,
    F: FnMut(P) -> P,
{
    map_u8(image, f);
}
pub fn identity_luma(image: ImageBuffer<Luma<u8>, Vec<u8>>) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    image
}
pub fn map_neutral<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel,
    F: FnMut(P) -> P,
{
    map_any(image, f);
}
'''

ORACLE_RS = r'''
use imageproc::image::{ImageBuffer, Luma};

fn print_case(case: usize, data: &[u8]) {
    let text = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    macro_rules! print_one {
        ($suffix:literal, $function:ident, $generic:literal) => {{
            let mut image: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, data.to_vec()).unwrap();
            let mut count = 0u8;
            app::$function(&mut image, |pixel| {
                count = count.wrapping_add(1);
                Luma([pixel[0].wrapping_add(count).wrapping_add(3)])
            });
            println!("    let {}{} = Ext_imageproc__image__ImageBuffer<Ext_imageproc__image__Luma<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_imageproc__image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{text}] }}", $suffix, case);
            println!("    let count{}{}: u8 = 0u8", $suffix, case);
            println!("    map_{}<{}>(mut {}{}, {{ (p: Ext_imageproc__image__Luma<u8>) -> Ext_imageproc__image__Luma<u8> => {{", $suffix, $generic, $suffix, case);
            println!("        count{}{} = count{}{}.wrapping_add(1u8)", $suffix, case, $suffix, case);
            println!("        Ext_imageproc__image__Luma<u8> {{ field0: [(p.field0[0].wrapping_add(count{}{})).wrapping_add(3u8)] }}", $suffix, case);
            println!("    }}}})");
            println!("    assert count{}{} == {}u8", $suffix, case, count);
            println!("    assert {}{}.data.len() == {}u64", $suffix, case, image.as_raw().len());
            for (index, value) in image.as_raw().iter().enumerate() {
                println!("    assert {}{}.data[{}] == {}u8", $suffix, case, index, value);
            }
        }};
    }
    print_one!("any", map_any, "u8, Ext_imageproc__image__Luma<u8>");
    print_one!("u8", map_u8, "Ext_imageproc__image__Luma<u8>");
    print_one!("outer", map_outer, "Ext_imageproc__image__Luma<u8>");
    print_one!("neutral", map_neutral, "u8, Ext_imageproc__image__Luma<u8>");
}
fn main() {
    println!("namespace baport");
    println!("test \"projection witness propagation\" {{");
    print_case(0, &[1, 2, 250, 255]);
    println!("}}");
}
'''

WITNESSES = r'''
impl BaTrait_imageproc_image_Pixel<u8> for Ext_imageproc__image__Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
}
impl BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<u8> for Ext_imageproc__image__Luma<u8> {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {
        assert end <= data.len()
        assert end == start + 1u64
    }
    fn get(data: [u8], start: u64, end: u64) -> Self {
        Ext_imageproc__image__Luma<u8> { field0: [data[start]] }
    }
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {
        data[start] = value.field0[0]
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ProjectionWitnessPropagation(unittest.TestCase):
    def test_equality_and_neutral_projection_callers(self):
        checkout = IMAGEPROC.resolve()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (app / "src/lib.rs").write_text(APP_RS)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["map_any", "map_u8", "map_outer", "map_neutral", "identity_luma"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            generated = (port / "port.blood").read_text()
            for name in ["map_u8", "map_outer"]:
                signature = next(line for line in generated.splitlines() if line.startswith(f"pub fn {name}<"))
                self.assertIn("BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<u8>", signature)
                self.assertNotIn("P_Subpixel", signature)
            for name in ["map_any", "map_neutral"]:
                signature = next(line for line in generated.splitlines() if line.startswith(f"pub fn {name}<"))
                self.assertIn("P_Subpixel: Copy + std.Storable", signature)
                self.assertIn("BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<P_Subpixel>", signature)

            (app / "src/main.rs").write_text(ORACLE_RS)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(generated + WITNESSES)
            (port / "projection_propagation_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "projection_propagation_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
