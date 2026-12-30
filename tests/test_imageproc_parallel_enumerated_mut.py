"""Parallel mutable pixel projection against the real pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_projected_view import view_witness
from test_imageproc_compute_intensity import WITNESSES

MAP_ENUMERATED_MUT_PARALLEL_RUST = r'''
use imageproc::map::map_enumerated_pixels_mut_parallel;
use imageproc::image::{ImageBuffer, Luma, Rgb};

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
    println!("test \"map enumerated pixels mut parallel projection\" {{");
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
        // Pure closure: rayon may schedule the elements in any order, so no
        // observable state is allowed here. Each write is pixel-local.
        map_enumerated_pixels_mut_parallel(&mut image, |x, y, p| Luma([p[0].wrapping_add(x as u8).wrapping_add((y as u8).wrapping_mul(16))]));
        print_image(&format!("input{case}"), width, height, input.as_raw());
        println!("    map_enumerated_pixels_mut_parallel<u8, Ext_image__Luma<u8>>(mut input{case}, {{ (x: u32, y: u32, p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
        println!("        Ext_image__Luma<u8> {{ field0: [(p.field0[0].wrapping_add((x).to_u8())).wrapping_add((y).to_u8().wrapping_mul(16u8))] }}");
        println!("    }}}})");
        print_asserts(&format!("input{case}"), image.as_raw());
    }

    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, values(2, 2, 3)).unwrap();
    let rgb_input = rgb.clone();
    map_enumerated_pixels_mut_parallel(&mut rgb, |x, y, p| Rgb([p[0].wrapping_add(x as u8), p[1].wrapping_add(y as u8), p[2] ^ 0xa5]));
    let rgb_values = rgb_input.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let rgb = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{rgb_values}] }}");
    println!("    map_enumerated_pixels_mut_parallel<u8, Ext_image__Rgb<u8>>(mut rgb, {{ (x: u32, y: u32, p: Ext_image__Rgb<u8>) -> Ext_image__Rgb<u8> => {{");
    println!("        Ext_image__Rgb<u8> {{ field0: [p.field0[0].wrapping_add((x).to_u8()), p.field0[1].wrapping_add((y).to_u8()), p.field0[2] ^ 165u8] }}");
    println!("    }}}})");
    println!("    assert rgb.data.len() == {}u64", rgb.as_raw().len());
    for (index, value) in rgb.as_raw().iter().enumerate() {
        println!("    assert rgb.data[{index}] == {value}u8");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapEnumeratedMutParallel(unittest.TestCase):
    def test_map_enumerated_pixels_mut_parallel_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_enumerated_pixels_mut_parallel"]["todo"], items["map_enumerated_pixels_mut_parallel"]["todo"])
            generated = (port / "port.blood").read_text()

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-map-pixels-mut-parallel-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))} }}
''')
            (root / "src/main.rs").write_text(MAP_ENUMERATED_MUT_PARALLEL_RUST)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("assert ", oracle.stdout)

            (port / "port.blood").write_text(
                generated + WITNESSES
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
            )
            (port / "map_enumerated_pixels_mut_parallel_test.blood").write_text(oracle.stdout)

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
                ["blood", "test", "map_enumerated_pixels_mut_parallel_test.blood", "--engine", "native", "--db", root / "native.db"],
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
