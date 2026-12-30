"""Compare mutable transparent pixel writes against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use image::{DynamicImage, GenericImage, ImageBuffer, Luma, Rgb, Rgba};

fn write_origin<I: GenericImage<Pixel = Rgba<u8>>>(image: &mut I) {
    image.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
}

fn main() {
    assert!(std::panic::catch_unwind(|| {
        let mut buffer = ImageBuffer::<Luma<u8>, Vec<u8>>::new(2, 2);
        buffer.put_pixel(2, 0, Luma([77]));
    }).is_err());
    let mut direct = ImageBuffer::<Luma<u8>, Vec<u8>>::new(2, 2);
    direct.put_pixel(1, 1, Luma([77]));
    println!("direct {:?}", direct.into_raw());
    let mut rgb = ImageBuffer::<Rgb<u8>, Vec<u8>>::new(2, 2);
    rgb.put_pixel(1, 0, Rgb([10, 20, 30]));
    println!("rgb {:?}", rgb.into_raw());
    for (name, mut image) in [
        ("luma8", DynamicImage::ImageLuma8(ImageBuffer::new(2, 2))),
        ("lumaa8", DynamicImage::ImageLumaA8(ImageBuffer::new(2, 2))),
        ("rgb8", DynamicImage::ImageRgb8(ImageBuffer::new(2, 2))),
        ("rgba8", DynamicImage::ImageRgba8(ImageBuffer::new(2, 2))),
        ("luma16", DynamicImage::ImageLuma16(ImageBuffer::new(2, 2))),
        ("lumaa16", DynamicImage::ImageLumaA16(ImageBuffer::new(2, 2))),
        ("rgb16", DynamicImage::ImageRgb16(ImageBuffer::new(2, 2))),
        ("rgba16", DynamicImage::ImageRgba16(ImageBuffer::new(2, 2))),
        ("luma32f", DynamicImage::ImageLuma32F(ImageBuffer::new(2, 2))),
        ("lumaa32f", DynamicImage::ImageLumaA32F(ImageBuffer::new(2, 2))),
        ("rgb32f", DynamicImage::ImageRgb32F(ImageBuffer::new(2, 2))),
        ("rgba32f", DynamicImage::ImageRgba32F(ImageBuffer::new(2, 2))),
    ] {
        write_origin(&mut image);
        image.put_pixel(1, 1, Rgba([201, 100, 50, 128]));
        let data = match image {
            DynamicImage::ImageLuma8(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageLumaA8(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgb8(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgba8(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageLuma16(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageLumaA16(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgb16(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgba16(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageLuma32F(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageLumaA32F(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgb32F(image) => format!("{:?}", image.into_raw()),
            DynamicImage::ImageRgba32F(image) => format!("{:?}", image.into_raw()),
            _ => unreachable!(),
        };
        println!("{name} {data}");
    }
}
"""


def vector(values, suffix):
    return "[" + ", ".join(f"{value}{suffix}" for value in values) + "]"


