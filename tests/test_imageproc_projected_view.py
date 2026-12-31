"""Check writes through projected pixel views on the pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_render_pixel import LUMA_WITNESS, RGB_WITNESS
from test_imageproc_compute_intensity import WITNESSES
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_unsafe_mutable_methods import CICP, u8_vec, u32_vec


RUST = r"""
#![allow(deprecated)]
use imageproc::{
    compose::{
        flip_horizontal, flip_horizontal_mut, flip_vertical, flip_vertical_mut, overlay,
        overlay_mut, replace, replace_mut,
    },
    drawing::{flood_fill, flood_fill_mut},
    filter::{filter, filter_clamped, gaussian_blur_f32, horizontal_filter, laplacian_filter,
             median_filter, separable_filter, separable_filter_equal, sharpen3x3, sharpen_gaussian,
             vertical_filter},
    geometric_transformations::{rotate180, rotate180_mut, rotate270, rotate90, translate, Border},
    gradients::{horizontal_prewitt, horizontal_scharr, horizontal_sobel,
                vertical_prewitt, vertical_scharr, vertical_sobel},
    image::{GrayImage, ImageBuffer, Luma, Pixel, Rgb, RgbImage},
    integral_image::{integral_image, integral_squared_image},
    kernel::Kernel,
    map::WithChannel,
    seam_carving::{find_vertical_seam, remove_vertical_seam},
};

type Image<P> = ImageBuffer<P, Vec<u8>>;

fn emit<P: Pixel>(name: &str, img: &ImageBuffer<P, Vec<P::Subpixel>>)
where
    P::Subpixel: std::fmt::Debug,
{
    println!(
        "{} {} {} {:?}",
        name,
        img.width(),
        img.height(),
        img.as_raw()
    );
}

fn check<P>(img: &Image<P>, patch: &Image<P>, fill: P)
where
    P: Pixel<Subpixel = u8> + WithChannel<u8, Pixel = P> + WithChannel<u32> + PartialEq,
{
    emit("input", img);
    let weights = [0.25f32, -0.5, 0.75, 1.0];
    let mut calls = 0u32;
    let filtered: Image<P> = filter(img, Kernel::new(&weights, 2, 2), |v| {
        calls += 1;
        (v + (calls % 19) as f32) as u8
    });
    assert_eq!(calls as usize, img.as_raw().len());
    emit("filter", &filtered);
    let clamped: Image<P> = filter_clamped::<P, f32, u8>(img, Kernel::new(&weights, 2, 2));
    emit("filter_clamped", &clamped);
    emit("median_filter", &median_filter(img, 2, 1));
    emit("integral_image", &integral_image::<P, u32>(img));
    emit("integral_squared_image", &integral_squared_image::<P, u32>(img));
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
    if let Some(case) = std::env::args().nth(1) {
        if case == "callback" {
            let gray = GrayImage::from_raw(3, 1, vec![7, 11, 13]).unwrap();
            let mut calls = 0;
            let _: GrayImage = filter(&gray, Kernel::new(&[1.0f32], 1, 1), |v| {
                calls += 1;
                assert!(calls != 2 || v != 11.0, "second callback");
                v as u8
            });
            return;
        }
        let gray = GrayImage::new(0, 0);
        let _ = separable_filter(&gray, &[], &[0.0f32, 1.0, -2.0, 0.5]);
        return;
    }
    let gray_patch = GrayImage::from_raw(2, 2, vec![91, 62, 53, 44]).unwrap();
    let rgb_patch = RgbImage::from_raw(2, 2, (81..93).collect()).unwrap();
    for (width, height) in [(1, 1), (2, 3), (5, 3), (4, 4), (5, 1), (1, 5)] {
        let gray = GrayImage::from_fn(width, height, |x, y| Luma([(x / 2 + 7 * y) as u8]));
        check(&gray, &gray_patch, Luma([234]));
        let k = [0.25f32, 0.5, 0.25];
        let v = [-1.0f32, 0.0, 1.0];
        emit("horizontal_filter", &horizontal_filter(&gray, &k));
        emit("vertical_filter", &vertical_filter(&gray, &k));
        emit("separable_filter", &separable_filter(&gray, &k, &v));
        emit("separable_filter_equal", &separable_filter_equal(&gray, &k));
        emit("gaussian_blur_f32", &gaussian_blur_f32(&gray, 1.0));
        emit("sharpen3x3", &sharpen3x3(&gray));
        emit("sharpen_gaussian", &sharpen_gaussian(&gray, 1.25, 1.5));
        emit("laplacian_filter", &laplacian_filter(&gray));
        emit("horizontal_prewitt", &horizontal_prewitt(&gray));
        emit("vertical_prewitt", &vertical_prewitt(&gray));
        emit("horizontal_scharr", &horizontal_scharr(&gray));
        emit("vertical_scharr", &vertical_scharr(&gray));
        emit("horizontal_sobel", &horizontal_sobel(&gray));
        emit("vertical_sobel", &vertical_sobel(&gray));
        let rgb = RgbImage::from_fn(width, height, |x, y| {
            let v = (x / 2 + 7 * y) as u8;
            Rgb([v, v + 50, v + 100])
        });
        check(&rgb, &rgb_patch, Rgb([234, 127, 36]));
    }
}
"""


FILTER_WITNESSES = """
impl BaTrait_std_convert_From<u8> for u32 {
    fn from_T(move value: u8) -> Self { value.to_u32() }
}
impl BaTrait_num_Zero for u32 {
    fn zero() -> Self { 0u32 }
}
impl BaTrait_std_convert_Into<f32> for u8 {
    fn into_T(move x: Self) -> f32 { x.to_f32() }
}
impl BaTrait_definitions_Clamp<f32> for u8 {
    fn clamp_T(move x: f32) -> Self {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else { 255u8 }
    }
}
"""


def view_witness(pixel, channels):
    reads = ", ".join(f"p.field0[{i}]" for i in range(channels))
    return f"""
