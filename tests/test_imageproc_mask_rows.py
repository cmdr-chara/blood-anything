"""Grouped mask rows over the full backing slice of an image."""

import ast
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import IMAGEPROC, installed
from test_key_table import native, translate


def project(root, dependency=""):
    (root / "src").mkdir()
    (root / "Cargo.toml").write_text(f"""
[package]
name = "mask_rows"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ version = "=0.25.9", default-features = false }}
itertools = "=0.15.0"
{dependency}
""")


def mask_source():
    src = (IMAGEPROC / "src/morphology.rs").read_text()
    start = src.index("fn mask_reduce<")
    step = src[start:src.index("\n}", start) + 2]
    start = src.index("macro_rules! lines")
    return src[start:src.index("\n}", start) + 2], step


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class MaskRows(unittest.TestCase):
    def test_native_morphology(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            checkout = IMAGEPROC.resolve()
            project(root, f'imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}')
            # The public operations all commute. Use a copy of the private
            # Rust helper with a noncommutative callback to expose reordering.
            lines, step = mask_source()
            helper = lines + "\n" + step.replace("mask: &Mask", "mask: &Probe")
            (root / "src/main.rs").write_text(helper + """
use image::{GrayImage, Luma};
use itertools::Itertools;
struct Probe { elements: Vec<imageproc::point::Point<i16>> }
use imageproc::morphology::*;
fn main() {
    for (w,h) in [(0,2), (3,0), (1,1), (2,4), (5,3)] {
        let data = (0..w*h).map(|i| ((i * 73 + 19) % 256) as u8).collect();
        let image = GrayImage::from_raw(w,h,data).unwrap();
        for (cx,cy,on) in [(0,0,vec![]), (1,1,vec![4]), (0,0,vec![0,2,4,5,8]),
                           (1,1,vec![0,2,3,7]), (3,2,vec![0,2,3,5,8]), (200,100,vec![2])] {
            if w == 0 && !on.is_empty() { continue; }
            let mut kernel = GrayImage::new(3,3);
            let mut points = Vec::new();
            for index in on {
                kernel.as_mut()[index] = 1;
                points.push(((index%3) as i16 - cx as i16, (index/3) as i16 - cy as i16));
            }
            let mask = Mask::from_image(&kernel, cx, cy);
            print!("{w}|{h}|{:?}|{points:?}", image.as_raw());
            for op in [grayscale_dilate, grayscale_erode, grayscale_open, grayscale_close] {
                let out = op(&image, &mask);
                assert_eq!(out.dimensions(), (w,h));
                print!("|{:?}", out.as_raw());
            }
            let elements = points.iter().map(|&(x,y)| imageproc::point::Point::new(x,y)).collect();
            let custom = mask_reduce(&image, &Probe { elements }, 19, |x, y| x.wrapping_sub(y));
            println!("|{:?}", custom.as_raw());
        }
    }
    assert!(std::panic::catch_unwind(|| grayscale_dilate(&GrayImage::new(0,2), &Mask::square(0))).is_err());
}
""")
            rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True).splitlines()
            self.assertEqual(len(rows), 25)
            port = root / "port"
            report = translate(checkout / "Cargo.toml", port)
            names = ["grayscale_dilate", "grayscale_erode", "grayscale_open", "grayscale_close"]
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ["mask_reduce", *names]:
                self.assertIsNone(todo[name])
            tests = ""
            for i, row in enumerate(rows):
                w, h, data, points, *results = map(ast.literal_eval, row.split("|"))
                items = ", ".join(f"Point<i16> {{ x: {x}, y: {y} }}" for x, y in points)
                tests += f"""
test "grayscale offsets {i}" {{
    let image = gray_bench_image({w}u32, {h}u32)
    image.data = {data}
    let mask = Mask {{ elements: [{items}] }}
"""
                custom = results.pop()
                for n, (op, expected) in enumerate(zip(names, results, strict=True)):
                    tests += f"""    let got{n} = {op}(image, mask)
    assert got{n}.width == {w}u32 && got{n}.height == {h}u32
    let expected{n}: Vec<u8> = {expected}
    assert got{n}.data == expected{n}
"""
                tests += f"""    let ordered = mask_reduce(image, mask, 19u8, {{ (x: u8, y: u8) -> u8 =>
        if x >= y {{ x - y }} else {{ (255u8 - y) + x + 1u8 }}
    }})
    let target: Vec<u8> = {custom}
    assert ordered.data == target
}}
"""
            native(self, port, tests, len(rows))
            (port / "zero_width.blood").write_text("""
namespace baport
test "nonempty mask cannot chunk by zero" {
    let image = gray_bench_image(0u32, 2u32)
    let mask = Mask { elements: [Point<i16> { x: 0, y: 0 }] }
    let out = grayscale_dilate(image, mask)
    assert out.data.len() == 0
}
""")
            trap = subprocess.run(
                ["blood", "test", "zero_width.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("failed=1", trap.stdout + trap.stderr)

    def test_shift_and_argument_order_are_proved(self):
        lines, step = mask_source()
        # Isolate the iterator proof from cross-crate MIR availability
        # for the image constructor, which the integration test covers.
        step = step.replace("neutral: u8,", "mut result: GrayImage,")
        step = step[:step.index("    let mut result =")] + step[step.index("    for (y,"):]
        crate = """
use image::GrayImage;
use itertools::Itertools;
pub struct Point { x: i16, y: i16 }
pub struct Mask { elements: Vec<Point> }
""" + lines
        for name, old, new in [
            ("valid", "mask_reduce", "valid"),
            ("swapped", "operator(input, *output)", "operator(*output, input)"),
            ("wrong_shift", "(-x).try_into()", "x.try_into()"),
            ("wrong_axis", "image.width() as usize", "image.height() as usize"),
            ("extra", "*output = operator", "operator(0, 0); *output = operator"),
        ]:
            self.assertIn(old, step)
            crate += "\npub " + step.replace(old, new).replace("mask_reduce", name)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project(root)
            (root / "src/lib.rs").write_text(crate)
            report = translate(root / "Cargo.toml", root / "port")
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["valid"])
            for name in ("swapped", "wrong_shift", "wrong_axis", "extra"):
                self.assertTrue(items[name])
