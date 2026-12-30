"""Direct Rust/Blood comparison for image's private PNG row copier."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


def blood_u8s(values):
    return "[" + ", ".join(f"{value}u8" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImagePngCopyPixelBytes(unittest.TestCase):
    def test_private_row_copier_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/codecs/png.rs").read_text()
        start = source.index("fn copy_pixel_bytes")
        end = source.index("\nfn clear_pixel_region", start)
        exact = source[start:end].strip()
        self.assertIn("chunks_exact_mut(bytes_per_row)", exact)
        self.assertIn("target[..bytes_per_copy].copy_from_slice(src);", exact)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["copy_pixel_bytes"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(f"""
use image::{{ColorType, ImageLayout}};
use image::math::Rect;

{exact}

fn main() {{
    let layout = ImageLayout::new(4, 4, ColorType::Rgb8);
    let region = Rect {{ x: 1, y: 1, width: 2, height: 2 }};
    let mut bytes = Vec::new();
    for index in 0..48u8 {{ bytes.push(90u8 + index % 9); }}
    let mut from = Vec::new();
    for index in 0..12u8 {{ from.push(1u8 + index); }}
    copy_pixel_bytes(&mut bytes, &layout, &from, &region);
    println!("copy={{:?}}", bytes);

    let zero_region = Rect {{ x: 0, y: 0, width: 1, height: 1 }};
    let mut zero = vec![77u8; 48];
    copy_pixel_bytes(&mut zero, &layout, &from, &zero_region);
    println!("zero={{:?}}", zero);
}}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "image-png-copy-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            rows = dict(line.split("=", 1) for line in oracle.stdout.splitlines())
            def arr(key):
                inner = rows[key].strip("[]")
                return "[" + ", ".join(part.strip() + "u8" for part in inner.split(",")) + "]"
            initial = blood_u8s([90 + index % 9 for index in range(48)])
            source_values = blood_u8s(range(1, 13))
            zeros = blood_u8s([77] * 48)
            (port / "png_copy_test.blood").write_text(f"""namespace baport
test "real PNG copy_pixel_bytes" {{
    let bytes = {initial}
    let layout = ImageLayout {{ color: ColorType.Rgb8, width: 4u32, height: 4u32 }}
    copy_pixel_bytes(mut bytes, layout, {source_values}, Rect {{ x: 1u32, y: 1u32, width: 2u32, height: 2u32 }})
    assert bytes == {arr("copy")}
    let zero = {zeros}
    copy_pixel_bytes(mut zero, layout, {source_values}, Rect {{ x: 0u32, y: 0u32, width: 1u32, height: 1u32 }})
    assert zero == {arr("zero")}
}}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "png_copy_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