impl BaTrait_map_WithChannel<u8, {pixel}> for {pixel} {{
    fn pixel_CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
}}
impl BaOwned_BaTrait_image_Pixel_channels<u8> for {pixel} {{
    fn snapshot(p: Self) -> Vec<u8> {{ [{reads}] }}
}}
impl BaTrait_std_cmp_PartialEq for {pixel} {{
    fn eq(a: Self, b: Self) -> bool {{ a.field0 == b.field0 }}
    fn ne(a: Self, b: Self) -> bool {{ a.field0 != b.field0 }}
}}
""" + mutable_view(pixel, channels, "u8")


def mutable_view(pixel, channels, channel):
    writes = "\n".join(
        f"        data[start + {i}u64] = value.field0[{i}]" for i in range(channels)
    )
    reads = ", ".join(f"data[start + {i}u64]" for i in range(channels))
    return f"""
impl BaView_BaTrait_image_Pixel_from_slice_mut_BaTrait_image_Pixel_channels_mut<{channel}> for {pixel} {{
    fn reborrow(mut data: [{channel}], range: (u64, u64), tag: Option<Self>) -> (u64, u64) {{
        assert range.1 == range.0 + {channels}u64 && range.1 <= data.len()
        range
    }}
}}
impl BaView_BaTrait_image_Pixel_from_slice_mut<{channel}> for {pixel} {{
    fn prepare(mut data: [{channel}], start: u64, end: u64, tag: Option<Self>) -> () {{
        assert end <= data.len()
        assert end == start + {channels}u64
    }}
    fn get(data: [{channel}], start: u64, end: u64) -> Self {{
        {pixel} {{ field0: [{reads}] }}
    }}
    fn put(mut data: [{channel}], start: u64, end: u64, move value: Self) -> () {{
{writes}
    }}
}}
"""


def integral_witness(pixel, channels):
    output = pixel.replace("<u8>", "<u32>")
    alpha = "p.field0[3]" if channels == 4 else "4294967295u32"
    rgba = ", ".join(f"p.field0[{i}]" for i in ([0] * 3 if channels == 1 else range(3))) + ", " + alpha
    reads = ", ".join(f"data[{i}]" for i in range(channels))
    # Trap if the integral calculation starts using unrelated pixel operations.
    return f"""
