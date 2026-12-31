"""Compare the pixel-by-pixel paths of the pinned image view copy."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_affine_buffers import VIEW
from test_image_field_slice_views import FROM_FN_RGB_IMPLS
from test_image_projected_pixels import item_witness
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete


ORACLE = r"""
use image::{FlatSamples, GenericImage, GenericImageView, ImageError, Rgb, RgbImage};
use image::error::ParameterErrorKind;
use image::flat::SampleLayout;

// Keep the default None for to_pixel_view so copy_from calls inner_copy_from.
struct Pixels(RgbImage);
impl GenericImageView for Pixels {
    type Pixel = Rgb<u8>;
    fn dimensions(&self) -> (u32, u32) { self.0.dimensions() }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel { *self.0.get_pixel(x, y) }
}

fn main() {
    for (w, h, dx, dy, sw, sh, x, y) in [
        (4, 3, 3, 12, 2, 2, 1, 1), (4, 3, 3, 12, 4, 3, 0, 0),
        (4, 3, 3, 14, 2, 2, 2, 0), (3, 2, 4, 12, 2, 2, 1, 0),
        (3, 2, 6, 3, 3, 1, 0, 1), (4, 1, 3, 0, 2, 1, 1, 0),
        (0, 2, 3, 0, 0, 2, 0, 0), (4, 0, 3, 12, 4, 0, 0, 0),
        (4, 3, 3, 12, 0, 1, 4, 0), (4, 3, 3, 12, 3, 0, 0, 3),
        (3, 2, 3, 9, 2, 1, 2, 0), (3, 2, 4, 12, 1, 2, 0, 1),
        (4, 2, 3, 12, 1, 2, u32::MAX, 0),
    ] {
        let layout = SampleLayout { width: w, height: h, channels: 3, channel_stride: 1,
                                    width_stride: dx, height_stride: dy };
        let mut dst = FlatSamples { layout, color_hint: None, samples: vec![241u8; 45] };
        let data = (1..=sw * sh * 3).map(|v| v as u8).collect::<Vec<_>>();
        let source = Pixels(RgbImage::from_raw(sw, sh, data.clone()).unwrap());
        let mut view = dst.as_view_mut::<Rgb<u8>>().unwrap();
        let ok = match view.copy_from(&source, x, y) {
            Ok(()) => true,
            Err(ImageError::Parameter(e)) if matches!(e.kind(), ParameterErrorKind::DimensionMismatch) => false,
            other => panic!("{other:?}"),
        };
        println!("{w} {h} {dx} {dy} {sw} {sh} {x} {y} {ok}|{data:?}|{:?}", dst.samples);
    }
}
"""

COPY = "images__flat__ViewMut_Buffer__P__inner_copy_from"


def case(index, row):
    layout, src, expected = row.split("|")
    w, h, dx, dy, sw, sh, x, y, ok = layout.split()
    samples = [241] * 45
    return f"""
test "copy pixels {index}" {{
    let view = ViewMut<Vec<u8>, Rgb<u8>> {{
        inner: FlatSamples_2<Vec<u8>> {{ samples: {samples}, color_hint: .None,
            layout: SampleLayout {{ channels: 3, width: {w}, height: {h}, channel_stride: 1,
                width_stride: {dx}, height_stride: {dy} }} }},
        phantom: ()
    }}
    let src = rgb({sw}u32, {sh}u32, {src})
    let ok = match (try {COPY}<u8, Rgb<u8>, ImageBuffer<Rgb<u8>, Vec<u8>>>(mut view, src, {x}u32, {y}u32)) {{
        .Ok(_) => true,
        .Err(err) => match err.value {{
            .Parameter(e) => match e.kind {{ .DimensionMismatch => false, _ => {{ assert false }} }},
            _ => {{ assert false }}
        }}
    }}
    assert ok == {ok}
    let expected: Vec<u8> = {expected}
    assert view.inner.samples == expected
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFlatCopy(unittest.TestCase):
    def test_strided_and_dense(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pins["image-rs/image"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f"""
[package]
name = "flat-copy-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false }}
""")
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(rows), 13)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items[COPY])
            lines = ["namespace baport", FROM_FN_RGB_IMPLS, item_witness("Rgb", 3), VIEW]
            lines.extend(case(i, row) for i, row in enumerate(rows))
            test = port / "flat_copy_test.blood"
            test.write_text(complete((port / "port.blood").read_text(), "\n".join(lines)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", test.name],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=13 passed=13 failed=0 skipped=0 refused=0", result.stdout)
