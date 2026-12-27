"""Direct Rust/Blood comparison for the real ImageBuffer unchecked pixel read."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageUnsafePixel(unittest.TestCase):
    def test_image_buffer_unsafe_get_pixel_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            name = "images__buffer__ImageBuffer_P__Container__unsafe_get_pixel"
            self.assertIsNone(items[name]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use image::{GenericImageView, GrayImage, ImageBuffer, Luma};

fn main() {
    let image: GrayImage = ImageBuffer::from_vec(3, 2, vec![3u8, 5, 7, 11, 13, 17]).unwrap();
    for &(x, y) in &[(0u32, 0u32), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
        println!("{}", unsafe { image.unsafe_get_pixel(x, y) }[0]);
    }
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "image-unsafe-pixel-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            values = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(values), 6)

            cases = [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]
            lines = [
                "namespace baport",
                "",
                "impl BaTrait_traits_Pixel<u8> for Luma<u8> {",
                "    fn CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn HAS_ALPHA() -> bool { false }",
                "    fn apply(mut arg0: Luma<u8>, arg1: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn apply2(mut arg0: Luma<u8>, arg1: Luma<u8>, arg2: (u8, u8) -> u8) -> () { arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0]) }",
                "    fn apply_with_alpha(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }",
                "    fn broadcast(move arg0: u8) -> Luma<u8> { Luma<u8> { field0: [arg0] } }",
                "    fn from_slice(arg0: [u8]) -> Luma<u8> { assert arg0.len() == 1",
                "        Luma<u8> { field0: [arg0[0]] } }",
                "    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Luma<u8> { Luma<u8> { field0: [arg1(arg0.field0[0])] } }",
                "    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }",
                "    fn subpixel_zero() -> u8 { 0u8 }",
                "    fn to_luma_alpha(arg0: Luma<u8>) -> LumaA<u8> { LumaA<u8> { field0: [arg0.field0[0], 255u8] } }",
                "}",
                "",
                'test "real ImageBuffer unchecked pixel read" {',
                "    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }",
                "    let image = ImageBuffer<Luma<u8>, Vec<u8>> { width: 3u32, height: 2u32, _phantom: (), color: rgb, data: [3u8, 5u8, 7u8, 11u8, 13u8, 17u8] }",
            ]
            for (x, y), expected in zip(cases, values):
                lines.append(
                    "    assert images__buffer__ImageBuffer_P__Container__unsafe_get_pixel<u8, Luma<u8>, Vec<u8>>"
                    f"(image, {x}u32, {y}u32).field0[0] == {expected}u8"
                )
            lines.append("}")
            (port / "unsafe_pixel_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "unsafe_pixel_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
