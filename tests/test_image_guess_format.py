"""Direct Rust/Blood comparison for the real image::guess_format body."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


PNG = [137, 80, 78, 71, 13, 10, 26, 10]
WEBP = [82, 73, 70, 70, 1, 2, 3, 4, 87, 69, 66, 80]
AVIF = [1, 2, 3, 4, 102, 116, 121, 112, 97, 118, 105, 102]
CASES = [
    PNG,
    PNG + [9, 9, 9],
    [255, 216, 255, 0],
    [71, 73, 70, 56, 57, 97],
    [71, 73, 70, 56, 55, 97],
    WEBP,
    WEBP[:-1] + [81],
    AVIF,
    AVIF[:-1],
    [113, 111, 105, 102],
    [80, 54, 10],
    [102, 97, 114, 98, 102, 101, 108, 100],
    [],
    [0],
    [80, 78, 71],
]


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageGuessFormat(unittest.TestCase):
    def test_real_body_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/io/free_functions.rs").read_text()
        self.assertIn("pub fn guess_format(buffer: &[u8]) -> ImageResult<ImageFormat>", source)
        self.assertIn("iter::repeat(&0xFF)", source)
        self.assertIn("static MAGIC_BYTES", source)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run([*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["guess_format"]["todo"], functions["guess_format"]["todo"])
            self.assertIsNone(functions["guess_format_impl"]["todo"], functions["guess_format_impl"]["todo"])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-guess-format-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))} }}
''')
            cases_rs = ",\n".join("&[" + ",".join(map(str, case)) + "]" for case in CASES)
            (root / "src/main.rs").write_text(f'''
use image::ImageFormat;
fn tag(value: image::ImageResult<ImageFormat>) -> u8 {{
    match value {{
        Ok(ImageFormat::Png) => 0,
        Ok(ImageFormat::Jpeg) => 1,
        Ok(ImageFormat::Gif) => 2,
        Ok(ImageFormat::WebP) => 3,
        Ok(ImageFormat::Tiff) => 4,
        Ok(ImageFormat::Bmp) => 5,
        Ok(ImageFormat::Ico) => 6,
        Ok(ImageFormat::Hdr) => 7,
        Ok(ImageFormat::OpenExr) => 8,
        Ok(ImageFormat::Avif) => 9,
        Ok(ImageFormat::Qoi) => 10,
        Ok(ImageFormat::Pnm) => 11,
        Ok(ImageFormat::Farbfeld) => 12,
        Ok(ImageFormat::Tga) => 13,
        Ok(_) => 98,
        Err(_) => 99,
    }}
}}
fn main() {{
    let cases: &[&[u8]] = &[
{cases_rs}
    ];
    for case in cases {{ println!("{{}}", tag(image::guess_format(case))); }}
}}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet", "--release"], cwd=root, capture_output=True, text=True, timeout=240
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            expected = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(expected), len(CASES))

            def blood_bytes(case):
                return "[" + ",".join(f"{byte}u8" for byte in case) + "]"

            tag_match = "{ .Png => 0u8, .Jpeg => 1u8, .Gif => 2u8, .WebP => 3u8, .Tiff => 4u8, .Bmp => 5u8, .Ico => 6u8, .Hdr => 7u8, .OpenExr => 8u8, .Avif => 9u8, .Qoi => 10u8, .Pnm => 11u8, .Farbfeld => 12u8, .Tga => 13u8 }"
            lines = []
            for index, (case, want) in enumerate(zip(CASES, expected, strict=True)):
                lines.append(
                    f"    let tag{index}: u8 = try {{ match (guess_format({blood_bytes(case)})?).clone() {tag_match} }} catch {{ BaError0 {{ .. }} => 99u8 }}\n"
                    f"    assert tag{index} == {want}u8"
                )
            (port / "guess_format_test.blood").write_text(
                'namespace baport\ntest "guess format" {\n' + "\n".join(lines) + "\n}\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "guess_format_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-1800:])
            self.assertIn("executed=1 passed=1", output)


if __name__ == "__main__":
    unittest.main()