impl BaTrait_map_WithChannel<u32, {output}> for {pixel} {{
    fn pixel_CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
}}
impl BaIndex_BaTrait_image_Pixel_channels<u32> for {output} {{
    fn get(p: Self, at: u64) -> u32 {{ p.field0[at] }}
}}
impl BaTrait_std_clone_Clone for {output} {{
    fn clone_from(mut dst: Self, src: Self) -> () {{ dst = src }}
    fn clone_op(p: Self) -> Self {{ p }}
}}
impl BaTrait_image_Pixel<u32> for {output} {{
    fn CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
    fn channels(p: Self) -> [u32] {{ p.field0[..] }}
    fn from_slice(data: [u32]) -> Self {{
        assert data.len() == {channels}
        {output} {{ field0: [{reads}] }}
    }}
    fn subpixel_zero() -> u32 {{ 0u32 }}
    fn blend(mut dst: Self, src: Self) -> () {{ assert false }}
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {{ assert false }}
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u32, move u32) -> u32) -> Self {{ assert false }}
    fn subpixel_as__P_Subpixel(move x: f32) -> u32 {{ assert false }}
    fn subpixel_clamp_f32(move x: f32) -> u32 {{ assert false }}
    fn subpixel_from_P_Subpixel(move x: u32) -> f32 {{ assert false }}
    fn subpixel_into_f32(move x: u32) -> f32 {{ assert false }}
    fn subpixel_into_f64(move x: u32) -> f64 {{ x.to_f64() }}
    fn subpixel_max_value() -> u32 {{ 4294967295u32 }}
    fn to_rgba(p: Self) -> Ext_image__Rgba<u32> {{
        Ext_image__Rgba<u32> {{ field0: [{rgba}] }}
    }}
    fn to_luma(p: Self) -> Ext_image__Luma<u32> {{ assert false }}
}}
""" + mutable_view(output, channels, "u32")


def image_value(pixel, width, height, values):
    return (
        f"Ext_image__ImageBuffer<{pixel}, Vec<u8>> {{ "
        f"width: {width}u32, height: {height}u32, _phantom: (), color: {CICP}, "
        f"data: [{u8_vec(values)}] }}"
    )


def tests_from_rust(results, *, integral=False):
    gray = "Ext_image__Luma<u8>"
    rgb = "Ext_image__Rgb<u8>"
    witness = integral_witness if integral else view_witness
    tests = ["namespace baport", LUMA_WITNESS, RGB_WITNESS,
             witness(gray, 1), witness(rgb, 3), FILTER_WITNESSES]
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
        if integral != (name in ("integral_image", "integral_squared_image")):
            continue
        tests.append(f'test "{name} {pixel} {w}x{h} matches Rust" {{')
        tests.append(f"    let image = {image}")
        call = f"{name}<u8, {pixel}>"
        channel = "u8"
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
        elif name in ("horizontal_filter", "vertical_filter", "separable_filter", "separable_filter_equal"):
            tests.append("    let k: Vec<f32> = [0.25f32, 0.5f32, 0.25f32]")
            call = f"{name}<u8, {pixel}, f32>"
            extra = ", k"
            if name == "separable_filter":
                tests.append("    let v: Vec<f32> = [-1.0f32, 0.0f32, 1.0f32]")
                extra += ", v"
        elif name == "gaussian_blur_f32":
            extra = ", 1.0f32"
        elif name == "sharpen3x3":
            call = name
        elif name == "sharpen_gaussian":
            call = name
            extra = ", 1.25f32, 1.5f32"
        elif integral:
            output = pixel.replace("<u8>", "<u32>")
            call = f"{name}<{output}, {pixel}, u32>"
            channel = "u32"
        elif name == "median_filter":
            call = f"median_filter<{pixel}>"
            extra = ", 2u32, 1u32"
        elif name == "laplacian_filter" or name.endswith(("_prewitt", "_scharr", "_sobel")):
            call = name
            channel = "i16"
        elif name in ("filter", "filter_clamped"):
            tests.extend([
                "    let weights: Vec<f32> = [0.25f32, -0.5f32, 0.75f32, 1.0f32]",
                "    let k = kernel__Kernel__a__K__new<f32>(weights, 2u32, 2u32)",
            ])
            if name == "filter_clamped":
                call = f"filter_clamped<{pixel}, u8, {pixel}, f32, u8>"
                extra = ", move k"
            else:
                tests.append("    let calls = 0u32")
                call = f"filter<u8, {pixel}, f32, u8, {pixel}>"
                extra = """, move k, { v =>
        calls = calls + 1u32
        BaTrait_definitions_Clamp.clamp_T<u8>(move (v + (calls % 19u32).to_f32()))
    }"""
        if name.endswith("_mut"):
            tests.append(f"    {call}(mut image{extra})")
            actual = "image"
        else:
            expression = f"{call}(image{extra})"
            if name in ("gaussian_blur_f32", "sharpen_gaussian"):
                expression = f"provide {{ BaFfi }} {{ {expression} }}"
            tests.append(f"    let result = {expression}")
            if name == "filter":
                tests.append(f"    assert calls == {len(values)}u32")
            tests.append(f"    let original: Vec<u8> = [{u8_vec(values)}]")
            tests.append("    assert image.data == original")
            actual = "result"
        expected = ", ".join(f"{value}{channel}" for value in json.loads(raw))
        tests.extend([
            f"    assert {actual}.width == {width}u32",
            f"    assert {actual}.height == {height}u32",
            f"    let expected: Vec<{channel}> = [{expected}]",
            f"    assert {actual}.data == expected",
        ])
        if integral and pixel == gray:
            instance = ("integral_image__image__Luma_u8__u32(image)" if name == "integral_image"
                        else "integral_image_impl__image__Luma_u8__u32(image, true)")
            tests.extend([
                f"    let specialized = {instance}",
                "    assert specialized.width == result.width && specialized.height == result.height",
                "    assert specialized.data == expected",
                "    assert image.data == original",
            ])
        tests.append("}")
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
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            # Blood selects impls by Self, so the two WithChannel output
            # types for each input pixel need independent databases.
            for integral, count in [(True, 24), (False, 354)]:
                (port / "views.blood").write_text(tests_from_rust(results, integral=integral))
                check = subprocess.run(
                    ["blood", "--db", root / f"check-{count}.db", "check", "--json", "--all-errors"],
                    cwd=port, env=env, text=True, capture_output=True,
                )
                self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
                self.assertTrue(json.loads(check.stdout)["ok"])
                self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
                native = subprocess.run(
                    ["blood", "--db", root / f"native-{count}.db", "test", "--engine", "native", "views.blood"],
                    cwd=port, env=env, text=True, capture_output=True,
                )
                self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
                self.assertIn(
                    f"listed=0 picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0",
                    native.stdout,
                )

            rust = subprocess.run(
                ["cargo", "run", "--quiet", "--", "callback"], cwd=root, text=True, capture_output=True,
            )
            self.assertNotEqual(rust.returncode, 0)
            self.assertIn("second callback", rust.stderr)
            pixel = "Ext_image__Luma<u8>"
            (port / "callback_test.blood").write_text(f"""namespace baport
