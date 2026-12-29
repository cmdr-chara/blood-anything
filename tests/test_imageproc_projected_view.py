"""Check writes through projected pixel views on the pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_render_pixel import LUMA_WITNESS, RGB_WITNESS
from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_unsafe_mutable_methods import CICP, u8_vec, u32_vec


RUST = r"""
#![allow(deprecated)]
use imageproc::{
    compose::{
        flip_horizontal, flip_horizontal_mut, flip_vertical, flip_vertical_mut, overlay,
        overlay_mut, replace, replace_mut,
    },
    drawing::{flood_fill, flood_fill_mut},
    geometric_transformations::{rotate180, rotate180_mut, rotate270, rotate90, translate, Border},
    image::{GrayImage, ImageBuffer, Luma, Pixel, Rgb, RgbImage},
    seam_carving::{find_vertical_seam, remove_vertical_seam},
};

type Image<P> = ImageBuffer<P, Vec<u8>>;

fn emit<P: Pixel<Subpixel = u8>>(name: &str, img: &Image<P>) {
    println!(
        "{} {} {} {:?}",
        name,
        img.width(),
        img.height(),
        img.as_raw()
    );
}

fn check<P: Pixel<Subpixel = u8> + PartialEq>(img: &Image<P>, patch: &Image<P>, fill: P) {
    emit("input", img);
    emit("patch", patch);
    let (width, height) = img.dimensions();
    let (x, y) = (width / 2, height / 2);
    for (name, op) in [
        (
            "flip_horizontal_mut",
            flip_horizontal_mut::<P> as fn(&mut Image<P>),
        ),
        ("flip_vertical_mut", flip_vertical_mut),
        ("rotate180_mut", rotate180_mut),
    ] {
        let mut copy = img.clone();
        op(&mut copy);
        emit(name, &copy);
    }
    emit("rotate90", &rotate90(img));
    emit("rotate270", &rotate270(img));
    for (dx, dy, mode, border) in [
        (0, 0, "Wrap", Border::Wrap),
        (1, -1, "Replicate", Border::Replicate),
        (-1, 1, "Constant", Border::Constant(fill)),
        (7, 0, "Constant", Border::Constant(fill)),
        (-6, -8, "Wrap", Border::Wrap),
    ] {
        emit(&format!("translate:{dx}:{dy}:{mode}"), &translate(img, (dx, dy), border));
    }
    let mut copy = img.clone();
    replace_mut(&mut copy, patch, x, y);
    emit("replace_mut", &copy);
    let mut copy = img.clone();
    overlay_mut(&mut copy, patch, x, y);
    emit("overlay_mut", &copy);
    let mut copy = img.clone();
    flood_fill_mut(&mut copy, 0, 0, fill);
    emit("flood_fill_mut", &copy);
    if width > 1 && height > 1 {
        let seam = find_vertical_seam(img);
        println!("seam 0 0 {:?}", seam);
        emit("remove_vertical_seam", &remove_vertical_seam(img, &seam));
    }
    emit("flip_horizontal", &flip_horizontal(img));
    emit("flip_vertical", &flip_vertical(img));
    emit("rotate180", &rotate180(img));
    emit("replace", &replace(img, patch, x, y));
    emit("overlay", &overlay(img, patch, x, y));
    emit("flood_fill", &flood_fill(img, 0, 0, fill));
}

fn main() {
    let gray_patch = GrayImage::from_raw(2, 2, vec![91, 62, 53, 44]).unwrap();
    let rgb_patch = RgbImage::from_raw(2, 2, (81..93).collect()).unwrap();
    for (width, height) in [(1, 1), (2, 3), (5, 3), (4, 4), (5, 1), (1, 5)] {
        let gray = GrayImage::from_fn(width, height, |x, y| Luma([(x / 2 + 7 * y) as u8]));
        check(&gray, &gray_patch, Luma([234]));
        let rgb = RgbImage::from_fn(width, height, |x, y| {
            let v = (x / 2 + 7 * y) as u8;
            Rgb([v, v + 50, v + 100])
        });
        check(&rgb, &rgb_patch, Rgb([234, 127, 36]));
    }
}
"""


def view_witness(pixel, channels):
    writes = "\n".join(
        f"        data[start + {i}u64] = value.field0[{i}]" for i in range(channels)
    )
    reads = ", ".join(f"data[start + {i}u64]" for i in range(channels))
    return f"""
