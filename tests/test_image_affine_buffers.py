"""Generic and specialized affine writes into Vec-backed image buffers."""

import json
import os
import subprocess
import tempfile
import unittest

from witness_stubs import complete
from pathlib import Path

from test_image_field_slice_views import FROM_FN_RGB_IMPLS
from test_image_projected_pixels import NEGATIVE, item_witness
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


OPERATIONS = ("rotate90", "rotate180", "rotate270", "flip_horizontal", "flip_vertical")

ORACLE = """
use image::{imageops::*, RgbImage, ImageError, error::ParameterErrorKind};

fn main() {
    for (w, h) in [(3, 2), (1, 4), (1, 1), (0, 2), (3, 0)] {
        let data = (0..w*h*3+2).map(|x| (x*37+19) as u8).collect();
        let src = RgbImage::from_raw(w, h, data).unwrap();
        macro_rules! check {
            ($make:ident, $write:ident) => {{
                let result = $make(&src);
                let (a, b) = result.dimensions();
                println!("{} {w} {h} {a} {b}|{:?}|{:?}", stringify!($make), src.as_raw(), result.as_raw());
                for (width, height) in [(a, b), (a+1, b), (a, b+1)] {
                    let data = vec![251; (3*width*height+2) as usize];
                    let mut dst = RgbImage::from_raw(width, height, data).unwrap();
                    let ok = match $write(&src, &mut dst) {
                        Ok(()) => true,
                        Err(ImageError::Parameter(err)) if matches!(err.kind(), ParameterErrorKind::DimensionMismatch) => false,
                        other => panic!("{other:?}"),
                    };
                    println!("{width} {height} {ok}|{:?}", dst.as_raw());
                }
            }};
        }
        CHECKS
    }
}
"""

VIEW = """
impl BaTrait_images_generic_image_GenericImageView<Rgb<u8>> for ImageBuffer<Rgb<u8>, Vec<u8>> {
    fn dimensions(img: Self) -> (u32, u32) { (img.width, img.height) }
    fn get_pixel(img: Self, move x: u32, move y: u32) -> Rgb<u8> {
        images__buffer__ImageBuffer_P__Container__get_pixel_2__color__Rgb_u8__std__vec__Vec_u8_(img, x, y)
    }
    fn height(img: Self) -> u32 { img.height }
    fn width(img: Self) -> u32 { img.width }
    fn pixel_CHANNEL_COUNT() -> u8 { 3u8 }
    fn pixel_blend(mut p: Rgb<u8>, q: Rgb<u8>) { assert false }
    fn pixel_invert(mut p: Rgb<u8>) { assert false }
}
impl BaNested_images_generic_image_GenericImageView_Pixel_traits_Pixel_Subpixel<Rgb<u8>, u8> for ImageBuffer<Rgb<u8>, Vec<u8>> {
    fn buffer_like(img: Self) -> Self {
        buffer_like__images__buffer__ImageBuffer_color__Rgb_u8___std__vec__Vec_u8__(img)
    }
    fn buffer_with_dimensions(img: Self, move w: u32, move h: u32) -> Self {
        images__buffer__ImageBuffer_P__Container__buffer_with_dimensions__color__Rgb_u8__std__vec__Vec_u8_(img, w, h)
    }
    fn pixel_channels(p: Rgb<u8>) -> [u8] { p.field0[..] }
    fn pixel_map__move_Self_Pixel_Subpixel_____Self_Pixel_Subpixel(p: Rgb<u8>, f: (move u8) -> u8) -> Rgb<u8> { assert false }
    fn pixel_map_with_alpha__move_Self_Pixel_Subpixel_____Self_Pixel_Subpixel__move_Self_Pixel_Subpixel_____Self_Pixel_Subpixel(p: Rgb<u8>, f: (move u8) -> u8, g: (move u8) -> u8) -> Rgb<u8> { assert false }
}
fn rgb(w: u32, h: u32, move data: Vec<u8>) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
    ImageBuffer<Rgb<u8>, Vec<u8>> { width: w, height: h, data: move data, _phantom: (),
        color: CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant } }
}
fn compare(img: ImageBuffer<Rgb<u8>, Vec<u8>>, w: u32, h: u32, expected: [u8]) {
    assert img.width == w && img.height == h
    assert img.data.len() == expected.len()
    for i in 0u64..expected.len() { assert img.data[i] == expected[i] }
}
"""


def comparisons(rows):
    generic = "<Rgb<u8>, ImageBuffer<Rgb<u8>, Vec<u8>>, u8>"
    concrete = "__images__buffer__ImageBuffer_color__Rgb_u8___std__vec__Vec_u8__"
    for line in rows:
        dims, data, pixels = line.split("|")
        op, w, h, a, b = dims.split()
        destinations = [next(rows).split("|") for _ in range(3)]
        for suffix in (generic, concrete):
            write = op + "_in" + suffix
            if suffix == concrete:
                write += "_std__vec__Vec_u8_"
            yield f"""
test "{op} {w}x{h} {suffix}" {{
    let src = rgb({w}, {h}, {data})
    let output = {op}{suffix}(src)
    compare(output, {a}, {b}, {pixels})
"""
            for index, (case, expected) in enumerate(destinations):
                width, height, ok = case.split()
                size = len(json.loads(expected))
                yield f"""
    let dst{index} = rgb({width}, {height}, Vec.filled({size}u64, 251u8))
    let ok{index} = match (try {write}(src, mut dst{index})) {{
        .Ok(_) => true,
        .Err(err) => match err.value {{
            .Parameter(e) => match e.kind {{ .DimensionMismatch => false, _ => {{ assert false }} }},
            _ => {{ assert false }}
        }}
    }}
    assert ok{index} == {ok}
    compare(dst{index}, {width}, {height}, {expected})
"""
            yield "}"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class AffineBuffers(unittest.TestCase):
    def test_vec_substitution_requires_matching_bounds_and_storage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "store.rs"
            src.write_text(NEGATIVE + """
pub trait Source {
    type Item: Project;
    fn get(&self) -> Self::Item;
}
pub trait CustomStorage {}
pub fn write<I, C>(src: &I, dst: &mut Store<I::Item, C>)
where I: Source, C: DerefMut<Target = [<I::Item as Project>::Sample]> {
    dst.replace(src.get());
}
pub fn constrained<I, C>(src: &I, dst: &mut Store<I::Item, C>)
where I: Source, C: DerefMut<Target = [<I::Item as Project>::Sample]> + CustomStorage {
    dst.replace(src.get());
}
pub fn borrowed<I: Source>(src: &I, dst: &mut Store<I::Item, &mut [<I::Item as Project>::Sample]>) {
    write(src, dst);
}
""")
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, src, port], env=env, check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["write"])
            self.assertTrue(items["constrained"])
            self.assertTrue(items["borrowed"])
            subprocess.run(["blood", "check", "--db", root / "db"], env=env, cwd=port, check=True)

    def test_transforms(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pins["image-rs/image"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f"""
[package]
name = "affine-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false }}
""")
            checks = "\n".join(f"check!({name}, {name}_in);" for name in OPERATIONS)
            (root / "src/main.rs").write_text(ORACLE.replace("CHECKS", checks))
            rows = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(rows), 100)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(CLI + [IMAGE / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            test = ["namespace baport", FROM_FN_RGB_IMPLS, item_witness("Rgb", 3),
                    VIEW, *comparisons(iter(rows))]
            (port / "affine_test.blood").write_text(complete((port / "port.blood").read_text(), "\n".join(test)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=50 passed=50 failed=0 skipped=0 refused=0",
                          result.stdout + result.stderr)
