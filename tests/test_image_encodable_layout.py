"""Compare shared ImageBuffer byte views and native-order sample snapshots."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_field_slice_views import NATIVE
from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


CALLERS = """
/// Read the active samples of a 16-bit image.
pub fn sample_bytes<P: Pixel<Subpixel = u16>>(src: &ImageBuffer<P, Vec<u16>>) -> &[u8] {
    src.subpixels().as_bytes()
}
/// Request the single-channel specialization.
pub fn grey_bytes(src: &ImageBuffer<Luma<u16>, Vec<u16>>) -> &[u8] {
    sample_bytes(src)
}
/// Read a packed float image.
pub fn float_bytes(src: &Rgb32FImage) -> &[u8] {
    src.subpixels().as_bytes()
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageEncodableLayout(unittest.TestCase):
    def test_sample_bytes_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            crate = root / "image"
            shutil.copytree(checkout / "src", crate / "src")
            for name in ("Cargo.toml", "Cargo.lock", "README.md"):
                if (checkout / name).exists():
                    shutil.copy(checkout / name, crate)
            for name in ("examples", "benches", "tests"):
                (crate / name).symlink_to(checkout / name, target_is_directory=True)
            with (crate / "src/lib.rs").open("a") as output:
                output.write(CALLERS)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("_u8__as_bytes", "_u16__as_bytes", "_f32__as_bytes",
                         "sample_bytes", "grey_bytes", "float_bytes"):
                self.assertIsNone(items[name]["todo"])
            self.assertIn("fn _u8__as_bytes(this: [u8]) -> [u8] from { this }",
                          (port / "port.blood").read_text())

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use image::{EncodableLayout, ImageBuffer, Luma, Rgb32FImage};

fn compare(name: &str, ty: &str, data: &str, expected: &[u8], w: u32, h: u32) {
    println!("test \"{name} {w} {h}\" {{");
    println!("    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
    println!("    let source = ImageBuffer<{ty}> {{ width: {w}, height: {h}, _phantom: (), color: rgb, data: {data} }}");
    println!("    let bytes = {name}(source)");
    println!("    let expected: Vec<u8> = {expected:?}");
    println!("    assert bytes == expected");
    println!("}}");
}

fn main() {
    let data = [0u8, 1, 127, 128, 255];
    let out = <[u8] as EncodableLayout>::as_bytes(&data);
    println!("test \"real u8 EncodableLayout as_bytes\" {{");
    println!("    let result = _u8__as_bytes([0u8, 1u8, 127u8, 128u8, 255u8])");
    println!("    assert result.len() == {}u64", out.len());
    for (index, value) in out.iter().enumerate() {
        println!("    assert result[{index}u64] == {value}u8");
    }
    println!("}}");
    let words = vec![0, 1, 0x0102, 0x80ff, 65535, 701, 9];
    let bits: [u32; 19] = [
        0, 0x80000000, 0x7fc01234, 1, 0x7f800000, 0xff800000, 0x7f801234,
        0x3f800000, 0x80000001, 0x3dcccccd, 0x00800000, 0x007fffff, 0x7f7fffff,
        0xff7fffff, 0xffc05678, 0x40490fdb, 0x12345678, 0x89abcdef, 123,
    ];
    let values = bits.map(f32::from_bits);
    let floats = bits.map(|b| format!("f32.from_bits({b}u32)")).join(", ");
    for (w, h) in [(0, 1), (2, 0), (1, 1), (3, 2)] {
        let gray = ImageBuffer::<Luma<u16>, _>::from_raw(w, h, words.clone()).unwrap();
        let expected = image::grey_bytes(&gray);
        assert_eq!(expected, image::sample_bytes(&gray));
        for call in ["sample_bytes<Luma<u16>>", "grey_bytes"] {
            compare(call, "Luma<u16>, Vec<u16>", &format!("{words:?}"), expected, w, h);
        }
        let rgb = Rgb32FImage::from_raw(w, h, values.to_vec()).unwrap();
        compare("float_bytes", "Rgb<f32>, Vec<f32>", &format!("[{floats}]"),
                image::float_bytes(&rgb), w, h);
    }
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "image-encodable-layout-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(crate))}, default-features = false }}
""")
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            luma = NATIVE.split("priv fn lendImage", 1)[0].replace("u8", "u16")
            luma = luma.replace("1u16 }", "1u8 }").replace("CHANNEL_COUNT() -> u16", "CHANNEL_COUNT() -> u8")
            (port / "encodable_layout_test.blood").write_text(complete((port / "port.blood").read_text(), luma.replace("255u16", "65535u16") + oracle.stdout))
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "encodable_layout_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn("executed=13 passed=13 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