impl BaTrait_std_cmp_PartialEq for {pixel} {{
    fn eq(a: Self, b: Self) -> bool {{ a.field0 == b.field0 }}
}}
impl BaView_BaTrait_image_Pixel_from_slice_mut<u8> for {pixel} {{
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {{
        assert end <= data.len()
        assert end == start + {channels}u64
    }}
    fn get(data: [u8], start: u64, end: u64) -> Self {{
        {pixel} {{ field0: [{reads}] }}
    }}
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {{
{writes}
    }}
}}
"""


def image_value(pixel, width, height, values):
    return (
        f"Ext_image__ImageBuffer<{pixel}, Vec<u8>> {{ "
        f"width: {width}u32, height: {height}u32, _phantom: (), color: {CICP}, "
        f"data: [{u8_vec(values)}] }}"
    )


def tests_from_rust(results):
    gray = "Ext_image__Luma<u8>"
    rgb = "Ext_image__Rgb<u8>"
    tests = [
        "namespace baport", LUMA_WITNESS, RGB_WITNESS,
        view_witness(gray, 1), view_witness(rgb, 3),
    ]
    for line in results.splitlines():
        name, width, height, raw = line.split(" ", 3)
        if name == "input":
            values = json.loads(raw)
            w, h = int(width), int(height)
            pixel = gray if len(values) == w * h else rgb
            image = image_value(pixel, width, height, values)
            x, y = w // 2, h // 2
            continue
        if name == "patch":
            patch = image_value(pixel, width, height, json.loads(raw))
            continue
        if name == "seam":
            seam = json.loads(raw.removeprefix("VerticalSeam(").removesuffix(")"))
            continue
        tests.append(f'test "{name} {pixel} {w}x{h} matches Rust" {{')
        tests.append(f"    let image = {image}")
        call = f"{name}<u8, {pixel}>"
        extra = ""
        base = name.removesuffix("_mut")
        if name.startswith("translate:"):
            _, dx, dy, mode = name.split(":")
            call = f"translate<u8, {pixel}>"
            border = f"Border<{pixel}>.{mode}"
            if mode == "Constant":
                fill = [234] if pixel == gray else [234, 127, 36]
                border += f"({pixel} {{ field0: [{u8_vec(fill)}] }})"
            extra = f", ({dx}i32, {dy}i32), move {border}"
        elif base in ("replace", "overlay"):
            extra = f", {patch}, {x}u32, {y}u32"
        elif base == "flood_fill":
            fill = [234] if pixel == gray else [234, 127, 36]
            extra = f", 0u32, 0u32, move {pixel} {{ field0: [{u8_vec(fill)}] }}"
        elif name == "remove_vertical_seam":
            extra = f", VerticalSeam {{ field0: [{u32_vec(seam)}] }}"
        if name.endswith("_mut"):
            tests.append(f"    {call}(mut image{extra})")
            actual = "image"
        else:
            tests.append(f"    let result = {call}(image{extra})")
            tests.append(f"    let original: Vec<u8> = [{u8_vec(values)}]")
            tests.append("    assert image.data == original")
            actual = "result"
        tests.extend([
            f"    assert {actual}.width == {width}u32",
            f"    assert {actual}.height == {height}u32",
            f"    let expected: Vec<u8> = [{u8_vec(json.loads(raw))}]",
            f"    assert {actual}.data == expected",
            "}",
        ])
    return "\n".join(tests) + "\n"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc")
class ImageprocProjectedView(unittest.TestCase):
    def test_mutable_pixel_views_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            checkout = IMAGEPROC.resolve()
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(RUST)
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-projected-view"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            results = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            (port / "views.blood").write_text(tests_from_rust(results))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "--db", root / "check.db", "check", "--json", "--all-errors"],
                cwd=port, env=env, text=True,
            )
            self.assertTrue(json.loads(check)["ok"])
            self.assertEqual(json.loads(check)["diagnostics"], [])
            native = subprocess.check_output(
                ["blood", "--db", root / "native.db", "test", "--engine", "native", "views.blood"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("picked=234 executed=234 passed=234 failed=0 skipped=0 refused=0", native)
