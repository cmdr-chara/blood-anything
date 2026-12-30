"""Direct Rust/Blood comparisons for ImageBuffer pixel access and mutable storage."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageUnsafePixel(unittest.TestCase):
    def test_image_buffer_unsafe_get_pixel_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for method in ("unsafe_get_pixel", "get_pixel_checked", "deref_mut"):
                self.assertIsNone(items[f"images__buffer__ImageBuffer_P__Container__{method}"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use image::{GenericImage, GenericImageView, GrayImage, ImageBuffer, Luma};

struct Tiny {
    w: u32,
    h: u32,
    data: [u8; 4],
}

impl GenericImageView for Tiny {
    type Pixel = Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (self.w, self.h) }
    fn get_pixel(&self, x: u32, y: u32) -> Luma<u8> {
        Luma([self.data[(y * self.w + x) as usize]])
    }
}

impl GenericImage for Tiny {
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) {
        self.data[(y * self.w + x) as usize] = pixel[0];
    }
}

fn main() {
    let image: GrayImage = ImageBuffer::from_vec(3, 2, vec![3u8, 5, 7, 11, 13, 17]).unwrap();
    for &(x, y) in &[(0u32, 0u32), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
        println!("{}", unsafe { image.unsafe_get_pixel(x, y) }[0]);
    }
    let tiny = Tiny { w: 2, h: 2, data: [3, 5, 7, 11] };
    println!("{}", unsafe { tiny.unsafe_get_pixel(1, 0) }[0]);
    println!("{}", unsafe { tiny.unsafe_get_pixel(0, 1) }[0]);
    let mut tiny = Tiny { w: 2, h: 2, data: [3, 5, 7, 11] };
    unsafe { tiny.unsafe_put_pixel(1, 1, Luma([13])) };
    println!("{}", tiny.data[3]);

    use std::ops::DerefMut;
    let mut img = GrayImage::from_raw(2, 1, vec![5, 8, 13]).unwrap();
    let samples = img.deref_mut();
    println!("{}", samples.len());
    samples[1] = 47;
    samples[2] = 31;
    println!("{}", img.as_raw()[2]);
    println!("{}", img.get_pixel_checked(1, 0).unwrap()[0]);
    println!("{}", img.get_pixel_checked(2, 0).is_some() as u8);
    println!("{}", img.get_pixel_checked(0, u32::MAX).is_some() as u8);
    let mut empty = GrayImage::new(0, 0);
    println!("{}", empty.deref_mut().len());
    println!("{}", empty.get_pixel_checked(0, 0).is_some() as u8);
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "image-unsafe-pixel-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            values = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(values), 16)

            cases = [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]
            lines = [
                "namespace baport",
                "",
                "impl BaTrait_traits_Pixel<u8> for Luma<u8> {",
                "    fn channels(p: Self) -> [u8] { p.field0[..] }",
                "    fn CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn HAS_ALPHA() -> bool { false }",
                "    fn alpha(p: Self) -> u8 { 255u8 }",
                "    fn pixels_from_channels(data: [u8]) -> [Self] { assert false }",
                "    fn apply(mut arg0: Luma<u8>, arg1: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn apply2(mut arg0: Luma<u8>, arg1: Luma<u8>, arg2: (u8, u8) -> u8) -> () { arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0]) }",
                "    fn apply_with_alpha(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn broadcast(move arg0: u8) -> Luma<u8> { Luma<u8> { field0: [arg0] } }",
                "    fn from_slice(arg0: [u8]) -> Luma<u8> { assert arg0.len() == 1",
                "        Luma<u8> { field0: [arg0[0]] } }",
                "    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Luma<u8> { Luma<u8> { field0: [arg1(arg0.field0[0])] } }",
                "    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }",
                "    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }",
                "    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }",
                "    fn subpixel_zero() -> u8 { 0u8 }",
                "    fn to_luma_alpha(arg0: Luma<u8>) -> LumaA<u8> { LumaA<u8> { field0: [arg0.field0[0], 255u8] } }",
                "}",
                "",
                'test "real ImageBuffer unchecked pixel read" {',
                "    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }",
                "    let image = ImageBuffer<Luma<u8>, Vec<u8>> { width: 3u32, height: 2u32, _phantom: (), color: rgb, data: [3u8, 5u8, 7u8, 11u8, 13u8, 17u8] }",
            ]
            for (x, y), expected in zip(cases, values):
                lines.append(
                    "    assert images__buffer__ImageBuffer_P__Container__unsafe_get_pixel<u8, Luma<u8>, Vec<u8>>"
                    f"(image, {x}u32, {y}u32).field0[0] == {expected}u8"
                )
            lines.append("}")
            lend = "images__buffer__ImageBuffer_P__Container__deref_mut<u8, Luma<u8>>"
            lookup = "images__buffer__ImageBuffer_P__Container__get_pixel_checked<u8, Luma<u8>, Vec<u8>>"
            lines.extend([
                'test "whole mutable storage and checked coordinates" {',
                "    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }",
                "    let img = ImageBuffer<Luma<u8>, Vec<u8>> { width: 2, height: 1, _phantom: (), color: rgb, data: [5, 8, 13] }",
                f"    let samples = {lend}(mut img)",
                f"    assert samples.len() == {values[9]}",
                "    samples[1] = 47",
                "    samples[2] = 31",
                f"    assert img.data[2] == {values[10]}",
                f"    let hit = {lookup}(img, 1, 0)",
                f"    match hit {{ .Some(pixel) => {{ assert pixel.field0[0] == {values[11]} }}, .None => {{ assert false }} }}",
                f"    assert {lookup}(img, 2, 0).is_some() == {str(bool(values[12])).lower()}",
                f"    assert {lookup}(img, 0, 4294967295u32).is_some() == {str(bool(values[13])).lower()}",
                "    let empty = ImageBuffer<Luma<u8>, Vec<u8>> { width: 0, height: 0, _phantom: (), color: rgb, data: [] }",
                f"    assert {lend}(mut empty).len() == {values[14]}",
                f"    assert {lookup}(empty, 0, 0).is_some() == {str(bool(values[15])).lower()}",
                "}",
            ])
            (port / "unsafe_pixel_test.blood").write_text(complete((port / "port.blood").read_text(), "\n".join(lines) + "\n"))

            default_lines = [
                "namespace baport",
                "",
                "pub struct TinyMutable { w: u32, h: u32, data: Vec<u8> }",
                "",
                "impl BaTrait_images_generic_image_GenericImageView<Luma<u8>> for TinyMutable {",
                "    fn dimensions(arg0: TinyMutable) -> (u32, u32) { (arg0.w, arg0.h) }",
                "    fn get_pixel(arg0: TinyMutable, move arg1: u32, move arg2: u32) -> Luma<u8> {",
                "        Luma<u8> { field0: [arg0.data[(arg2 * arg0.w + arg1).to_u64()]] }",
                "    }",
                "    fn height(arg0: TinyMutable) -> u32 { arg0.h }",
                "    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn pixel_blend(mut arg0: Luma<u8>, arg1: Luma<u8>) -> () { () }",
                "    fn pixel_invert(mut arg0: Luma<u8>) -> () { () }",
                "    fn width(arg0: TinyMutable) -> u32 { arg0.w }",
                "}",
                "",
                "impl BaTrait_images_generic_image_GenericImage<Luma<u8>> for TinyMutable {",
                "    fn put_pixel(mut arg0: TinyMutable, move arg1: u32, move arg2: u32, move arg3: Luma<u8>) -> () {",
                "        arg0.data[(arg2 * arg0.w + arg1).to_u64()] = arg3.field0[0]",
                "    }",
                "}",
                "",
                'test "default unsafe pixel forwarding" {',
                "    let image = TinyMutable { w: 2u32, h: 2u32, data: [3u8, 5u8, 7u8, 11u8] }",
                f"    assert unsafe_get_pixel<Luma<u8>, TinyMutable>(image, 1u32, 0u32).field0[0] == {values[6]}u8",
                f"    assert unsafe_get_pixel<Luma<u8>, TinyMutable>(image, 0u32, 1u32).field0[0] == {values[7]}u8",
                "    unsafe_put_pixel<Luma<u8>, TinyMutable>(mut image, 1u32, 1u32, move Luma<u8> { field0: [13u8] })",
                f"    assert image.data[3] == {values[8]}u8",
                "}",
            ]
            (port / "default_unsafe_pixel_test.blood").write_text(complete((port / "port.blood").read_text(), "\n".join(default_lines) + "\n"))

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "unsafe_pixel_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0",
                native.stdout,
            )
            default_native = subprocess.run(
                ["blood", "test", "default_unsafe_pixel_test.blood", "--engine", "native", "--db", root / "default-native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(default_native.returncode, 0, default_native.stdout + default_native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                default_native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
