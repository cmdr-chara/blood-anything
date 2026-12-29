"""Direct Rust/Blood comparison for real imageproc map_pixels_mut."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_compute_intensity import WITNESSES
from test_imageproc_projected_view import view_witness
from test_imageproc_unsafe_mutable_methods import CICP, u8_vec


RUST = r'''
use imageproc::map::map_pixels_mut;
use imageproc::image::{ImageBuffer, Luma, Rgb};
use std::cell::Cell;

fn values(width: u32, height: u32, channels: u32) -> Vec<u8> {
    (0..width * height * channels)
        .map(|index| ((index * 37 + width * 5 + height * 11 + 3) % 251) as u8)
        .collect()
}
fn print_image(name: &str, width: u32, height: u32, data: &[u8]) {
    let values = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let {name} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{values}] }}");
}
fn print_asserts(name: &str, data: &[u8]) {
    println!("    assert {name}.data.len() == {}u64", data.len());
    for (index, value) in data.iter().enumerate() {
        println!("    assert {name}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"map pixels mutable projection\" {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 4, 3),
    ] {
        let mut image: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, values(width, height, 1)).unwrap();
        let input = image.clone();
        let count = Cell::new(0u8);
        map_pixels_mut(&mut image, |p| {
            count.set(count.get() + 1);
            Luma([p[0].wrapping_mul(3).wrapping_add(count.get())])
        });
        print_image(&format!("input{case}"), width, height, input.as_raw());
        println!("    let count{case}: u8 = 0u8");
        println!("    map_pixels_mut<u8, Ext_image__Luma<u8>>(mut input{case}, {{ (p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
        println!("        count{case} = count{case} + 1u8");
        println!("        Ext_image__Luma<u8> {{ field0: [(p.field0[0].wrapping_mul(3u8)).wrapping_add(count{case})] }}");
        println!("    }}}})");
        println!("    assert count{case} == {}u8", count.get());
        print_asserts(&format!("input{case}"), image.as_raw());
    }

    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, values(2, 2, 3)).unwrap();
    let rgb_input = rgb.clone();
    map_pixels_mut(&mut rgb, |p| Rgb([p[0].wrapping_add(1), p[1].wrapping_mul(2), p[2] ^ 0xa5]));
    let rgb_values = rgb_input.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let rgb = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{rgb_values}] }}");
    println!("    map_pixels_mut<u8, Ext_image__Rgb<u8>>(mut rgb, {{ (p: Ext_image__Rgb<u8>) -> Ext_image__Rgb<u8> => {{");
    println!("        Ext_image__Rgb<u8> {{ field0: [p.field0[0].wrapping_add(1u8), p.field0[1].wrapping_mul(2u8), p.field0[2] ^ 165u8] }}");
    println!("    }}}})");
    println!("    assert rgb.data.len() == {}u64", rgb.as_raw().len());
    for (index, value) in rgb.as_raw().iter().enumerate() {
        println!("    assert rgb.data[{index}] == {value}u8");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapPixelsMut(unittest.TestCase):
    def test_map_pixels_mut_matches_rust(self):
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
            self.assertIsNone(items["map_pixels_mut"]["todo"], items["map_pixels_mut"]["todo"])
            generated = (port / "port.blood").read_text()
            function_body = generated[generated.index("pub fn map_pixels_mut<"):]
            prepare = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.prepare")
            get = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.get")
            callback = function_body.index("= f(baMutProjectionCurrent)")
            put = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.put")
            self.assertLess(prepare, get)
            self.assertLess(get, callback)
            self.assertLess(callback, put)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-map-pixels-mut-oracle"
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
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
            )
            (port / "map_pixels_mut_test.blood").write_text(oracle.stdout)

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
                ["blood", "test", "map_pixels_mut_test.blood", "--engine", "native", "--db", root / "native.db"],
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
