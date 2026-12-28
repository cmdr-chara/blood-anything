"""Concrete instantiations of dependency traits on dependency structs."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
use image::{GenericImageView, GrayImage, ImageBuffer, Luma, Pixel};

fn channels<P: Pixel<Subpixel = u8>>(image: &ImageBuffer<P, Vec<u8>>) -> u32 {
    P::CHANNEL_COUNT as u32 + image.width()
}

pub fn caller(image: &GrayImage) -> u32 {
    channels::<Luma<u8>>(image)
}

fn width<I: GenericImageView>(image: &I) -> u32 {
    image.width()
}

pub fn concrete_width(image: &GrayImage) -> u32 {
    width::<GrayImage>(image)
}
"""

ORACLE = r"""
fn main() {
    let image = image::GrayImage::new(7, 3);
    assert_eq!(outprobe::caller(&image), 8);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ExternalDependencyInstance(unittest.TestCase):
    def test_concrete_dependency_struct_uses_rustc_resolved_instance(self):
        image_checkout = os.environ.get("BA_IMAGE_CHECKOUT")
        if not image_checkout:
            self.skipTest("requires BA_IMAGE_CHECKOUT")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(f'''[package]
name = "outprobe"
version = "0.1.0"
edition = "2024"

[dependencies]
image = {{ path = {json.dumps(image_checkout)} }}
''')
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["channels"]["todo"], items["channels"]["todo"])
            self.assertIsNone(items["caller"]["todo"], items["caller"]["todo"])
            self.assertIsNone(items["width"]["todo"], items["width"]["todo"])
            self.assertEqual(items["concrete_width"]["todo"], "concrete trait witness")
            blood = (port / "port.blood").read_text()
            self.assertIn("fn channels__image__Luma_u8_", blood)
            self.assertIn("channels__image__Luma_u8_(image)", blood)

            (port / "dependency_instance_test.blood").write_text('''namespace baport

impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
}

test "dependency trait concrete instance" {
    let image: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 7u32, height: 3u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8] }
    assert channels<Ext_image__Luma<u8>>(image) == 8u32
    assert channels__image__Luma_u8_(image) == 8u32
    assert caller(image) == 8u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "dependency_instance_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
