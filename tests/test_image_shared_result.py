"""Fail-channel snapshots and the pinned image GenericImageView default method."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import IMAGE, installed as image_installed
from test_typed import CLI, ROOT, TOOLCHAIN, installed


SOURCE = r"""
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Packet<T> { pub item: T, pub pos: u32 }

fn check(pos: u32, trace: &mut u32) -> Result<(), u32> {
    *trace = *trace * 10 + 2;
    if pos > 5 { Err(pos) } else { Ok(()) }
}

pub fn record<'a, T>(input: &'a T, pos: u32, trace: &mut u32) -> Result<Packet<&'a T>, u32> {
    *trace = *trace * 10 + 1;
    if pos == 6 { return Err(19); }
    check(pos, trace)?;
    Ok(Packet { item: input, pos: { *trace = *trace * 10 + 3; pos } })
}

pub fn effects<'a>(input: &'a u8, pos: u32, trace: &mut u32) -> Result<Packet<&'a u8>, u32> {
    record({ *trace = *trace * 10 + 4; input }, { *trace = *trace * 10 + 5; pos }, trace)
}

pub fn cell(t: &Cell<u8>) -> Result<Packet<&Cell<u8>>, u32> { Ok(Packet { item: t, pos: 0 }) }
pub fn vector(t: &Vec<u8>) -> Result<Packet<&Vec<u8>>, u32> { Ok(Packet { item: t, pos: 0 }) }
pub fn mutable(t: &mut u8) -> Result<Packet<&mut u8>, u32> { Ok(Packet { item: t, pos: 0 }) }

#[derive(Clone, Copy)]
pub struct Hidden<'a, T> { pub item: T, pub extra: &'a Vec<u8> }
pub fn hidden<'a>(t: &'a u8, extra: &'a Vec<u8>) -> Result<Hidden<'a, &'a u8>, u32> {
    Ok(Hidden { item: t, extra })
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    for (byte, pos) in [(0, 0), (255, 5), (17, 6), (128, u32::MAX)] {
        for name in ["record<u8>", "record__u8", "effects"] {
            let mut trace = 0;
            let value = if name == "effects" {
                effects(&byte, pos, &mut trace)
            } else {
                record(&byte, pos, &mut trace)
            };
            println!("test \"{name} {pos}\" {{");
            println!("    let trace = 0u32");
            println!("    let result = try {name}({byte}, {pos}, mut trace)");
            println!("    assert trace == {trace}");
            match value {
                Ok(p) => println!(
                    "    match result {{ .Ok(p) => {{ assert p.item == {} && p.pos == {} }}, .Err(_) => {{ assert false }} }}",
                    p.item, p.pos),
                Err(e) => println!(
                    "    match result {{ .Ok(_) => {{ assert false }}, .Err(e) => {{ assert e.value == {e} }} }}"),
            }
            println!("}}");
        }
    }
}
"""

IMAGE_CALLER = r"""
/// Copyable image for the default method's specialized call.
#[derive(Clone, Copy)]
pub struct FixedImage {
    /// Three columns and two rows of luminance samples.
    pub pixels: [u8; 6],
}

impl GenericImageView for FixedImage {
    type Pixel = Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (3, 2) }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        Luma([self.pixels[(3 * y + x) as usize]])
    }
}

/// Track evaluation order on both exits.
pub fn ordered_view<'a>(
    image: &'a FixedImage, rect: math::Rect, trace: &mut u32,
) -> ImageResult<SubImage<&'a FixedImage>> {
    { *trace = *trace * 10 + 1; image }
        .try_view({ *trace = *trace * 10 + 2; rect })
}
"""

IMAGE_ORACLE = r"""
use image::{FixedImage, GenericImageView, GrayImage, ImageError, ordered_view};
use image::error::ParameterErrorKind;
use image::math::Rect;

