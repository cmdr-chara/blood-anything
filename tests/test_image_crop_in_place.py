"""Compare the entire storage, including the hidden tail after a crop."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_field_slice_views import FROM_FN_RGB_IMPLS, NATIVE
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use image::{ImageBuffer, Luma, Rgb, math::Rect};

fn main() {
    for (x, y, width, height) in [
        (0, 0, 5, 4), (1, 0, 4, 3), (2, 1, 2, 3), (3, 2, 99, 99),
        (5, 0, 1, 1), (9, 9, 2, 2), (1, 1, 0, 2), (2, 1, 2, 0),
        (0, 0, u32::MAX, u32::MAX), (u32::MAX, 1, 1, 1),
    ] {
        let rect = Rect { x, y, width, height };
        macro_rules! crop {
            ($pixel:ident, $channels:expr) => {{
                let data: Vec<u8> = (1..=20 * $channels + 3).collect();
                let mut image = ImageBuffer::<$pixel<u8>, _>::from_raw(5, 4, data.clone()).unwrap();
                image.crop_in_place(rect);
                println!("{} {x} {y} {width} {height} {} {}|{:?}|{:?}",
                    stringify!($pixel), image.width(), image.height(), data, image.into_raw());
            }};
        }
        crop!(Luma, 1);
        crop!(Rgb, 3);
    }
}
"""

NEGATIVE = r"""
use std::ops::DerefMut;
pub trait Extent { fn measure(&self) -> (u32, u32); }
pub struct Canvas<T, C> { pub cols: u32, pub rows: u32, pub marker: T, pub samples: C }
#[derive(Clone, Copy)]
pub struct Offset(pub u32);
impl Offset {
    fn limit(&self, src: &impl Extent) -> u32 {
        self.0.min(src.measure().0)
    }
}
impl<T, C> Extent for Canvas<T, C> {
    fn measure(&self) -> (u32, u32) {
        assert!(self.cols > 0);
        (self.cols, self.rows)
    }
}
fn overwrite<T: Copy>(slice: &mut [T], x: T) { slice[0] = x; }
impl<T: Copy, C: DerefMut<Target=[T]>> Canvas<T, C> {
    pub fn paint(&mut self, offset: Offset) {
        self.rows = offset.limit(self);
        overwrite(&mut self.samples, self.marker);
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageCropInPlace(unittest.TestCase):
    def test_crop_matches_pinned_rust(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pins["image-rs/image"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(
                '[package]\nname="crop-oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nimage={{path="{IMAGE.resolve().as_posix()}",default-features=false}}\n'
            )
            expected = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(expected), 20)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            lines = [NATIVE.split('\ntest "', 1)[0], FROM_FN_RGB_IMPLS]
            function = "images__buffer__ImageBuffer_P__Container__crop_in_place"
            for i, case in enumerate(expected):
                fields, data, result = case.split("|")
                pixel, x, y, w, h, width, height = fields.split()
                for mode, call in (
                    ("generic", f"{function}<u8, {pixel}<u8>>"),
                    ("concrete", f"{function}__color__{pixel}_u8__std__vec__Vec_u8_"),
                ):
                    lines.append(f"""
test "crop {mode} {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<{pixel}<u8>, Vec<u8>> {{
        width: 5, height: 4, _phantom: (), color: rgb, data: {data}
    }}
    {call}(mut img, Rect {{ x: {x}u32, y: {y}u32, width: {w}u32, height: {h}u32 }})
    assert img.width == {width}u32
    assert img.height == {height}u32
    let output: Vec<u8> = {result}
    assert img.data == output
}}""")
            test = port / "crop_test.blood"
            test.write_text(complete((port / "port.blood").read_text(), "\n".join(lines) + "\n"))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "crop.db", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=40 passed=40 failed=0 skipped=0 refused=0", run.stdout)

    def test_query_requires_one_pure_read(self):
        pure = NEGATIVE.replace("assert!(self.cols > 0);", "")
        repeated = pure.replace("self.0.min(src.measure().0)", "src.measure().0 + src.measure().1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "canvas.rs"
            for label, code in (("pure", pure), ("panic", NEGATIVE), ("twice", repeated)):
                source.write_text(code)
                port = root / label
                subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL,
                               env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
                report = json.loads((port / "translation.json").read_text())
                paint = next(f for f in report["functions"] if f["rust"].endswith("::paint"))
                self.assertEqual(paint["todo"], None)
                self.assertEqual("baFieldRead_" in (port / "port.blood").read_text(), label == "pure")
                subprocess.run(["blood", "check", "--db", root / f"{label}.db"], cwd=port,
                               check=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
