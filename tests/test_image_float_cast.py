"""Compare direct DynamicImage casts with image's same-layout conversions."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = """
use image::{DynamicImage, ImageBuffer, Luma, LumaA, Rgb, Rgba};

pub fn luma(img: ImageBuffer<Luma<u8>, Vec<u8>>) -> ImageBuffer<Luma<f32>, Vec<f32>> {
    DynamicImage::ImageLuma8(img).to_luma32f()
}

pub fn luma_alpha(img: ImageBuffer<LumaA<u8>, Vec<u8>>) -> ImageBuffer<LumaA<f32>, Vec<f32>> {
    DynamicImage::ImageLumaA8(img).to_luma_alpha32f()
}

pub fn rgb(img: ImageBuffer<Rgb<u8>, Vec<u8>>) -> ImageBuffer<Rgb<f32>, Vec<f32>> {
    DynamicImage::ImageRgb8(img).to_rgb32f()
}

pub fn rgba(img: ImageBuffer<Rgba<u8>, Vec<u8>>) -> ImageBuffer<Rgba<f32>, Vec<f32>> {
    DynamicImage::ImageRgba8(img).to_rgba32f()
}

mod local {
    use image::{ImageBuffer, Luma};
    pub enum DynamicImage {
        ImageLuma8(ImageBuffer<Luma<u8>, Vec<u8>>),
    }
    impl DynamicImage {
        pub fn to_luma32f(&self) -> f32 { 37.0 }
    }
}

pub fn shadow(img: ImageBuffer<Luma<u8>, Vec<u8>>) -> f32 {
    local::DynamicImage::ImageLuma8(img).to_luma32f()
}
"""

ORACLE = """
use image::{ImageBuffer, Pixel};
use image::metadata::{CicpColorPrimaries, CicpTransferCharacteristics};

fn emit<P: Pixel<Subpixel = u8>, Q: Pixel<Subpixel = f32>>(
    name: &str, cast: fn(ImageBuffer<P, Vec<u8>>) -> ImageBuffer<Q, Vec<f32>>,
) {
    for (width, height, extra) in [(0, 2, 3), (3, 2, 5), (16, 16, 0)] {
        let len = width * height * u32::from(P::CHANNEL_COUNT) + extra;
        // All 256 byte values, plus cases with an unused suffix in the input.
        let data: Vec<_> = (0..len).map(|i| (i * 251) as u8).collect();
        let mut img = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
        img.set_rgb_primaries(CicpColorPrimaries::Rgb2020);
        img.set_transfer_function(CicpTransferCharacteristics::Linear);
        let color = img.color_space();
        let out = cast(img);
        assert_eq!(color, out.color_space());
        assert_eq!(out.dimensions(), (width, height));
        let bits: Vec<_> = out.into_raw().into_iter().map(f32::to_bits).collect();
        println!("{name}|{width}|{height}|{data:?}|{bits:?}");
    }
}

fn main() {
    emit("luma", casts::luma);
    emit("luma_alpha", casts::luma_alpha);
    emit("rgb", casts::rgb);
    emit("rgba", casts::rgba);
}
"""

PIXELS = {"luma": "Luma", "luma_alpha": "LumaA", "rgb": "Rgb", "rgba": "Rgba"}


def fixture(rows):
    cases = ["namespace baport"]
    for row in rows:
        name, width, height, data, bits = row.split("|")
        cases.append(f"""
test "{name} {width}x{height}" {{
    let input = Ext_image__ImageBuffer<Ext_image__{PIXELS[name]}<u8>, Vec<u8>> {{
        width: {width}, height: {height}, _phantom: (), data: {data},
        color: Ext_image__metadata__cicp__CicpRgb {{
            primaries: .Rgb2020, transfer: .Linear, luminance: .NonConstant
        }}
    }}
    let out = {name}(move input)
    assert out.width == {width}u32 && out.height == {height}u32
    assert match out.color.primaries {{ .Rgb2020 => true, _ => false }}
    assert match out.color.transfer {{ .Linear => true, _ => false }}
    assert match out.color.luminance {{ .NonConstant => true, _ => false }}
    let expected: Vec<u32> = {bits}
    assert out.data.len() == expected.len()
    for i in 0u64..expected.len() {{ assert out.data[i].to_bits() == expected[i] }}
}}
""")
    cases.append("""
test "local method keeps its own behavior" {
    let img = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {
        width: 1, height: 1, _phantom: (), data: [255],
        color: Ext_image__metadata__cicp__CicpRgb {
            primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
        }
    }
    assert shadow(move img) == 37.0f32
}
""")
    return "\n".join(cases)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ImageFloatCast(unittest.TestCase):
    def test_float_casts_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="casts"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nimage={version="=0.25.9",default-features=false}\n'
            )
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            rows = oracle.stdout.splitlines()
            self.assertEqual(len(rows), 12)
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            for name in (*PIXELS, "shadow"):
                self.assertIsNone(todos[name], name)
            (port / "casts_test.blood").write_text(fixture(rows))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "casts_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                text=True, capture_output=True,
            )
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-4000:])
            self.assertIn("executed=13 passed=13 failed=0 skipped=0 refused=0", result.stdout)
