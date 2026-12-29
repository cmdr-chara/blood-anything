"""Direct Rust/Blood comparison for real imageproc stretch_contrast."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_compute_intensity import WITNESSES
from test_imageproc_projected_view import view_witness


RUST = r'''
use imageproc::contrast::{stretch_contrast, stretch_contrast_mut};
use imageproc::image::{ImageBuffer, Luma, Rgb, Rgba};

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn literal(ty: &str, width: u32, height: u32, data: &[u8]) -> String {
    format!(
        "Ext_image__ImageBuffer<Ext_image__{ty}<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(data)
    )
}
fn print_asserts(name: &str, data: &[u8]) {
    println!("    assert {name}.data.len() == {}u64", data.len());
    for (index, value) in data.iter().enumerate() {
        println!("    assert {name}.data[{index}] == {value}u8");
    }
}
fn luma_values(width: u32, height: u32) -> Vec<u8> {
    (0..width * height)
        .map(|index| ((index * 53 + width * 17 + height * 29 + 11) % 251) as u8)
        .collect()
}
fn rgb_values(width: u32, height: u32) -> Vec<u8> {
    (0..width * height * 3)
        .map(|index| ((index * 37 + width * 13 + height * 19 + 7) % 256) as u8)
        .collect()
}
fn print_luma(case: usize, width: u32, height: u32, input_min: u8, input_max: u8, output_min: u8, output_max: u8) {
    let data = luma_values(width, height);
    let mut mutable: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
    stretch_contrast_mut(&mut mutable, input_min, input_max, output_min, output_max);
    println!("    let luma_mut{case} = {}", literal("Luma", width, height, &data));
    println!("    stretch_contrast_mut<Ext_image__Luma<u8>>(mut luma_mut{case}, {input_min}u8, {input_max}u8, {output_min}u8, {output_max}u8)");
    print_asserts(&format!("luma_mut{case}"), mutable.as_raw());

    let source: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
    let output = stretch_contrast(&source, input_min, input_max, output_min, output_max);
    println!("    let luma_in{case} = {}", literal("Luma", width, height, &data));
    println!("    let luma_out{case} = stretch_contrast<Ext_image__Luma<u8>>(luma_in{case}, {input_min}u8, {input_max}u8, {output_min}u8, {output_max}u8)");
    print_asserts(&format!("luma_out{case}"), output.as_raw());
}
fn main() {
    println!("namespace baport");
    println!("test \"stretch contrast projection propagation\" {{");
    for (case, width, height, input_min, input_max, output_min, output_max) in [
        (0usize, 0u32, 0u32, 10u8, 200u8, 0u8, 255u8),
        (1, 1, 1, 10, 200, 0, 255),
        (2, 2, 3, 10, 200, 0, 255),
        (3, 4, 2, 30, 220, 20, 20),
        (4, 3, 2, 100, 101, 0, 250),
    ] {
        print_luma(case, width, height, input_min, input_max, output_min, output_max);
    }

    let data = rgb_values(2, 2);
    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, data.clone()).unwrap();
    stretch_contrast_mut(&mut rgb, 10, 240, 5, 250);
    println!("    let rgb_mut = {}", literal("Rgb", 2, 2, &data));
    println!("    stretch_contrast_mut<Ext_image__Rgb<u8>>(mut rgb_mut, 10u8, 240u8, 5u8, 250u8)");
    print_asserts("rgb_mut", rgb.as_raw());

    let rgba_data = vec![10u8, 20, 30, 77, 240, 128, 0, 201, 100, 150, 200, 255, 1, 2, 3, 4];
    let mut rgba: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, rgba_data.clone()).unwrap();
    stretch_contrast_mut(&mut rgba, 20, 200, 0, 255);
    println!("    let rgba_mut = {}", literal("Rgba", 2, 2, &rgba_data));
    println!("    stretch_contrast_mut<Ext_image__Rgba<u8>>(mut rgba_mut, 20u8, 200u8, 0u8, 255u8)");
    print_asserts("rgba_mut", rgba.as_raw());
    println!("}}");
}
'''

RGBA_WITNESS = r'''
impl BaTrait_std_clone_Clone for Ext_image__Rgba<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Rgba<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 4u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 4
        Ext_image__Rgba<u8> { field0: [data[0], data[1], data[2], data[3]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Rgba<u8> { field0: [f(move p.field0[0], move b.field0[0]), f(move p.field0[1], move b.field0[1]), f(move p.field0[2], move b.field0[2]), f(move p.field0[3], move b.field0[3])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Rgba<u8> { field0: [f(move p.field0[0]), f(move p.field0[1]), f(move p.field0[2]), p.field0[3]] }
    }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> {
        let r: u32 = p.field0[0].to_u32()
        let g: u32 = p.field0[1].to_u32()
        let b: u32 = p.field0[2].to_u32()
        Ext_image__Luma<u8> { field0: [((2126u32 * r + 7152u32 * g + 722u32 * b) / 10000u32).to_u8()] }
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocStretchContrast(unittest.TestCase):
    def test_stretch_contrast_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["stretch_contrast_mut"]["todo"], items["stretch_contrast_mut"]["todo"])
            self.assertIsNone(items["stretch_contrast"]["todo"], items["stretch_contrast"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn(
                "pub fn stretch_contrast_mut<P: Copy + BaTrait_image_Pixel<u8> + BaView_BaTrait_image_Pixel_from_slice_mut<u8>>",
                generated,
            )

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-stretch-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(RUST)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(
                generated + WITNESSES
                + RGBA_WITNESS
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
                + view_witness("Ext_image__Rgba<u8>", 4)
            )
            (port / "stretch_contrast_test.blood").write_text(oracle.stdout)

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
                ["blood", "test", "stretch_contrast_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            panic_source = 'namespace baport\ntest "stretch contrast invalid input" {\n    let input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 1u32, height: 1u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [42u8] }\n    stretch_contrast_mut<Ext_image__Luma<u8>>(mut input, 9u8, 9u8, 0u8, 255u8)\n}\n'
            (port / "stretch_contrast_panic.blood").write_text(panic_source)
            panic = subprocess.run(
                ["blood", "test", "stretch_contrast_panic.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)


if __name__ == "__main__":
    unittest.main()
