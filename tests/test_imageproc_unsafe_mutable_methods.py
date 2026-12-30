"""Direct Rust/Blood comparisons for unsafe mutable image methods."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


CICP = (
    "Ext_image__metadata__cicp__CicpRgb { "
    "primaries: Ext_image__metadata__CicpColorPrimaries.SRgb, "
    "transfer: Ext_image__metadata__CicpTransferCharacteristics.SRgb, "
    "luminance: Ext_image__metadata__cicp__DerivedLuminance.NonConstant }"
)


def u8_vec(values):
    return ", ".join(f"{value}u8" for value in values)


def u32_vec(values):
    return ", ".join(f"{value}u32" for value in values)


def gray_image(width, height, values):
    return (
        "Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { "
        f"width: {width}u32, height: {height}u32, _phantom: (), color: {CICP}, "
        f"data: [{u8_vec(values)}] }}"
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocUnsafeMutableMethods(unittest.TestCase):
    def test_distance_transform_and_connected_components_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        source = (checkout / "src/distance_transform.rs").read_text()
        enum_start = source.index("#[derive(PartialEq, Eq, Copy, Clone)]\npub(crate) enum DistanceFrom")
        enum_end = source.index("\n\npub(crate) fn distance_transform_impl", enum_start) + 2
        private_enum = source[enum_start:enum_end]
        start = source.index("fn distance_transform_impl_linf_or_l1")
        end = source.index("/// Computes the square of the `L2`", start)
        private_functions = source[start:end]
        self.assertIn("unsafe fn check(", private_functions)
        self.assertIn("image.unsafe_put_pixel", private_functions)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "distance_transform::distance_transform_impl_linf_or_l1",
                "distance_transform::check",
                "region_labelling::connected_components",
            ]:
                self.assertIsNone(items[name]["todo"], items[name])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(
                """use imageproc::image::{GenericImage, GenericImageView, GrayImage, Luma};
use imageproc::region_labelling::{connected_components, Connectivity};
use std::cmp::min;

"""
                + private_enum
                + """
impl std::fmt::Debug for DistanceFrom {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DistanceFrom::Foreground => formatter.write_str("Foreground"),
            DistanceFrom::Background => formatter.write_str("Background"),
        }
    }
}

"""
                + private_functions
                + r"""
#[derive(Clone, Copy)]
struct TinyCC { width: u32, height: u32, data: [u8; 12] }
impl GenericImageView for TinyCC {
    type Pixel = Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
    fn get_pixel(&self, x: u32, y: u32) -> Luma<u8> {
        Luma([self.data[(y * self.width + x) as usize]])
    }
}
impl GenericImage for TinyCC {
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) {
        self.data[(y * self.width + x) as usize] = pixel[0];
    }
    fn get_pixel_mut(&mut self, x: u32, y: u32) -> &mut Luma<u8> {
        unsafe { &mut *(self.data.as_mut_ptr().add((y * self.width + x) as usize) as *mut Luma<u8>) }
    }
    fn blend_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) { self.put_pixel(x, y, pixel) }
}

fn print_values(tag: &str, values: &[u8]) {
    println!("{} {}", tag, values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","));
}

