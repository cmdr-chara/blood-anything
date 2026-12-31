"""Check pointwise image reads against Rayon with the pinned imageproc checkout."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, TOOLCHAIN, installed
from test_imageproc_projected_view import image_value, mutable_view
from test_imageproc_render_pixel import LUMA_WITNESS, RGB_WITNESS
from test_imageproc_unsafe_mutable_methods import u8_vec


ORACLE = r"""
use imageproc::compose::crop_parallel;
use imageproc::image::{ImageBuffer, Luma, Rgb, math::Rect};

fn main() {
    for (w, h, x, y, width, height) in [
        (0,0,0,0,0,0), (3,2,3,0,0,2), (3,2,0,2,3,0), (1,1,0,0,1,1),
        (4,3,0,0,4,3), (6,5,1,2,3,2), (5,4,3,1,2,3), (17,9,5,2,11,7),
    ] {
        for channels in [1,3] {
            let r = Rect { x, y, width, height };
            let data: Vec<u8> = (0..w*h*channels+2).map(|i| (i*37+11) as u8).collect();
            let out = if channels == 1 {
                let image = ImageBuffer::<Luma<u8>,_>::from_raw(w,h,data.clone()).unwrap();
                crop_parallel(&image, r).into_raw()
            } else {
                let image = ImageBuffer::<Rgb<u8>,_>::from_raw(w,h,data.clone()).unwrap();
                crop_parallel(&image, r).into_raw()
            };
            println!("[{channels},{w},{h},{x},{y},{width},{height},{data:?},{out:?}]");
        }
    }
}
"""

NEGATIVES = r"""
use imageproc::image::{ImageBuffer, Luma, math::Rect};
use std::sync::atomic::{AtomicU32, Ordering};
type Frame = ImageBuffer<Luma<u8>, Vec<u8>>;
pub fn effects(src: &Frame, r: Rect, count: &AtomicU32) -> Frame {
    ImageBuffer::from_par_fn(r.width, r.height, |x, y| {
        count.fetch_add(1, Ordering::SeqCst);
        *src.get_pixel(r.x + x, r.y + y)
    })
}
pub fn computed(src: &Frame, r: Rect, offset: fn() -> u32) -> Frame {
    ImageBuffer::from_par_fn(r.width, r.height, |x, y| {
        *src.get_pixel(offset() + x, r.y + y)
    })
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc")
class ParallelGrid(unittest.TestCase):
    def test_shared_pixel_reads(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "port"
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "src/lib.rs").write_text(NEGATIVES)
            manifest = root / "Cargo.toml"
            manifest.write_text(f"""
[package]
name = "parallel-grid"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC.resolve()))}, default-features = false, features = ["rayon"] }}
""")
            rows = subprocess.check_output(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True)
            rejected = root / "rejected"
            subprocess.run([*CLI, manifest, rejected], check=True, stdout=subprocess.DEVNULL)
            items = json.loads((rejected / "translation.json").read_text())["functions"]
            self.assertEqual({f["name"] for f in items if f["todo"]}, {"effects", "computed"})
            subprocess.run([*CLI, IMAGEPROC / "Cargo.toml", out], check=True, stdout=subprocess.DEVNULL)
            items = json.loads((out / "translation.json").read_text())["functions"]
            self.assertIsNone(next(f for f in items if f["rust"] == "compose::crop_parallel")["todo"])
            gray, rgb = "Ext_image__Luma<u8>", "Ext_image__Rgb<u8>"
            tests = ["namespace baport", LUMA_WITNESS, RGB_WITNESS,
                     mutable_view(gray, 1, "u8"), mutable_view(rgb, 3, "u8")]
            for i, line in enumerate(rows.splitlines()):
                c, w, h, x, y, width, height, data, expected = json.loads(line)
                pixel = gray if c == 1 else rgb
                tests.append(f"""
test "projected crop {i}" {{
    let input = {image_value(pixel, w, h, data)}
    let r = Ext_image__math__Rect {{ x: {x}u32, y: {y}u32, width: {width}u32, height: {height}u32 }}
    let out = crop_parallel<u8, {pixel}>(input, r)
    let expected: Vec<u8> = [{u8_vec(expected)}]
    assert out.width == {width} && out.height == {height}
    assert out.data == expected
}}
""")
            (out / "crop_test.blood").write_text("\n".join(tests))
            run = subprocess.run(["blood", "test", "--engine", "native"], cwd=out, text=True, capture_output=True)
            self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[:2000])
            self.assertIn("executed=16 passed=16", run.stdout + run.stderr)