def parse_vector(line):
    return line.split("[", 1)[1].split("]", 1)[0].split(", ")


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImagePutPixel(unittest.TestCase):
    def test_dynamic_and_concrete_put_pixel_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-put-pixel-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % IMAGE.resolve().as_posix()
            )
            (oracle / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            expected = {
                name: parse_vector(line)
                for line in run.stdout.splitlines()
                for name, _ in [line.split(" ", 1)]
            }
            self.assertEqual(
                sorted(expected),
                [
                    "direct",
                    "luma16",
                    "luma32f",
                    "luma8",
                    "lumaa16",
                    "lumaa32f",
                    "lumaa8",
                    "rgb",
                    "rgb16",
                    "rgb32f",
                    "rgb8",
                    "rgba16",
                    "rgba32f",
                    "rgba8",
                ],
            )

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items[
                    "<images::dynimage::DynamicImage as images::generic_image::GenericImage>::put_pixel"
                ]["todo"]
            )

            direct = vector(expected["direct"], "u8")
            rgb = vector(expected["rgb"], "u8")
            variants = [
                ("luma8", "ImageLuma8", "Luma_u8", "u8"),
                ("lumaa8", "ImageLumaA8", "LumaA_u8", "u8"),
                ("rgb8", "ImageRgb8", "Rgb_u8", "u8"),
                ("rgba8", "ImageRgba8", "Rgba_u8", "u8"),
                ("luma16", "ImageLuma16", "Luma_u16", "u16"),
                ("lumaa16", "ImageLumaA16", "LumaA_u16", "u16"),
                ("rgb16", "ImageRgb16", "Rgb_u16", "u16"),
                ("rgba16", "ImageRgba16", "Rgba_u16", "u16"),
                ("luma32f", "ImageLuma32F", "Luma_f32", "f32"),
                ("lumaa32f", "ImageLumaA32F", "LumaA_f32", "f32"),
                ("rgb32f", "ImageRgb32F", "Rgb_f32", "f32"),
                ("rgba32f", "ImageRgba32F", "Rgba_f32", "f32"),
            ]
            dynamic_assertions = []
            for key, variant, pixel, suffix in variants:
                constructor = (
                    "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__"
                    + pixel
                    + "_"
                )
                dynamic_assertions.append(
                    f"""    let {key} = {constructor}(2u32, 2u32)
    let d{key} = DynamicImage.{variant} {{ field0: {key} }}
    write_origin<DynamicImage>(mut d{key})
    images__dynimage__DynamicImage_put_pixel(mut d{key}, 1u32, 1u32, Rgba<u8> {{ field0: [201u8, 100u8, 50u8, 128u8] }})
    assert match d{key} {{ .{variant} {{ field0: image }} => image.data == {vector(expected[key], suffix)}, _ => false }}"""
                )
            (port / "put_pixel_oracle.blood").write_text(
                f"""namespace baport

fn write_origin<I: BaTrait_images_generic_image_GenericImage<Rgba<u8>>>(mut image: I) {{
    BaTrait_images_generic_image_GenericImage.put_pixel(mut image, move 0u32, move 0u32, move Rgba<u8> {{ field0: [255u8, 255u8, 255u8, 255u8] }})
}}

test "image buffer put pixel direct instances" {{
    let direct = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__Luma_u8_(2u32, 2u32)
    images__buffer__ImageBuffer_P__Container__put_pixel__color__Luma_u8__std__vec__Vec_u8_(mut direct, 1u32, 1u32, Luma<u8> {{ field0: [77u8] }})
    assert direct.data == {direct}

    let rgb = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__Rgb_u8_(2u32, 2u32)
    images__buffer__ImageBuffer_P__Container__put_pixel__color__Rgb_u8__std__vec__Vec_u8_(mut rgb, 1u32, 0u32, Rgb<u8> {{ field0: [10u8, 20u8, 30u8] }})
    assert rgb.data == {rgb}
}}

test "dynamic image put pixel instances" {{
{chr(10).join(dynamic_assertions)}
}}
"""
            )
            (port / "put_pixel_negative.blood").write_text(
                """namespace baport

test "image buffer put pixel out of bounds traps" {
    let direct = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__Luma_u8_(2u32, 2u32)
    images__buffer__ImageBuffer_P__Container__put_pixel__color__Luma_u8__std__vec__Vec_u8_(mut direct, 2u32, 0u32, Luma<u8> { field0: [77u8] })
}
"""
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "put-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "put-test-db"), "test", "--engine", "native", "put_pixel_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout + native.stderr)
            negative = subprocess.run(
                ["blood", "--db", str(root / "put-negative-db"), "test", "--engine", "native", "put_pixel_negative.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(negative.returncode, 0, negative.stdout + negative.stderr)
            self.assertIn("blood trap", negative.stdout + negative.stderr)
