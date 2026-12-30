"""Compare JPEG XMP segments and the size limit with the dependency."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, installed

# The APP1 payload limit is 65,533 bytes, including the 29-byte prefix.
SIZES = [0, 1, 300, 65504, 65505, 70000]


def oracle(root):
    (root / "Cargo.toml").write_text(f"""
[package]
name = "jpeg-segments"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false, features = ["jpeg"] }}
""")
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("""
use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
fn main() {
    for n in [%s] {
        let mut out = Vec::new();
        let mut enc = JpegEncoder::new(&mut out);
        let xmp: Vec<u8> = (0..n).map(|i: usize| (i %% 251) as u8).collect();
        if let Err(e) = enc.set_xmp_metadata(xmp) {
            println!("error {e}");
            continue;
        }
        enc.write_image(&[7], 1, 1, ExtendedColorType::L8).unwrap();
        let at = out.windows(2).position(|w| w == [0xff, 0xe1]).unwrap();
        let len = u16::from_be_bytes([out[at + 2], out[at + 3]]) as usize - 2;
        let data = &out[at + 4..at + 4 + len];
        let sum = data.iter().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(*b as u64));
        println!("ok {len} {sum}");
    }
}
""" % ", ".join(map(str, SIZES)))
    run = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
    if run.returncode:
        raise AssertionError(run.stderr)
    return run.stdout.splitlines()


def blood_cases(rows):
    yield """namespace baport

fn table() -> Ext_jpeg_encoder__huffman__HuffmanTable {
    Ext_jpeg_encoder__huffman__HuffmanTable { lookup_table: [(0u8, 0u16); 256], length: [0u8; 16], values: [] }
}

fn encoder() -> JpegEncoder<u8> {
    JpegEncoder<u8> { encoder: Ext_jpeg_encoder__Encoder<u8> {
        writer: Ext_jpeg_encoder__writer__JfifWriter<u8> { w: 0u8, bit_buffer: 0u64, free_bits: 0i8 },
        density: Ext_jpeg_encoder__PixelDensity { density: (1u16, 1u16), unit: .PixelAspectRatio },
        quality: 75u8, components: [], quantization_tables: [.Default, .Default],
        huffman_tables: [(table(), table()), (table(), table())],
        sampling_factor: .F_1_1, chroma_subsampling_method: .Nearest,
        progressive_scans: .None, restart_interval: .None, optimize_huffman_table: false,
        app_segments: []
    } }
}

fn payload(n: u64) -> Vec<u8> {
    let out: Vec<u8> = []
    let i: u64 = 0
    while i < n { out.push((i % 251).to_u8()); i = i + 1 }
    out
}
"""
    for size, row in zip(SIZES, rows, strict=True):
        call = f"try codecs__jpeg__encoder__JpegEncoder_W__set_xmp_metadata<u8>(mut enc, move payload({size}))"
        kind, rest = row.split(" ", 1)
        if kind == "error":
            check = f"""assert ({call}).is_err()
    assert enc.encoder.app_segments.len() == 0"""
        else:
            length, total = rest.split()
            check = f"""assert ({call}).is_err() == false
    assert enc.encoder.app_segments.len() == 1
    assert enc.encoder.app_segments[0].0 == 1u8
    assert enc.encoder.app_segments[0].1.len() == {length}
    let sum: u64 = 7
    let i: u64 = 0
    while i < enc.encoder.app_segments[0].1.len() {{
        sum = sum.wrapping_mul(31).wrapping_add(enc.encoder.app_segments[0].1[i].to_u64())
        i = i + 1
    }}
    assert sum == {total}u64"""
        yield f"""test "xmp {size} bytes" {{
    let enc = encoder()
    {check}
}}"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageJpegSegments(unittest.TestCase):
    def test_xmp_segments(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual([row.split()[0] for row in rows], ["ok"] * 4 + ["error"] * 2)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True)
            (port / "segments_test.blood").write_text("\n".join(blood_cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "segments.db", "segments_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", run.stdout)