fn main() {
    let cases: [(u32, u32, [u8; 12]); 2] = [
        (3, 2, [0, 5, 0, 5, 5, 0, 0, 0, 0, 0, 0, 0]),
        (4, 3, [0, 9, 0, 0, 9, 9, 0, 7, 0, 0, 7, 7]),
    ];
    for conn in [Connectivity::Four, Connectivity::Eight] {
        for (case, (w, h, data)) in cases.iter().enumerate() {
            let input = TinyCC { width: *w, height: *h, data: *data };
            let out = connected_components(&input, conn, Luma([0u8]));
            println!("C {conn:?} {case} {}", out.as_raw().iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","));
        }
    }
    for from in [DistanceFrom::Foreground, DistanceFrom::Background] {
        for (case, (w, h, data)) in cases.iter().enumerate() {
            let mut image = GrayImage::from_vec(*w, *h, data[..(*w * *h) as usize].to_vec()).unwrap();
            distance_transform_impl_linf_or_l1::<true>(&mut image, from);
            print_values(&format!("D T {from:?} {case}"), image.as_raw());
            let mut image = GrayImage::from_vec(*w, *h, data[..(*w * *h) as usize].to_vec()).unwrap();
            distance_transform_impl_linf_or_l1::<false>(&mut image, from);
            print_values(&format!("D F {from:?} {case}"), image.as_raw());
        }
    }
    let mut image = GrayImage::from_vec(3, 2, cases[0].2[..6].to_vec()).unwrap();
    unsafe { check(&mut image, 1, 1, 0, 0) };
    print_values("K", image.as_raw());
}
"""
            )
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-unsafe-mutable-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            lines = oracle.stdout.splitlines()
            self.assertEqual(len(lines), 13)

            cases = [
                (3, 2, [0, 5, 0, 5, 5, 0, 0, 0, 0, 0, 0, 0]),
                (4, 3, [0, 9, 0, 0, 9, 9, 0, 7, 0, 0, 7, 7]),
            ]
            test_lines = [
                "namespace baport",
                "struct Yes {}",
                "impl BaConst_bool for Yes { fn value() -> bool { true } }",
                "struct No {}",
                "impl BaConst_bool for No { fn value() -> bool { false } }",
                "impl BaTrait_std_cmp_Eq for Ext_image__Luma<u8> {",
                "}",
                "",
                "@derive(Copy)",
                "pub struct TinyCC { width: u32, height: u32, data: [u8; 12] }",
                "",
                "impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for TinyCC {",
                "    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < BaTrait_image_GenericImageView.width(p) && y < BaTrait_image_GenericImageView.height(p) }",
                "    fn pixels(p: Self) -> Ext_image__Pixels<TinyCC> {",
                "        Ext_image__Pixels<TinyCC> { image: p.clone(), x: 0u32, y: 0u32, width: p.width, height: p.height }",
                "    }",
                "    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn dimensions(arg0: TinyCC) -> (u32, u32) { (arg0.width, arg0.height) }",
                "    fn get_pixel(arg0: TinyCC, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {",
                "        Ext_image__Luma<u8> { field0: [arg0.data[(arg2 * arg0.width + arg1).to_u64()]] }",
                "    }",
                "    fn height(arg0: TinyCC) -> u32 { arg0.height }",
                "    fn pixel_black() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [0u8] } }",
                "    fn pixel_blend(mut arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> () { () }",
                "    fn pixel_eq(arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> bool { arg0.field0[0] == arg1.field0[0] }",
                "    fn pixel_white() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [255u8] } }",
                "    fn unsafe_get_pixel(arg0: TinyCC, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {",
                "        BaTrait_image_GenericImageView.get_pixel(arg0, move arg1, move arg2)",
                "    }",
                "    fn width(arg0: TinyCC) -> u32 { arg0.width }",
                "}",
                "",
                'test "connected components mutable output matches Rust" {',
            ]
            connected_count = 0
            distance_lines = []
            for line in lines:
                parts = line.split()
                if parts[0] == "C":
                    conn, case = parts[1], int(parts[2])
                    expected = [int(value) for value in parts[3].split(",")]
                    width, height, data = cases[case]
                    test_lines.extend([
                        "    {",
                        f"        let input = TinyCC {{ width: {width}u32, height: {height}u32, data: [{u8_vec(data)}] }}",
                        f"        let out = connected_components<Ext_image__Luma<u8>, TinyCC>(input, Connectivity.{conn}, move Ext_image__Luma<u8> {{ field0: [0u8] }})",
                        f"        let expected: Vec<u32> = [{u32_vec(expected)}]",
                        "        assert out.data == expected",
                        "    }",
                    ])
                    connected_count += 1
                elif parts[0] == "D":
                    linf, from_kind, case = parts[1], parts[2], int(parts[3])
                    expected = [int(value) for value in parts[4].split(",")]
                    width, height, data = cases[case]
                    length = width * height
                    prefix = data[:length]
                    witness = "Yes" if linf == "T" else "No"
                    distance_lines.extend([
                        "    {",
                        f"        let image = {gray_image(width, height, prefix)}",
                        f"        distance_transform_impl_linf_or_l1<{witness}>(mut image, DistanceFrom.{from_kind})",
                        f"        let expected: Vec<u8> = [{u8_vec(expected)}]",
                        "        assert image.data == expected",
                        "    }",
                    ])
                    if from_kind == "Foreground" and case == 0:
                        specialized = "true" if linf == "T" else "false"
                        distance_lines.extend([
                            "    {",
                            f"        let image = {gray_image(width, height, prefix)}",
                            f"        distance_transform_impl_linf_or_l1__{specialized}(mut image, DistanceFrom.{from_kind})",
                            f"        let expected: Vec<u8> = [{u8_vec(expected)}]",
                            "        assert image.data == expected",
                            "    }",
                        ])
                elif parts[0] == "K":
                    check_expected = [int(value) for value in parts[1].split(",")]
            self.assertEqual(connected_count, 4)
            test_lines.append("}")
            test_lines.extend(['', 'test "distance transforms and direct check match Rust" {'])
            test_lines.extend(distance_lines)
            test_lines.extend([
                "    {",
                f"        let image = {gray_image(3, 2, cases[0][2][:6])}",
                "        check(mut image, 1u32, 1u32, 0u32, 0u32)",
                f"        let expected: Vec<u8> = [{u8_vec(check_expected)}]",
                "        assert image.data == expected",
                "    }",
                "}",
            ])
            (port / "unsafe_mutable_test.blood").write_text("\n".join(test_lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "unsafe_mutable_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
