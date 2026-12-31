"""Direct Rust/Blood comparison for image's pinned separable 2D convolution."""

import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFilter2dSep(unittest.TestCase):
    def test_pinned_convolution_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        filter_source = (checkout / "src/imageops/filter_1d.rs").read_text()
        self.assertIn("fn filter_symmetric_column", filter_source)
        self.assertIn("dst_rem = dst_rem.as_chunks_mut::<32>().1;", filter_source)
        self.assertIn("store0.iter_mut().zip(fw0).zip(bw0)", filter_source)
        math_source = (checkout / "src/math/utils.rs").read_text()
        multiply_start = math_source.index("#[cfg(any(")
        multiply_end = math_source.index("/// Calculates the width", multiply_start)
        multiply = math_source[multiply_start:multiply_end]

        standalone = filter_source.replace("#![forbid(unsafe_code)]", "")
        standalone = standalone.replace(
            "use crate::error::{LimitError, LimitErrorKind};",
            "use image::error::{LimitError, LimitErrorKind};",
        )
        standalone = standalone.replace(
            "use crate::math::multiply_accumulate;",
            "use crate::mathutils::multiply_accumulate;",
        )
        standalone = standalone.replace("use crate::ImageError;", "use image::ImageError;")

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "filter_2d_separable",
                "filter_2d_sep_plane",
                "filter_2d_sep_rgb",
                "filter_2d_sep_rgba",
                "filter_2d_sep_plane_u16",
                "filter_2d_sep_plane_f32",
            ]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            instances = {item["name"]: item for item in report["instances"]}
            for name in [
                "filter_symmetric_column__u8_u32",
                "filter_symmetric_column__u16_u32",
                "filter_symmetric_column__f32_f32",
                "filter_2d_separable_ring_queue__u8_u32_1",
                "filter_2d_separable_ring_queue__u8_u32_3",
                "filter_2d_separable_ring_queue__u8_u32_4",
            ]:
                self.assertIsNone(instances[name]["todo"], (name, instances[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-filter-2d-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
num-traits = "0.2"
''')
            (root / "src/main.rs").write_text('''mod mathutils {
use std::ops::{Add, Mul};
use num_traits::MulAdd;
''' + multiply + '''
}
mod filterimp {
''' + standalone + r'''
}
use filterimp::*;

fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u16s(values: &[u16]) -> String {
    values.iter().map(|value| format!("{value}u16")).collect::<Vec<_>>().join(", ")
}
fn f32s(values: &[f32]) -> String {
    values.iter().map(|value| format!("{value:?}f32")).collect::<Vec<_>>().join(", ")
}
fn print_case(
    tag: &str,
    function: &str,
    blood_type: &str,
    input: &str,
    zeroes: &str,
    width: usize,
    height: usize,
    row: &[f32],
    column: &[f32],
) {
    println!("    let image{tag}: Vec<{blood_type}> = [{input}]");
    println!("    let dst{tag}: Vec<{blood_type}> = [{zeroes}]");
    println!("    let row{tag}: Vec<f32> = [{}]", f32s(row));
    println!("    let column{tag}: Vec<f32> = [{}]", f32s(column));
    println!("    let ok{tag}: bool = (try {function}(image{tag}, mut dst{tag}[..], FilterImageSize {{ width: {width}u64, height: {height}u64 }}, row{tag}, column{tag})).is_ok()");
    println!("    assert ok{tag}");
}
fn run_u8(tag: &str, function: &str, width: usize, height: usize, channels: usize, row: &[f32], column: &[f32], seed: usize) {
    let image: Vec<u8> = (0..width * height * channels).map(|x| ((x * 37 + seed * 11 + 5) % 251) as u8).collect();
    let mut dst = vec![0u8; image.len()];
    function_filter_u8(function, &image, &mut dst, width, height, row, column);
    let zeroes = u8s(&vec![0u8; image.len()]);
    print_case(tag, function, "u8", &u8s(&image), &zeroes, width, height, row, column);
    if channels == 1 {
        print_case(&format!("generic{tag}"), "filter_2d_separable<u8, f32, u32, K1>", "u8", &u8s(&image), &zeroes, width, height, row, column);
    }
    for (index, value) in dst.iter().enumerate() {
        if channels == 1 {
            println!("    assert dstgeneric{tag}[{index}] == {value}u8");
        }
        println!("    assert dst{tag}[{index}] == {value}u8");
    }
}
fn function_filter_u8(function: &str, image: &[u8], dst: &mut [u8], width: usize, height: usize, row: &[f32], column: &[f32]) {
    match function {
        "filter_2d_sep_plane" => filter_2d_sep_plane(image, dst, FilterImageSize { width, height }, row, column).unwrap(),
        "filter_2d_sep_rgb" => filter_2d_sep_rgb(image, dst, FilterImageSize { width, height }, row, column).unwrap(),
        "filter_2d_sep_rgba" => filter_2d_sep_rgba(image, dst, FilterImageSize { width, height }, row, column).unwrap(),
        _ => unreachable!(),
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}pinned separable convolution\u{22} {{");
    let row3 = [0.25f32, 0.5, 0.25];
    let column3 = [0.2f32, 0.6, 0.2];
    let column5 = [0.1f32, 0.2, 0.4, 0.2, 0.1];
    run_u8("plane", "filter_2d_sep_plane", 17, 5, 1, &row3, &column5, 0);
    run_u8("long", "filter_2d_sep_plane", 7, 5, 1, &row3, &[1.0 / 55.0; 55], 3);
    run_u8("rgb", "filter_2d_sep_rgb", 13, 6, 3, &row3, &column3, 1);
    run_u8("rgba", "filter_2d_sep_rgba", 9, 4, 4, &row3, &column5, 2);

    let width = 35usize;
    let height = 4usize;
    let image16: Vec<u16> = (0..width * height).map(|x| ((x * 101 + 7) % 60001) as u16).collect();
    let mut dst16 = vec![0u16; image16.len()];
    filter_2d_sep_plane_u16(&image16, &mut dst16, FilterImageSize { width, height }, &row3, &column3).unwrap();
    let zeroes16 = u16s(&vec![0u16; image16.len()]);
    print_case("u16plane", "filter_2d_sep_plane_u16", "u16", &u16s(&image16), &zeroes16, width, height, &row3, &column3);
    for (index, value) in dst16.iter().enumerate() {
        println!("    assert dstu16plane[{index}] == {value}u16");
    }

    let width = 7usize;
    let height = 5usize;
    let imagef: Vec<f32> = (0..width * height).map(|x| (x % 11) as f32 * 0.25 - 1.0).collect();
    let mut dstf = vec![0.0f32; imagef.len()];
    filter_2d_sep_plane_f32(&imagef, &mut dstf, FilterImageSize { width, height }, &row3, &column5).unwrap();
    let zeroesf = f32s(&vec![0.0f32; imagef.len()]);
    print_case("f32plane", "filter_2d_sep_plane_f32", "f32", &f32s(&imagef), &zeroesf, width, height, &row3, &column5);
    for (index, value) in dstf.iter().enumerate() {
        println!("    assert dstf32plane[{index}] == {value:?}f32");
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            # The two numerical conversions are distinct. The outer row
            # transform uses the typed kernel transformer. The inner filter
            # consumes only the AsPrimitive<u32> conversion of each sample.
            witnesses = """
struct K1 {}
impl BaConst_usize for K1 { fn value() -> u64 { 1u64 } }
impl BaTrait_std_default_Default for u8 { fn default() -> u8 { 0u8 } }
impl BaTrait_std_default_Default for u32 { fn default() -> u32 { 0u32 } }
impl BaTrait_num_traits_AsPrimitive<u32> for u8 {
    fn as__T(move arg0: u8) -> u32 { (arg0).to_u32() }
}
impl BaTrait_imageops_filter_1d_KernelTransformer<f32, u32> for u8 {
    fn transform_F_I(move arg0: f32) -> u32 { u8_transform(arg0) }
}
impl BaTrait_imageops_filter_1d_ToStorage<u8> for u32 {
    fn to__S(move arg0: u32) -> u8 { u32_to_(arg0) }
}
"""
            blood = (port / "port.blood").read_text()
            if re.search(r"pub trait BaTrait_num_traits_MulAdd<[^>]+>\s*\{\s*fn mul_add\(", blood) and (
                "impl BaTrait_num_traits_MulAdd<u32> for u32" not in blood
            ):
                witnesses += """
impl BaTrait_num_traits_MulAdd<u32> for u32 {
    fn mul_add(move arg0: u32, move arg1: u32, move arg2: u32) -> u32 {
        assert (try arg0.checked_mul(arg1)).is_err() == false
        let product = arg0.wrapping_mul(arg1)
        assert (try product.checked_add(arg2)).is_err() == false
        product.wrapping_add(arg2)
    }
}
"""
            (port / "filter_2d_test.blood").write_text(
                oracle.stdout.replace("namespace baport", "namespace baport\n" + witnesses, 1)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "filter_2d_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-4000:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
