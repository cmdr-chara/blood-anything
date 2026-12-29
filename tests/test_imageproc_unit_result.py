"""Exercise a direct Result<(), E>::unwrap and its concrete MIR substitutions."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_histogram import WITNESS
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_projected_view import mutable_view


# Append helpers only to a temporary copy. The calls force rustc to select
# concrete instances of the same draw_cross and copy_from used in the crate.
PROBES = r"""
/// Concrete drawing caller.
pub fn oracle_cross(img: &Tiny, x: i32, y: i32) -> image::GrayImage {
    drawing::draw_cross(img, image::Luma([97]), x, y)
}
/// Expose both dimension errors by varying the copy offset.
pub fn checked_copy<I: image::GenericImage>(
    src: &I,
    x: u32,
    y: u32,
) -> definitions::Image<I::Pixel> {
    use image::GenericImage;
    let mut out = definitions::Image::new(src.width(), src.height());
    out.copy_from(src, x, y).unwrap();
    out
}
/// Concrete copy caller.
pub fn oracle_copy(img: &Tiny, x: u32, y: u32) -> image::GrayImage {
    checked_copy(img, x, y)
}
/// Fixed storage.
#[derive(Clone, Copy)]
pub struct Tiny {
    width: u32,
    height: u32,
    data: [image::Luma<u8>; 9],
}
impl Tiny {
    /// Distinct intensities make transpositions and missed writes visible.
    pub fn sample(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: std::array::from_fn(|i| image::Luma([i as u8 + 1])),
        }
    }
}
impl image::GenericImageView for Tiny {
    type Pixel = image::Luma<u8>;
    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        self.data[(y * self.width + x) as usize]
    }
}
impl image::GenericImage for Tiny {
    fn get_pixel_mut(&mut self, x: u32, y: u32) -> &mut Self::Pixel {
        &mut self.data[(y * self.width + x) as usize]
    }
    fn put_pixel(&mut self, x: u32, y: u32, p: Self::Pixel) {
        self.data[(y * self.width + x) as usize] = p;
    }
    fn blend_pixel(&mut self, x: u32, y: u32, p: Self::Pixel) {
        self.put_pixel(x, y, p);
    }
}
fn mark(trace: &mut u32, n: u32) -> u32 {
    *trace = *trace * 10 + n;
    0
}
/// Test argument order.
pub fn ordered(src: &Tiny, trace: &mut u32) -> [image::GrayImage; 1] {
    use image::GenericImage;
    let mut dst = [image::GrayImage::new(src.width, src.height)];
    dst[mark(trace, 1) as usize]
        .copy_from(
            {
                mark(trace, 2);
                src
            },
            mark(trace, 3),
            mark(trace, 4),
        )
        .unwrap();
    mark(trace, 5);
    dst
}
"""

ORACLE = r"""
use imageproc::{
    Tiny, checked_copy,
    drawing::draw_cross,
    image::{GrayImage, Luma},
    oracle_copy, oracle_cross, ordered,
};
use std::panic::catch_unwind;

fn main() {
    for (w, h, x, y) in [
        (3, 3, 1, 1),
        (3, 2, 0, 0),
        (2, 3, -1, 2),
        (3, 1, 3, 0),
        (1, 1, 0, 0),
        (0, 3, 1, 1),
        (2, 0, 0, 0),
        (3, 3, 20, -4),
    ] {
        let input = Tiny::sample(w, h);
        let raw: Vec<u8> = (1..=w * h).map(|v| v as u8).collect();
        let gray = GrayImage::from_vec(w, h, raw.clone()).unwrap();
        let expected = draw_cross(&gray, Luma([97]), x, y);
        assert_eq!(oracle_cross(&input, x, y), expected);
        assert_eq!(oracle_copy(&input, 0, 0), gray);
        let mut trace = 0;
        assert_eq!(ordered(&input, &mut trace)[0], gray);
        assert_eq!(trace, 12345);
        println!("{w} {h} {x} {y} {trace} {:?}", expected.as_raw());
    }
    let input = Tiny::sample(3, 3);
    for (x, y) in [(1, 0), (0, 1)] {
        assert!(catch_unwind(|| checked_copy(&input, x, y)).is_err());
        assert!(catch_unwind(|| oracle_copy(&input, x, y)).is_err());
    }
    assert!(catch_unwind(|| oracle_cross(&input, i32::MAX, 1)).is_err());
}
"""

VIEW = """
impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for Tiny {
    fn dimensions(src: Tiny) -> (u32, u32) { (src.width, src.height) }
    fn get_pixel(src: Tiny, move x: u32, move y: u32) -> Ext_image__Luma<u8> {
        assert x < src.width && y < src.height
        Tiny_get_pixel(src, x, y)
    }
    fn height(src: Tiny) -> u32 { src.height }
    fn width(src: Tiny) -> u32 { src.width }
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
    fn pixel_black() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [0u8] } }
    fn pixel_blend(mut dst: Ext_image__Luma<u8>, src: Ext_image__Luma<u8>) -> () { dst = src }
    fn pixel_eq(a: Ext_image__Luma<u8>, b: Ext_image__Luma<u8>) -> bool { a.field0[0] == b.field0[0] }
    fn pixel_white() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [255u8] } }
    fn unsafe_get_pixel(src: Tiny, move x: u32, move y: u32) -> Ext_image__Luma<u8> {
        BaTrait_image_GenericImageView.get_pixel(src, move x, move y)
    }
}
"""

PIXEL = "Ext_image__Luma<u8>"
ARGS = f"<{PIXEL}, Tiny, u8>"


def sample(width, height):
    pixels = ", ".join(f"{PIXEL} {{ field0: [{i}] }}" for i in range(1, 10))
    return f"Tiny {{ width: {width}, height: {height}, data: [{pixels}] }}"


def cross_case(row):
    w, h, x, y, trace, data = row.split(" ", 5)
    raw = list(range(1, int(w) * int(h) + 1))
    return f"""
