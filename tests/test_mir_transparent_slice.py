"""Cross-crate MIR inlining of transparent slice reads used by image pixels."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


IMAGE = os.environ.get("BA_IMAGE_CHECKOUT")


CLIENT_SOURCE = r"""
use image::{GenericImageView, GrayImage, ImageBuffer, RgbImage, Rgba};

pub fn gray_at(image: &GrayImage, x: u32, y: u32) -> u8 {
    unsafe { image.unsafe_get_pixel(x, y)[0] }
}

pub fn rgb_at(image: &RgbImage, x: u32, y: u32) -> u8 {
    unsafe { image.unsafe_get_pixel(x, y)[0] }
}

pub fn wide_at(image: &ImageBuffer<Rgba<u16>, Vec<u16>>, x: u32, y: u32) -> u16 {
    unsafe { image.unsafe_get_pixel(x, y)[0] }
}
"""

ORACLE = r"""
use image::{ImageBuffer, Rgb, Rgba};
use probe::{gray_at, rgb_at, wide_at};

fn main() {
    let gray = ImageBuffer::from_vec(3, 2, vec![3u8, 5, 7, 11, 13, 17]).unwrap();
    let rgb = ImageBuffer::from_vec(2, 2, vec![3u8, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41]).unwrap();
    let wide = ImageBuffer::from_vec(2, 1, vec![513u16, 1027, 2051, 4099, 8195, 16391, 32771, 65535]).unwrap();
    for (x, y) in [(0, 0), (2, 0), (1, 1)] {
        println!("{}", gray_at(&gray, x, y));
    }
    for (x, y) in [(0, 0), (1, 0), (0, 1)] {
        println!("{}", rgb_at(&rgb, x, y));
    }
    println!("{}", wide_at(&wide, 0, 0));
    println!("{}", wide_at(&wide, 1, 0));
}
"""


@unittest.skipUnless(IMAGE and installed(), "requires BA_IMAGE_CHECKOUT and the pinned tools")
class MirTransparentSlice(unittest.TestCase):
    def test_cross_crate_transparent_slice_read_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'image={{path={json.dumps(IMAGE)}, default-features=false}}\n'
            )
            (root / "src/lib.rs").write_text(CLIENT_SOURCE)
            port = root / "port"
            result = subprocess.run([*CLI, manifest, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["gray_at", "rgb_at", "wide_at"]:
                self.assertIsNone(items[name]["todo"], items[name])

            (root / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root, text=True, capture_output=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            values = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(values), 8)

            cicp = (
                "Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, "
                "transfer: .SRgb, luminance: .NonConstant }"
            )
            gray = (
                "Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 3u32, height: 2u32, "
                f"_phantom: (), color: {cicp}, data: [3u8, 5u8, 7u8, 11u8, 13u8, 17u8] }}"
            )
            rgb = (
                "Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> { width: 2u32, height: 2u32, "
                f"_phantom: (), color: {cicp}, data: [3u8, 5u8, 7u8, 11u8, 13u8, 17u8, "
                "19u8, 23u8, 29u8, 31u8, 37u8, 41u8] }"
            )
            wide = (
                "Ext_image__ImageBuffer<Ext_image__Rgba<u16>, Vec<u16>> { width: 2u32, height: 1u32, "
                f"_phantom: (), color: {cicp}, data: [513u16, 1027u16, 2051u16, 4099u16, "
                "8195u16, 16391u16, 32771u16, 65535u16] }"
            )
            lines = [
                "namespace baport",
                "",
                'test "cross crate transparent image pixel reads" {',
                f"    let gray = {gray}",
                f"    let rgb = {rgb}",
                f"    let wide = {wide}",
                f"    assert gray_at(gray, 0u32, 0u32) == {values[0]}u8",
                f"    assert gray_at(gray, 2u32, 0u32) == {values[1]}u8",
                f"    assert gray_at(gray, 1u32, 1u32) == {values[2]}u8",
                f"    assert rgb_at(rgb, 0u32, 0u32) == {values[3]}u8",
                f"    assert rgb_at(rgb, 1u32, 0u32) == {values[4]}u8",
                f"    assert rgb_at(rgb, 0u32, 1u32) == {values[5]}u8",
                f"    assert wide_at(wide, 0u32, 0u32) == {values[6]}u16",
                f"    assert wide_at(wide, 1u32, 0u32) == {values[7]}u16",
                "}",
            ]
            (port / "transparent_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "transparent_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
