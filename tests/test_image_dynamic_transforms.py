"""Compare DynamicImage variants, dimensions and channel data against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


VARIANTS = [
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
OPERATIONS = ["flipv", "fliph", "rotate90", "rotate180", "rotate270"]
ORIENTATIONS = [
    "NoTransforms", "Rotate90", "Rotate180", "Rotate270",
    "FlipHorizontal", "FlipVertical", "Rotate90FlipH", "Rotate270FlipH",
]
IN_PLACE = {
    "flipv_in_place": "FlipVertical",
    "fliph_in_place": "FlipHorizontal",
    "rotate180_in_place": "Rotate180",
}
POINTS = [(0, 0, 11), (1, 0, 23), (2, 0, 37), (0, 1, 41),
          (1, 1, 53), (2, 1, 67), (3, 2, 89)]
KERNEL = "[0.0f32, 1.0f32, 0.0f32, 0.0f32, 2.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32]"
DYNAMIC = "images__dynimage__DynamicImage_"
SHARPEN = [(0.8, -1), (1.2, 5), (1.2, 65535)]
ADJUSTMENTS = (
    [("adjust_contrast", f"{n}f32") for n in (-100.0, -37.5, 0.0, 45.0, 900.0)]
    + [("brighten", f"{n}i32") for n in (-70000, -31, 0, 1, 90, 70000)]
)


def rust_oracle():
    lines = [
        "use image::{metadata::Orientation, DynamicImage, GenericImage, ImageBuffer, Rgba};",
        "fn show(label: &str, image: DynamicImage) {",
        "    match image {",
    ]
    for _, variant, _, _ in VARIANTS:
        lines.append(
            f'        DynamicImage::{variant}(b) => println!("{{label}} {variant} {{}} {{}} {{:?}}", '
            'b.width(), b.height(), b.into_raw()),'
        )
    lines += ["        _ => unreachable!(),", "    }", "}", "fn main() {"]
    for key, variant, _, _ in VARIANTS:
        lines.append(f"    let mut image = DynamicImage::{variant}(ImageBuffer::new(4, 3));")
        for x, y, value in POINTS:
            lines.append(f"    image.put_pixel({x}, {y}, Rgba([{value}, {value + 1}, {value + 2}, 255]));")
        lines.append(f'    println!("as_bytes_{key} {{:?}}", image.as_bytes());')
        lines.append(f'    println!("into_bytes_{key} {{:?}}", image.clone().into_bytes());')
        for method in OPERATIONS + ["grayscale"]:
            lines.append(f'    show("{method}_{key}", image.{method}());')
        lines.append(f'    show("filter3x3_{key}", image.filter3x3(&{KERNEL}));')
        for i, (sigma, threshold) in enumerate(SHARPEN):
            lines.append(f'    show("sharpen_{i}_{key}", image.unsharpen({sigma}, {threshold}));')
        for i, (method, argument) in enumerate(ADJUSTMENTS):
            lines.append(f'    show("adjust_{i}_{key}", image.{method}({argument}));')
        lines.append("    let mut inverted = image.clone();")
        lines.append("    inverted.invert();")
        lines.append(f'    show("invert_{key}", inverted);')
        for orientation in ORIENTATIONS:
            lines += [
                "    let mut output = image.clone();",
                f"    output.apply_orientation(Orientation::{orientation});",
                f'    show("{orientation}_{key}", output);',
            ]
    lines.append("}")
    return "\n".join(lines)


def assertion(variable, payload, suffix):
    variant, width, height, raw = payload.split(" ", 3)
    vector = ", ".join(value + suffix for value in raw[1:-1].split(", "))
    return (
        f"    assert match {variable} {{ .{variant} {{ field0: image }} => "
        f"image.width == {width}u32 && image.height == {height}u32 "
        f"&& image.data == [{vector}], _ => false }}"
    )


def blood_case(key, variant, pixel, suffix, expected):
    constructor = (
        "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__"
        + pixel + "_"
    )
    lines = [
        f'test "dynamic transforms {key}" {{',
        f"    let buffer = {constructor}(4u32, 3u32)",
        f"    let original = DynamicImage.{variant} {{ field0: buffer }}",
    ]
    for x, y, value in POINTS:
        lines.append(
            f"    {DYNAMIC}put_pixel(mut original, {x}u32, {y}u32, "
            f"Rgba<u8> {{ field0: [{value}u8, {value + 1}u8, {value + 2}u8, 255u8] }})"
        )
    for method, receiver in [("as_bytes", "original"), ("into_bytes", "original.clone()")]:
        raw = ", ".join(n + "u8" for n in expected[f"{method}_{key}"][1:-1].split(", "))
        lines.append(f"    assert {DYNAMIC}{method}({receiver}) == [{raw}]")
    for method in OPERATIONS + ["grayscale", "filter3x3"]:
        extra = f", {KERNEL}" if method == "filter3x3" else ""
        lines.append(f"    let out_{method} = {DYNAMIC}{method}(original{extra})")
        lines.append(assertion(f"out_{method}", expected[f"{method}_{key}"], suffix))
    for i, (sigma, threshold) in enumerate(SHARPEN):
        lines.append(f"    let sharp{i} = provide {{ BaFfi }} {{ {DYNAMIC}unsharpen(original, {sigma}f32, {threshold}i32) }}")
        lines.append(assertion(f"sharp{i}", expected[f"sharpen_{i}_{key}"], suffix))
    for i, (method, argument) in enumerate(ADJUSTMENTS):
        lines.append(f"    let adjust{i} = {DYNAMIC}{method}(original, {argument})")
        lines.append(assertion(f"adjust{i}", expected[f"adjust_{i}_{key}"], suffix))
    for method, result in {**IN_PLACE, "invert": "invert"}.items():
        lines.append(f"    let out_{method} = original.clone()")
        lines.append(f"    {DYNAMIC}{method}(mut out_{method})")
        lines.append(assertion(f"out_{method}", expected[f"{result}_{key}"], suffix))
    for orientation in ORIENTATIONS:
        lines.append(f"    let out_{orientation} = original.clone()")
        lines.append(f"    {DYNAMIC}apply_orientation(mut out_{orientation}, Orientation.{orientation})")
        lines.append(assertion(f"out_{orientation}", expected[f"{orientation}_{key}"], suffix))
    lines.append("}")
    return "\n".join(lines)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageDynamicTransforms(unittest.TestCase):
    def test_dynamic_transforms_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-transforms-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % IMAGE.resolve().as_posix()
            )
            (oracle / "src/main.rs").write_text(rust_oracle())
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            expected = {}
            for line in run.stdout.splitlines():
                name, payload = line.split(" ", 1)
                expected[name] = payload
            per_format = len(OPERATIONS) + 5 + len(ORIENTATIONS) + len(SHARPEN) + len(ADJUSTMENTS)
            self.assertEqual(len(expected), len(VARIANTS) * per_format)
            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            methods = OPERATIONS + list(IN_PLACE) + [
                "as_bytes", "into_bytes", "invert", "grayscale", "filter3x3", "unsharpen", "apply_orientation",
            ]
            methods += sorted({method for method, _ in ADJUSTMENTS})
            for method in methods:
                self.assertIsNone(items[f"images::dynimage::DynamicImage::{method}"]["todo"], method)
            for method in ("rotate90", "rotate180", "rotate270", "flip_horizontal", "flip_vertical"):
                self.assertIsNone(items[f"imageops::affine::{method}"]["todo"], method)
            cases = [blood_case(*variant, expected) for variant in VARIANTS]
            (port / "transforms_oracle.blood").write_text(
                "namespace baport\n\n" + "\n\n".join(cases) + "\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "tr-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "tr-test-db"), "test", "--engine", "native", "transforms_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            count = len(VARIANTS)
            self.assertIn(f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", native.stdout + native.stderr)