test "trap at the second callback" {{
    let src = {image_value(pixel, 3, 1, [7, 11, 13])}
    let weights: Vec<f32> = [1.0f32]
    let k = kernel__Kernel__a__K__new<f32>(weights, 1u32, 1u32)
    let calls = 0u32
    let result = filter<u8, {pixel}, f32, u8, {pixel}>(src, move k, {{ v =>
        calls = calls + 1u32
        assert calls != 2u32 || v != 11.0f32
        v.to_u8()
    }})
    assert result.width == 3
}}
""")
            trap = subprocess.run(
                ["blood", "--db", root / "callback.db", "test", "--engine", "native", "callback_test.blood"],
                cwd=port, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", trap.stdout)
            self.assertIn("assert failed in baport:baport.trap at the second callback", trap.stdout)
            self.assertIn("1.10000000e+01 == 1.10000000e+01", trap.stdout)

            rust = subprocess.run(
                ["cargo", "run", "--quiet", "--", "mismatch"], cwd=root, text=True, capture_output=True,
            )
            self.assertNotEqual(rust.returncode, 0)
            self.assertIn("the two 1D kernels must be the same length", rust.stderr)
            for mode, callee in [
                ("generic", f"separable_filter<u8, {pixel}, f32>"),
                ("instance", "separable_filter__image__Luma_u8__f32"),
            ]:
                (port / "mismatch_test.blood").write_text(f"""namespace baport
