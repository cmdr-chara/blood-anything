"""Differential proof for the pinned image expand_palette body."""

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
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text())[1]
IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else None


def installed():
    return IMAGE is not None and IMAGE.exists() and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageExpandPalette(unittest.TestCase):
    def test_expand_palette_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''[package]
name = "expand-palette-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(IMAGE))}, default-features = false }}
''')
            (oracle / "src/main.rs").write_text(r'''use image::{GrayImage, Luma};
fn main() {
    let input = GrayImage::from_raw(3, 2, vec![0, 1, 2, 250, 1, 0]).unwrap();
    let out = input.expand_palette(&[(10, 20, 30), (40, 50, 60)], Some(1));
    assert_eq!(out.width(), 3);
    assert_eq!(out.height(), 2);
    assert_eq!(out.as_raw(), &[
        10,20,30,255, 40,50,60,0, 0,0,0,0,
        0,0,0,0, 40,50,60,0, 10,20,30,255,
    ]);

    let input = GrayImage::from_raw(1, 1, vec![0]).unwrap();
    let out = input.expand_palette(&[], None);
    assert_eq!(out.as_raw(), &[0, 0, 0, 0]);

    let input = GrayImage::from_raw(0, 0, vec![]).unwrap();
    let out = input.expand_palette(&[(1, 2, 3)], Some(0));
    assert!(out.as_raw().is_empty());

    let input = GrayImage::from_raw(2, 1, vec![7, 8]).unwrap();
    let long: Vec<(u8, u8, u8)> = (0..=255u8).map(|i| (i, 255 - i, 9)).collect();
    let out = input.expand_palette(&long, None);
    assert_eq!(out.as_raw(), &[7, 248, 9, 255, 8, 247, 9, 255]);
}
''')
            run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True, timeout=600)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["images::buffer::ImageBuffer::<color::Luma<u8>, std::vec::Vec<u8>>::expand_palette"]["todo"])

            (port / "expand_palette_test.blood").write_text(r'''namespace baport
fn rgb() -> CicpRgb {
    CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
}
fn gray(width: u32, height: u32, move data: Vec<u8>) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    ImageBuffer<Luma<u8>, Vec<u8>> { width: width, height: height, _phantom: (), color: rgb(), data: move data }
}
test "image expand palette" {
    let input = gray(3u32, 2u32, [0u8, 1u8, 2u8, 250u8, 1u8, 0u8])
    let out = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(input, [(10u8, 20u8, 30u8), (40u8, 50u8, 60u8)], .Some(1u8))
    assert out.width == 3u32
    assert out.height == 2u32
    assert out.data == [
        10u8,20u8,30u8,255u8, 40u8,50u8,60u8,0u8, 0u8,0u8,0u8,0u8,
        0u8,0u8,0u8,0u8, 40u8,50u8,60u8,0u8, 10u8,20u8,30u8,255u8,
    ]

    let empty_palette = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(gray(1u32, 1u32, [0u8]), [], .None)
    assert empty_palette.data == [0u8, 0u8, 0u8, 0u8]

    let empty_image = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(gray(0u32, 0u32, []), [(1u8, 2u8, 3u8)], .Some(0u8))
    assert empty_image.data.len() == 0u64
}
''')
            test_path = port / "expand_palette_test.blood"
            long_palette = ", ".join(f"({i}u8, {255 - i}u8, 9u8)" for i in range(256))
            blood_text = test_path.read_text()
            long_case = (
                "    assert empty_image.data.len() == 0u64\n\n"
                "    let long_input = gray(2u32, 1u32, [7u8, 8u8])\n"
                "    let long_out = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(long_input, ["
                + long_palette
                + "], .None)\n"
                "    assert long_out.data == [7u8, 248u8, 9u8, 255u8, 8u8, 247u8, 9u8, 255u8]\n"
                "}\n"
            )
            blood_text = blood_text.replace("    assert empty_image.data.len() == 0u64\n}\n", long_case)
            test_path.write_text(blood_text)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "expand_palette_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