fn main() {
    let image = FixedImage { pixels: [0, 5, 17, 99, 128, 255] };
    let gray = GrayImage::from_raw(3, 2, image.pixels.to_vec()).unwrap();
    for (x, y, width, height) in [
        (0, 0, 3, 2), (1, 1, 2, 1), (2, 0, 1, 2), (3, 2, 0, 0),
        (3, 0, 1, 1), (1, 1, 1, 2), (u32::MAX, 0, 1, 0), (0, 1, 1, u32::MAX),
    ] {
        let rect = Rect { x, y, width, height };
        let mut trace = 0;
        let actual = ordered_view(&image, rect, &mut trace);
        let expected = gray.try_view(rect);
        print!("{x} {y} {width} {height} {trace}");
        match (actual, expected) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a.offsets(), b.offsets());
                assert_eq!(a.dimensions(), b.dimensions());
                assert_eq!(a.inner().pixels.as_slice(), b.inner().as_raw());
                let (left, top) = a.offsets();
                let (w, h) = a.dimensions();
                print!(" {left} {top} {w} {h}");
                for pixel in a.inner().pixels { print!(" {pixel}"); }
            }
            (Err(ImageError::Parameter(a)), Err(ImageError::Parameter(b))) => {
                assert!(matches!(a.kind(), ParameterErrorKind::DimensionMismatch));
                assert!(matches!(b.kind(), ParameterErrorKind::DimensionMismatch));
            }
            _ => panic!("unexpected view result"),
        }
        println!();
    }
}
"""

WITNESS = """
namespace baport
impl BaTrait_images_generic_image_GenericImageView<Luma<u8>> for FixedImage {
    fn dimensions(arg0: Self) -> (u32, u32) { FixedImage_dimensions(arg0) }
    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> Luma<u8> { FixedImage_get_pixel(arg0, x, y) }
    fn width(arg0: Self) -> u32 { 3 }
    fn height(arg0: Self) -> u32 { 2 }
    fn pixel_CHANNEL_COUNT() -> u8 { 1 }
    fn pixel_blend(mut arg0: Luma<u8>, arg1: Luma<u8>) { arg0 = arg1 }
    fn pixel_invert(mut arg0: Luma<u8>) { arg0.field0[0] = 255u8 - arg0.field0[0] }
}
"""

MISS = """
    match result {
        .Ok(_) => { assert false },
        .Err(err) => {
            match err.value {
                .Parameter { field0 } => {
                    match field0.kind { .DimensionMismatch => (), _ => { assert false } }
                },
                _ => { assert false },
            }
        },
    }
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class SharedResult(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        self.env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

    def translate(self, source):
        subprocess.run([*CLI, source, self.port], env=self.env, check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}

    def native(self, tests, count):
        path = self.port / "snapshots_test.blood"
        path.write_text(tests)
        subprocess.run(["blood", "check", "--all-errors"], cwd=self.port, env=self.env, check=True)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", path.name], cwd=self.port, env=self.env,
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", result.stdout)

    def test_copy_fields_and_effects(self):
        source = self.root / "fixture.rs"
        source.write_text(SOURCE)
        items = self.translate(source)
        for name in ("record", "record__u8", "effects"):
            self.assertIsNone(items[name], name)
        for name in ("cell", "vector", "mutable", "hidden"):
            self.assertEqual(items[name], "escaping borrow", name)
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", source, "-o", exe], check=True)
        self.native(subprocess.check_output([exe], text=True), 12)

    @unittest.skipUnless(image_installed(), "set BA_IMAGE_CHECKOUT to the pinned image checkout")
    def test_try_view(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(revision.strip(), pins["image-rs/image"])
        # Add a concrete caller to request specialization of the original default body.
        crate = self.root / "image"
        shutil.copytree(IMAGE / "src", crate / "src")
        for name in ("Cargo.toml", "Cargo.lock", "README.md"):
            if (IMAGE / name).exists():
                shutil.copy(IMAGE / name, crate)
        for name in ("examples", "benches", "tests"):
            (crate / name).symlink_to((IMAGE / name).resolve(), target_is_directory=True)
        with (crate / "src/lib.rs").open("a") as output:
            output.write(IMAGE_CALLER)
        items = self.translate(crate / "Cargo.toml")
        calls = ("try_view<Luma<u8>, FixedImage>", "try_view__FixedImage", "ordered_view")
        for call in calls:
            self.assertIsNone(items[call.split("<")[0]], call)
        (crate / "src/bin").mkdir(exist_ok=True)
        (crate / "src/bin/oracle.rs").write_text(IMAGE_ORACLE)
        rows = subprocess.check_output(
            ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--bin", "oracle"],
            cwd=crate, env=self.env, text=True,
        ).splitlines()
        self.assertEqual(len(rows), 8)
        tests = [WITNESS]
        for index, row in enumerate(rows):
            x, y, w, h, trace, *expected = row.split()
            for name in calls:
                tests.extend([
                    f'test "{name} rect {index}" {{',
                    "    let img = FixedImage { pixels: [0, 5, 17, 99, 128, 255] }",
                    f"    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}",
                ])
                if name == "ordered_view":
                    tests.extend([
                        "    let trace = 0u32",
                        "    let result = try ordered_view(img, rect, mut trace)",
                        f"    assert trace == {trace}",
                    ])
                else:
                    tests.append(f"    let result = try {name}(img, rect)")
                if expected:
                    left, top, width, height, *pixels = expected
                    tests.extend([
                        "    match result { .Ok(v) => {",
                        f"        assert v.inner.xoffset == {left} && v.inner.yoffset == {top}",
                        f"        assert v.inner.xstride == {width} && v.inner.ystride == {height}",
                    ])
                    for i, pixel in enumerate(pixels):
                        tests.append(f"        assert v.inner.image.pixels[{i}] == {pixel}")
                    tests.append("    }, .Err(_) => { assert false } }")
                else:
                    tests.append(MISS)
                tests.append("}")
        self.native("\n".join(tests), 24)