test "draw {w}x{h} at {x} {y}" {{
    let src = {sample(w, h)}
    let expected: Vec<u8> = {data}
    let original: Vec<u8> = {raw}
    let direct = draw_cross{ARGS}(src, move {PIXEL} {{ field0: [97] }}, {x}, {y})
    let concrete = draw_cross__Tiny(src, {PIXEL} {{ field0: [97] }}, {x}, {y})
    let via = oracle_cross(src, {x}, {y})
    assert direct.width == {w} && direct.height == {h}
    assert concrete.width == {w} && concrete.height == {h}
    assert direct.data == expected && concrete.data == expected && via.data == expected
    let copy = checked_copy{ARGS}(src, 0, 0)
    let specialized = oracle_copy(src, 0, 0)
    assert copy.data == original && specialized.data == original
    let trace = 0u32
    let outputs = ordered(src, mut trace)
    assert trace == {trace} && outputs[0].data == original
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc checkout")
class ImageprocUnitResult(unittest.TestCase):
    def test_direct_and_specialized_unwrap(self):
        checkout = IMAGEPROC.resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/imageproc"]
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pin)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(checkout / "src", root / "src")
            for name in ("Cargo.toml", "README.md", "Cargo.lock"):
                if (checkout / name).exists():
                    shutil.copy(checkout / name, root / name)
            # imageproc uses a semver range. Match the dependency used by
            # the pinned benchmark even when the checkout has no lock file.
            manifest = root / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('version = "0.25.8"', 'version = "=0.25.9"'))
            with (root / "src/lib.rs").open("a") as f:
                f.write(PROBES)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, manifest, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("checked_copy", "draw_cross", "checked_copy__Tiny", "draw_cross__Tiny",
                         "oracle_cross", "oracle_copy", "ordered"):
                self.assertIsNone(items[name], name)

            (root / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, env=env,
                                  capture_output=True)
            self.assertEqual(rust.returncode, 0, rust.stderr[-2000:])
            self.assertEqual(rust.stderr.count("DimensionMismatch"), 4, rust.stderr[-1500:])
            self.assertIn("attempt to add with overflow", rust.stderr)
            rows = rust.stdout.splitlines()
            self.assertEqual(len(rows), 8)
            # Blood also selects tests that depend on impls in the
            # selected file. Keep both suites separate from the witnesses.
            (port / "witnesses.blood").write_text(
                "namespace baport\n" + VIEW + WITNESS + mutable_view(PIXEL, 1, "u8")
            )
            (port / "ok.blood").write_text("namespace baport\n" + "".join(map(cross_case, rows)))
            negative = "namespace baport\n"
            for call in (f"checked_copy{ARGS}", "oracle_copy"):
                for x, y in [(1, 0), (0, 1)]:
                    negative += f"""
test "reject {call} {x} {y}" {{
    let result = {call}({sample(3, 3)}, {x}, {y})
    assert result.width == 3
}}
"""
            negative += f"""
test "reject overflow" {{
    let result = oracle_cross({sample(3, 3)}, 2147483647, 1)
    assert result.width == 3
}}
"""
            (port / "negative.blood").write_text(negative)
            checked = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                                     cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            for name, rc, passed, failed in [("ok", 0, 8, 0), ("negative", 1, 0, 5)]:
                run = subprocess.run(["blood", "test", name + ".blood", "--engine", "native",
                                      "--db", root / name], cwd=port, env=env, text=True,
                                     capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, rc, output[-3000:])
                self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                              "skipped=0 refused=0", output)
            # Require the trap to come from the unwrap itself, even if a
            # different bounds check in the same function would also fail.
            lines = (port / "port.blood").read_text().splitlines()
            traps = re.findall(r"assertion_failed in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:(\d+)", output)
            self.assertCountEqual([name for name, _ in traps],
                                  ["checked_copy"] * 2 + ["checked_copy__Tiny"] * 2 + ["draw_cross__Tiny"])
            for name, lineno in traps:
                if name.startswith("checked_copy"):
                    self.assertEqual(lines[int(lineno) - 1].strip(), "assert baSucceeded")


if __name__ == "__main__":
    unittest.main()
