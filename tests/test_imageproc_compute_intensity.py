"""Direct Rust/Blood comparison for imageproc seam-carving intensity."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


WITNESSES = r'''
impl BaTrait_std_clone_Clone for Ext_image__Luma<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 1
        Ext_image__Luma<u8> { field0: [data[0]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0], move b.field0[0])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0])] }
    }
    fn subpixel_as__P_Subpixel(move x: f32) -> u8 { if x > 0.0f32 { if x < 255.0f32 { x.to_u8() } else { 255u8 } } else { 0u8 } }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f64(move x: u8) -> f64 { x.to_f64() }
    fn subpixel_max_value() -> u8 { 255u8 }
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { Ext_image__Rgba<u8> { field0: [p.field0[0], p.field0[0], p.field0[0], 255u8] } }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> { p }
}
impl BaTrait_std_clone_Clone for Ext_image__Rgb<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Rgb<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 3u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 3
        Ext_image__Rgb<u8> { field0: [data[0], data[1], data[2]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Rgb<u8> { field0: [f(move p.field0[0], move b.field0[0]), f(move p.field0[1], move b.field0[1]), f(move p.field0[2], move b.field0[2])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Rgb<u8> { field0: [f(move p.field0[0]), f(move p.field0[1]), f(move p.field0[2])] }
    }
    fn subpixel_as__P_Subpixel(move x: f32) -> u8 { if x > 0.0f32 { if x < 255.0f32 { x.to_u8() } else { 255u8 } } else { 0u8 } }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f64(move x: u8) -> f64 { x.to_f64() }
    fn subpixel_max_value() -> u8 { 255u8 }
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { Ext_image__Rgba<u8> { field0: [p.field0[0], p.field0[1], p.field0[2], 255u8] } }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> {
        let r: u32 = p.field0[0].to_u32()
        let g: u32 = p.field0[1].to_u32()
        let b: u32 = p.field0[2].to_u32()
        Ext_image__Luma<u8> { field0: [((2126u32 * r + 7152u32 * g + 722u32 * b) / 10000u32).to_u8()] }
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocComputeIntensity(unittest.TestCase):
    def test_compute_intensity_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        seam = (checkout / "src/seam_carving.rs").read_text()
        start = seam.index("fn compute_intensity")
        end = seam.index("/// Computes the energy", start)
        body = seam[start:end].strip()

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["compute_intensity"]["todo"], items["compute_intensity"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn(
                "fn to_luma(arg0: Self) -> Ext_image__Luma<Self_Subpixel>",
                generated,
            )

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-intensity-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text('''
use imageproc::definitions::Image;
use imageproc::image::{ImageBuffer, Luma, Pixel, Rgb};

''' + body + r'''

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn image_literal(width: u32, height: u32, data: &[u8]) -> String {
    format!(
        "Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(data)
    )
}
fn print_luma(case: usize, width: u32, height: u32) {
    let image = Image::<Luma<u8>>::from_fn(width, height, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + width * 7 + height * 13 + 5) % 251) as u8])
    });
    println!(
        "    let luma_input{case} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    println!("    let luma_out{case} = compute_intensity<Ext_image__Luma<u8>>(luma_input{case})");
    let intensity = compute_intensity(&image);
    println!("    assert luma_out{case}.width == {}u32", intensity.width());
    println!("    assert luma_out{case}.height == {}u32", intensity.height());
    for (index, value) in intensity.as_raw().iter().enumerate() {
        println!("    assert luma_out{case}.data[{index}] == {value}u8");
    }
}
fn print_rgb(case: usize, width: u32, height: u32) {
    let image = Image::<Rgb<u8>>::from_fn(width, height, |x, y| {
        Rgb([
            ((x * 37 + y * 17 + 3) % 256) as u8,
            ((x * 11 + y * 43 + x * y * 7 + 9) % 256) as u8,
            ((x * 5 + y * 19 + 200) % 256) as u8,
        ])
    });
    println!(
        "    let rgb_input{case} = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    println!("    let rgb_out{case} = compute_intensity<Ext_image__Rgb<u8>>(rgb_input{case})");
    let intensity = compute_intensity(&image);
    println!("    assert rgb_out{case}.width == {}u32", intensity.width());
    println!("    assert rgb_out{case}.height == {}u32", intensity.height());
    for (index, value) in intensity.as_raw().iter().enumerate() {
        println!("    assert rgb_out{case}.data[{index}] == {value}u8");
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}compute intensity\u{22} {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 2, 2),
        (7, 4, 3),
    ] {
        print_luma(case, width, height);
    }
    for (case, width, height) in [(0usize, 1u32, 1u32), (1, 2, 2), (2, 4, 3)] {
        print_rgb(case, width, height);
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            blood = (port / "port.blood").read_text()
            (port / "port.blood").write_text(blood + WITNESSES)
            (port / "intensity_test.blood").write_text(oracle.stdout)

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
                ["blood", "test", "intensity_test.blood", "--engine", "native", "--db", root / "native.db"],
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
