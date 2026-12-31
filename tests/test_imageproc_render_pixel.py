"""Direct Rust/Blood comparison for imageproc render_pixel and itertools join."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

RENDER_PIXEL_SOURCE = """fn render_pixel<P>(p: P) -> String
where
    P: Pixel,
    P::Subpixel: fmt::Debug,
{
    let cs = p.channels();
    match cs.len() {
        1 => format!("{:?}", cs[0]),
        _ => format!("[{}]", cs.iter().map(|c| format!("{:?}", c)).join(", ")),
    }
}"""

LUMA_WITNESS = r"""
impl BaTrait_std_clone_Clone for Ext_image__Luma<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 1
        Ext_image__Luma<u8> { field0: [data[0]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0], move b.field0[0])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0])] }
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
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { Ext_image__Rgba<u8> { field0: [p.field0[0], p.field0[0], p.field0[0], 255u8] } }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> { p }
}
"""

RGB_WITNESS = r"""
impl BaTrait_std_clone_Clone for Ext_image__Rgb<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Rgb<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 3u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 3
        Ext_image__Rgb<u8> { field0: [data[0], data[1], data[2]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Rgb<u8> { field0: [f(move p.field0[0], move b.field0[0]), f(move p.field0[1], move b.field0[1]), f(move p.field0[2], move b.field0[2])] }
    }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Rgb<u8> { field0: [f(move p.field0[0]), f(move p.field0[1]), f(move p.field0[2])] }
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
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { Ext_image__Rgba<u8> { field0: [p.field0[0], p.field0[1], p.field0[2], 255u8] } }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> {
        let r: u32 = p.field0[0].to_u32()
        let g: u32 = p.field0[1].to_u32()
        let b: u32 = p.field0[2].to_u32()
        Ext_image__Luma<u8> { field0: [((2126u32 * r + 7152u32 * g + 722u32 * b) / 10000u32).to_u8()] }
    }
}

"""


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (ITERTOOLS / "Cargo.toml").is_file()
        and (IMAGEPROC / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc, itertools and imageproc checkouts")
class ImageprocRenderPixel(unittest.TestCase):
    def test_render_pixel_direct_generic_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        utils = (checkout / "src/utils.rs").read_text()
        self.assertIn(RENDER_PIXEL_SOURCE, utils)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["render_pixel", "render_image_region", "describe_pixel_diffs"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="renderoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'imageproc={{ path={json.dumps(str(checkout))}, default-features=false }}\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(
                'use imageproc::image::{Luma, Pixel, Rgb};\n'
                'use itertools::Itertools;\n'
                'use std::fmt;\n\n'
                + RENDER_PIXEL_SOURCE
                + r'''

fn main() {
    println!("namespace baport");
    println!("test \u{22}imageproc render pixel\u{22} {{");
    for value in [0u8, 5, 255] {
        println!(
            "    assert render_pixel<u8, Ext_image__Luma<u8>>(move Ext_image__Luma<u8> {{ field0: [{}u8] }}) == {:?}",
            value,
            render_pixel(Luma([value]))
        );
    }
    for channels in [[0u8, 12, 255], [9, 8, 7]] {
        println!(
            "    assert render_pixel<u8, Ext_image__Rgb<u8>>(move Ext_image__Rgb<u8> {{ field0: [{}u8, {}u8, {}u8] }}) == {:?}",
            channels[0], channels[1], channels[2],
            render_pixel(Rgb(channels))
        );
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "render_test.blood").write_text(oracle.stdout)
            with (port / "port.blood").open("a") as output:
                output.write(LUMA_WITNESS)
                output.write(RGB_WITNESS)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "render-check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "render_test.blood", "--engine", "native", "--db", root / "render-native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