test "kernel length mismatch" {{
    let src = {image_value(pixel, 0, 0, [])}
    let first: Vec<f32> = []
    let second: Vec<f32> = [0.0, 1.0, -2.0, 0.5]
    let result = {callee}(src, first, second)
    assert result.width == 0
}}
""")
                trap = subprocess.run(
                    ["blood", "--db", root / f"{mode}.db", "test", "--engine", "native", "mismatch_test.blood"],
                    cwd=port, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                )
                self.assertNotEqual(trap.returncode, 0)
                self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", trap.stdout)
                name = callee.split("<")[0]
                self.assertRegex(trap.stdout, rf"assertion_failed in baport:baport\.{name}(?:#[a-f0-9]+)? at port\.blood:")


MAP_PIXELS_MUT_RUST = r'''
use imageproc::map::map_pixels_mut;
use imageproc::image::{ImageBuffer, Luma, Rgb};
use std::cell::Cell;

fn values(width: u32, height: u32, channels: u32) -> Vec<u8> {
    (0..width * height * channels)
        .map(|index| ((index * 37 + width * 5 + height * 11 + 3) % 251) as u8)
        .collect()
}
fn print_image(name: &str, width: u32, height: u32, data: &[u8]) {
    let values = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let {name} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{values}] }}");
}
fn print_asserts(name: &str, data: &[u8]) {
    println!("    assert {name}.data.len() == {}u64", data.len());
    for (index, value) in data.iter().enumerate() {
        println!("    assert {name}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"map pixels mutable projection\" {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 4, 3),
    ] {
        let mut image: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, values(width, height, 1)).unwrap();
        let input = image.clone();
        let count = Cell::new(0u8);
        map_pixels_mut(&mut image, |p| {
            count.set(count.get() + 1);
            Luma([p[0].wrapping_mul(3).wrapping_add(count.get())])
        });
        print_image(&format!("input{case}"), width, height, input.as_raw());
        println!("    let count{case}: u8 = 0u8");
        println!("    map_pixels_mut<u8, Ext_image__Luma<u8>>(mut input{case}, {{ (p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
        println!("        count{case} = count{case} + 1u8");
        println!("        Ext_image__Luma<u8> {{ field0: [(p.field0[0].wrapping_mul(3u8)).wrapping_add(count{case})] }}");
        println!("    }}}})");
        println!("    assert count{case} == {}u8", count.get());
        print_asserts(&format!("input{case}"), image.as_raw());
    }

    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, values(2, 2, 3)).unwrap();
    let rgb_input = rgb.clone();
    map_pixels_mut(&mut rgb, |p| Rgb([p[0].wrapping_add(1), p[1].wrapping_mul(2), p[2] ^ 0xa5]));
    let rgb_values = rgb_input.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let rgb = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{rgb_values}] }}");
    println!("    map_pixels_mut<u8, Ext_image__Rgb<u8>>(mut rgb, {{ (p: Ext_image__Rgb<u8>) -> Ext_image__Rgb<u8> => {{");
    println!("        Ext_image__Rgb<u8> {{ field0: [p.field0[0].wrapping_add(1u8), p.field0[1].wrapping_mul(2u8), p.field0[2] ^ 165u8] }}");
    println!("    }}}})");
    println!("    assert rgb.data.len() == {}u64", rgb.as_raw().len());
    for (index, value) in rgb.as_raw().iter().enumerate() {
        println!("    assert rgb.data[{index}] == {value}u8");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapPixelsMut(unittest.TestCase):
    def test_map_pixels_mut_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_pixels_mut"]["todo"], items["map_pixels_mut"]["todo"])
            generated = (port / "port.blood").read_text()
            function_body = generated[generated.index("pub fn map_pixels_mut<"):]
            prepare = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.prepare")
            get = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.get")
            callback = function_body.index("= f(baMutProjectionCurrent)")
            put = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.put")
            self.assertLess(prepare, get)
            self.assertLess(get, callback)
            self.assertLess(callback, put)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-map-pixels-mut-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(MAP_PIXELS_MUT_RUST)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(
                generated + WITNESSES
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
            )
            (port / "map_pixels_mut_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "map_pixels_mut_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )



MAP_ENUMERATED_PIXELS_MUT_RUST = r'''
use imageproc::image::{ImageBuffer, Luma, Rgb};
use imageproc::map::map_enumerated_pixels_mut;
use std::cell::Cell;

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn literal(ty: &str, width: u32, height: u32, data: &[u8]) -> String {
    format!("Ext_image__ImageBuffer<Ext_image__{ty}<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}", blood_u8s(data))
}
fn print_asserts(name: &str, data: &[u8]) {
    println!("    assert {name}.data.len() == {}u64", data.len());
    for (index, value) in data.iter().enumerate() {
        println!("    assert {name}.data[{index}] == {value}u8");
    }
}
fn luma_case(case: usize, width: u32, height: u32) {
    let data: Vec<u8> = (0..width * height).map(|index| ((index * 41 + width * 13 + height * 7 + 3) % 251) as u8).collect();
    let mut image: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
    let count = Cell::new(0u8);
    map_enumerated_pixels_mut(&mut image, |x, y, p| {
        count.set(count.get().wrapping_add(1));
        Luma([p[0].wrapping_add(x as u8).wrapping_add((y * 10) as u8).wrapping_add(count.get())])
    });
    println!("    let luma{case} = {}", literal("Luma", width, height, &data));
    println!("    let luma_count{case}: u8 = 0u8");
    println!("    map_enumerated_pixels_mut<u8, Ext_image__Luma<u8>>(mut luma{case}, {{ (x: u32, y: u32, p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
    println!("        luma_count{case} = luma_count{case}.wrapping_add(1u8)");
    println!("        Ext_image__Luma<u8> {{ field0: [p.field0[0].wrapping_add(x.to_u8()).wrapping_add((y * 10u32).to_u8()).wrapping_add(luma_count{case})] }}");
    println!("    }}}})");
    println!("    assert luma_count{case} == {}u8", count.get());
    print_asserts(&format!("luma{case}"), image.as_raw());
}
fn main() {
    println!("namespace baport");
    println!("test \"map enumerated pixels mut coordinates\" {{");
    for (case, width, height) in [(0usize, 0u32, 0u32), (1, 0, 3), (2, 1, 1), (3, 1, 4), (4, 2, 3), (5, 5, 1)] {
        luma_case(case, width, height);
    }
    let data = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, data.clone()).unwrap();
    let count = Cell::new(0u8);
    map_enumerated_pixels_mut(&mut rgb, |x, y, p| {
        count.set(count.get().wrapping_add(1));
        Rgb([p[0].wrapping_add(x as u8).wrapping_add(count.get()), p[1].wrapping_add((y * 20) as u8), p[2] ^ ((x + y) as u8)])
    });
    println!("    let rgb = {}", literal("Rgb", 2, 2, &data));
    println!("    let rgb_count: u8 = 0u8");
    println!("    map_enumerated_pixels_mut<u8, Ext_image__Rgb<u8>>(mut rgb, {{ (x: u32, y: u32, p: Ext_image__Rgb<u8>) -> Ext_image__Rgb<u8> => {{");
    println!("        rgb_count = rgb_count.wrapping_add(1u8)");
    println!("        Ext_image__Rgb<u8> {{ field0: [p.field0[0].wrapping_add(x.to_u8()).wrapping_add(rgb_count), p.field0[1].wrapping_add((y * 20u32).to_u8()), p.field0[2] ^ (x + y).to_u8()] }}");
    println!("    }}}})");
    println!("    assert rgb_count == {}u8", count.get());
    print_asserts("rgb", rgb.as_raw());
    println!("}}");
    let mut panicking: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 1, vec![5, 6]).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        map_enumerated_pixels_mut(&mut panicking, |x, _, p| {
            assert!(x != 1, "second enumerated pixel");
            p
        });
    })).is_err();
    println!("//map-enumerated-panic {panicked} {:?}", panicking.as_raw());
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapEnumeratedPixelsMut(unittest.TestCase):
    def test_map_enumerated_pixels_mut_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run([*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_enumerated_pixels_mut"]["todo"], items["map_enumerated_pixels_mut"]["todo"])
            generated = (port / "port.blood").read_text()
            function_body = generated[generated.index("pub fn map_enumerated_pixels_mut<"):]
            wrap = function_body.index("if baMutGridX >= baMutGridWidth")
            snapshot = function_body.index("let baMutGridXValue")
            increment = function_body.index("baMutGridX = baMutGridX + 1u32")
            prepare = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.prepare")
            callback = function_body.index("= f(baMutGridXValue, baMutGridYValue, baMutProjectionCurrent)")
            put = function_body.index("BaView_BaTrait_image_Pixel_from_slice_mut.put")
            self.assertLess(wrap, snapshot)
            self.assertLess(snapshot, increment)
            self.assertLess(increment, prepare)
            self.assertLess(prepare, callback)
            self.assertLess(callback, put)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-map-enumerated-pixels-mut-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(MAP_ENUMERATED_PIXELS_MUT_RUST)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("//map-enumerated-panic true [5, 6]\n", oracle.stdout)
            (port / "port.blood").write_text(
                generated + WITNESSES
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
            )
            test_source = "".join(
                line for line in oracle.stdout.splitlines(keepends=True)
                if not line.startswith("//map-enumerated-panic")
            )
            (port / "map_enumerated_pixels_mut_test.blood").write_text(test_source)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "map_enumerated_pixels_mut_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            panic_source = 'namespace baport\ntest "map enumerated pixels mut callback panic" {\n    let input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 2u32, height: 1u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [5u8, 6u8] }\n    map_enumerated_pixels_mut<u8, Ext_image__Luma<u8>>(mut input, { (x: u32, y: u32, p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {\n        assert x != 1u32\n        p\n    }})\n}\n'
            (port / "map_enumerated_pixels_mut_panic.blood").write_text(panic_source)
            panic = subprocess.run(
                ["blood", "test", "map_enumerated_pixels_mut_panic.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)




STRETCH_RUST = r'''
use imageproc::contrast::{stretch_contrast, stretch_contrast_mut};
use imageproc::image::{ImageBuffer, Luma, Rgb, Rgba};

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn literal(ty: &str, width: u32, height: u32, data: &[u8]) -> String {
    format!(
        "Ext_image__ImageBuffer<Ext_image__{ty}<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(data)
    )
}
fn print_asserts(name: &str, data: &[u8]) {
    println!("    assert {name}.data.len() == {}u64", data.len());
    for (index, value) in data.iter().enumerate() {
        println!("    assert {name}.data[{index}] == {value}u8");
    }
}
fn luma_values(width: u32, height: u32) -> Vec<u8> {
    (0..width * height)
        .map(|index| ((index * 53 + width * 17 + height * 29 + 11) % 251) as u8)
        .collect()
}
fn rgb_values(width: u32, height: u32) -> Vec<u8> {
    (0..width * height * 3)
        .map(|index| ((index * 37 + width * 13 + height * 19 + 7) % 256) as u8)
        .collect()
}
fn print_luma(case: usize, width: u32, height: u32, input_min: u8, input_max: u8, output_min: u8, output_max: u8) {
    let data = luma_values(width, height);
    let mut mutable: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
    stretch_contrast_mut(&mut mutable, input_min, input_max, output_min, output_max);
    println!("    let luma_mut{case} = {}", literal("Luma", width, height, &data));
    println!("    stretch_contrast_mut<Ext_image__Luma<u8>>(mut luma_mut{case}, {input_min}u8, {input_max}u8, {output_min}u8, {output_max}u8)");
    print_asserts(&format!("luma_mut{case}"), mutable.as_raw());

    let source: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data.clone()).unwrap();
    let output = stretch_contrast(&source, input_min, input_max, output_min, output_max);
    println!("    let luma_in{case} = {}", literal("Luma", width, height, &data));
    println!("    let luma_out{case} = stretch_contrast<Ext_image__Luma<u8>>(luma_in{case}, {input_min}u8, {input_max}u8, {output_min}u8, {output_max}u8)");
    print_asserts(&format!("luma_out{case}"), output.as_raw());
}
fn main() {
    println!("namespace baport");
    println!("test \"stretch contrast projection propagation\" {{");
    for (case, width, height, input_min, input_max, output_min, output_max) in [
        (0usize, 0u32, 0u32, 10u8, 200u8, 0u8, 255u8),
        (1, 1, 1, 10, 200, 0, 255),
        (2, 2, 3, 10, 200, 0, 255),
        (3, 4, 2, 30, 220, 20, 20),
        (4, 3, 2, 100, 101, 0, 250),
    ] {
        print_luma(case, width, height, input_min, input_max, output_min, output_max);
    }

    let data = rgb_values(2, 2);
    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, data.clone()).unwrap();
    stretch_contrast_mut(&mut rgb, 10, 240, 5, 250);
    println!("    let rgb_mut = {}", literal("Rgb", 2, 2, &data));
    println!("    stretch_contrast_mut<Ext_image__Rgb<u8>>(mut rgb_mut, 10u8, 240u8, 5u8, 250u8)");
    print_asserts("rgb_mut", rgb.as_raw());

    let rgba_data = vec![10u8, 20, 30, 77, 240, 128, 0, 201, 100, 150, 200, 255, 1, 2, 3, 4];
    let mut rgba: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, rgba_data.clone()).unwrap();
    stretch_contrast_mut(&mut rgba, 20, 200, 0, 255);
    println!("    let rgba_mut = {}", literal("Rgba", 2, 2, &rgba_data));
    println!("    stretch_contrast_mut<Ext_image__Rgba<u8>>(mut rgba_mut, 20u8, 200u8, 0u8, 255u8)");
    print_asserts("rgba_mut", rgba.as_raw());
    println!("}}");
}
'''

RGBA_WITNESS = r'''
impl BaTrait_std_clone_Clone for Ext_image__Rgba<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Rgba<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 4u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 4
        Ext_image__Rgba<u8> { field0: [data[0], data[1], data[2], data[3]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Rgba<u8> { field0: [f(move p.field0[0], move b.field0[0]), f(move p.field0[1], move b.field0[1]), f(move p.field0[2], move b.field0[2]), f(move p.field0[3], move b.field0[3])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Rgba<u8> { field0: [f(move p.field0[0]), f(move p.field0[1]), f(move p.field0[2]), p.field0[3]] }
    }
    fn subpixel_as__P_Subpixel(move x: f32) -> u8 { if x > 0.0f32 { if x < 255.0f32 { x.to_u8() } else { 255u8 } } else { 0u8 } }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f64(move x: u8) -> f64 { x.to_f64() }
    fn subpixel_max_value() -> u8 { 255u8 }
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { p }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> {
        let r: u32 = p.field0[0].to_u32()
        let g: u32 = p.field0[1].to_u32()
        let b: u32 = p.field0[2].to_u32()
        Ext_image__Luma<u8> { field0: [((2126u32 * r + 7152u32 * g + 722u32 * b) / 10000u32).to_u8()] }
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocStretchContrast(unittest.TestCase):
    def test_stretch_contrast_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["stretch_contrast_mut"]["todo"], items["stretch_contrast_mut"]["todo"])
            self.assertIsNone(items["stretch_contrast"]["todo"], items["stretch_contrast"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn(
                "pub fn stretch_contrast_mut<P: Copy + BaTrait_image_Pixel<u8> + BaView_BaTrait_image_Pixel_from_slice_mut<u8> + std.Storable>",
                generated,
            )

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-stretch-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(STRETCH_RUST)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(
                generated + WITNESSES
                + RGBA_WITNESS
                + view_witness("Ext_image__Luma<u8>", 1)
                + view_witness("Ext_image__Rgb<u8>", 3)
                + view_witness("Ext_image__Rgba<u8>", 4)
            )
            (port / "stretch_contrast_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "stretch_contrast_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            panic_source = 'namespace baport\ntest "stretch contrast invalid input" {\n    let input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 1u32, height: 1u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [42u8] }\n    stretch_contrast_mut<Ext_image__Luma<u8>>(mut input, 9u8, 9u8, 0u8, 255u8)\n}\n'
            (port / "stretch_contrast_panic.blood").write_text(panic_source)
            panic = subprocess.run(
                ["blood", "test", "stretch_contrast_panic.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)




PWP_APP_RS = r'''
use imageproc::image::{ImageBuffer, Luma, Pixel};

pub fn map_any<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, mut f: F)
where
    P: Pixel,
    F: FnMut(P) -> P,
{
    image.pixels_mut().for_each(|pixel| *pixel = f(*pixel));
}
pub fn map_u8<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel<Subpixel = u8>,
    F: FnMut(P) -> P,
{
    map_any(image, f);
}
pub fn map_outer<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel<Subpixel = u8>,
    F: FnMut(P) -> P,
{
    map_u8(image, f);
}
pub fn identity_luma(image: ImageBuffer<Luma<u8>, Vec<u8>>) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    image
}
pub fn map_neutral<P, F>(image: &mut ImageBuffer<P, Vec<P::Subpixel>>, f: F)
where
    P: Pixel,
    F: FnMut(P) -> P,
{
    map_any(image, f);
}
'''

PWP_ORACLE_RS = r'''
use imageproc::image::{ImageBuffer, Luma};

fn print_case(case: usize, data: &[u8]) {
    let text = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    macro_rules! print_one {
        ($suffix:literal, $function:ident, $generic:literal) => {{
            let mut image: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, data.to_vec()).unwrap();
            let mut count = 0u8;
            app::$function(&mut image, |pixel| {
                count = count.wrapping_add(1);
                Luma([pixel[0].wrapping_add(count).wrapping_add(3)])
            });
            println!("    let {}{} = Ext_imageproc__image__ImageBuffer<Ext_imageproc__image__Luma<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_imageproc__image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{text}] }}", $suffix, case);
            println!("    let count{}{}: u8 = 0u8", $suffix, case);
            println!("    map_{}<{}>(mut {}{}, {{ (p: Ext_imageproc__image__Luma<u8>) -> Ext_imageproc__image__Luma<u8> => {{", $suffix, $generic, $suffix, case);
            println!("        count{}{} = count{}{}.wrapping_add(1u8)", $suffix, case, $suffix, case);
            println!("        Ext_imageproc__image__Luma<u8> {{ field0: [(p.field0[0].wrapping_add(count{}{})).wrapping_add(3u8)] }}", $suffix, case);
            println!("    }}}})");
            println!("    assert count{}{} == {}u8", $suffix, case, count);
            println!("    assert {}{}.data.len() == {}u64", $suffix, case, image.as_raw().len());
            for (index, value) in image.as_raw().iter().enumerate() {
                println!("    assert {}{}.data[{}] == {}u8", $suffix, case, index, value);
            }
        }};
    }
    print_one!("any", map_any, "u8, Ext_imageproc__image__Luma<u8>");
    print_one!("u8", map_u8, "Ext_imageproc__image__Luma<u8>");
    print_one!("outer", map_outer, "Ext_imageproc__image__Luma<u8>");
    print_one!("neutral", map_neutral, "u8, Ext_imageproc__image__Luma<u8>");
}
fn main() {
    println!("namespace baport");
    println!("test \"projection witness propagation\" {{");
    print_case(0, &[1, 2, 250, 255]);
    println!("}}");
}
'''

PWP_WITNESSES = r'''
impl BaTrait_imageproc_image_Pixel<u8> for Ext_imageproc__image__Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
}
impl BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<u8> for Ext_imageproc__image__Luma<u8> {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {
        assert end <= data.len()
        assert end == start + 1u64
    }
    fn get(data: [u8], start: u64, end: u64) -> Self {
        Ext_imageproc__image__Luma<u8> { field0: [data[start]] }
    }
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {
        data[start] = value.field0[0]
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ProjectionWitnessPropagation(unittest.TestCase):
    def test_equality_and_neutral_projection_callers(self):
        checkout = IMAGEPROC.resolve()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (app / "src/lib.rs").write_text(PWP_APP_RS)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["map_any", "map_u8", "map_outer", "map_neutral", "identity_luma"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            generated = (port / "port.blood").read_text()
            for name in ["map_u8", "map_outer"]:
                signature = next(line for line in generated.splitlines() if line.startswith(f"pub fn {name}<"))
                self.assertIn("BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<u8>", signature)
                self.assertNotIn("P_Subpixel", signature)
            for name in ["map_any", "map_neutral"]:
                signature = next(line for line in generated.splitlines() if line.startswith(f"pub fn {name}<"))
                self.assertIn("P_Subpixel: Copy + std.Storable", signature)
                self.assertIn("BaView_BaTrait_imageproc_image_Pixel_from_slice_mut<P_Subpixel>", signature)

            (app / "src/main.rs").write_text(PWP_ORACLE_RS)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(generated + PWP_WITNESSES)
            (port / "projection_propagation_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "projection_propagation_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


OWNED_WITNESSES = r'''
impl BaOwned_BaTrait_image_Pixel_channels<u8> for Ext_image__Luma<u8> {
    fn snapshot(p: Self) -> Vec<u8> { [p.field0[0]] }
}
impl BaOwned_BaTrait_image_Pixel_channels<u8> for Ext_image__Rgb<u8> {
    fn snapshot(p: Self) -> Vec<u8> { [p.field0[0], p.field0[1], p.field0[2]] }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapEnumeratedPixels(unittest.TestCase):
    def test_map_enumerated_pixels_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        source = (checkout / "src/map.rs").read_text()
        start = source.index("pub fn map_enumerated_pixels")
        end = source.index("#[doc=generate_mut_doc_comment!(\"map_enumerated_pixels\")]", start)
        body = source[start:end].strip()

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_enumerated_pixels"]["todo"], items["map_enumerated_pixels"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("let baGridX: u32 = 0u32", generated)
            self.assertIn("BaTrait_image_Pixel.from_slice<P>(baChunk)", generated)
            function_body = generated[generated.index("pub fn map_enumerated_pixels<"):]
            conversion = function_body.index("BaTrait_image_Pixel.from_slice<P>(baChunk)")
            increment = function_body.index("baGridX = baGridX + 1u32")
            self.assertLess(increment, conversion)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-enumerated-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text('''
use imageproc::definitions::Image;
use imageproc::image::{ImageBuffer, Luma, Pixel};

''' + body + r'''

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn print_case(case: usize, width: u32, height: u32) {
    let image = Image::<Luma<u8>>::from_fn(width, height, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + width * 7 + height * 13 + 5) % 251) as u8])
    });
    println!(
        "    let input{case} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    println!("    let out{case} = map_enumerated_pixels<u8, Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>>(input{case}, {{ (x: u32, y: u32, p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
    println!("        let base: u32 = p.field0[0].to_u32()");
    println!("        let value = ((base + x + (y * 3u32)) % 251u32).to_u8()");
    println!("        Ext_image__Luma<u8> {{ field0: [value] }}");
    println!("    }} }})");
    let mapped = map_enumerated_pixels(&image, |x, y, p| {
        Luma([((u32::from(p[0]) + x + y * 3) % 251) as u8])
    });
    println!("    assert out{case}.width == {}u32", mapped.width());
    println!("    assert out{case}.height == {}u32", mapped.height());
    println!("    assert out{case}.data.len() == {}u64", mapped.as_raw().len());
    for (index, value) in mapped.as_raw().iter().enumerate() {
        println!("    assert out{case}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}map enumerated pixels coordinates\u{22} {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 2, 2),
        (7, 4, 3),
    ] {
        print_case(case, width, height);
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(generated + WITNESSES + OWNED_WITNESSES)
            (port / "map_enumerated_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "map_enumerated_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )
