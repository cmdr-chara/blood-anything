"""Rust-oracle checks for lazy mapped exact-size cursors consumed by HDR."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed
from test_typed import installed as rustc_installed


ORACLE = r"""
use image::{codecs::hdr::HdrEncoder, ExtendedColorType, ImageEncoder, ImageError, Rgb};

fn main() {
    for (width, height, count) in [(1usize, 1usize, 2usize), (8, 2, 17), (2, 0, 0)] {
        let pixels: Vec<_> = (0..count).map(|i| Rgb(match i % 4 {
            0 => [1.0_f32, 0.5, 0.25],
            1 => [-1.0, 0.0, 0.0],
            2 => [0.125, 0.25, 0.375],
            _ => [8.0, 4.0, 2.0],
        })).collect();
        let mut bytes = vec![47];
        for pixel in &pixels {
            for c in pixel.0 { bytes.extend_from_slice(&c.to_ne_bytes()); }
        }
        bytes.extend_from_slice(&[21, 22]);
        let mut packed = Vec::new();
        let mut raw = Vec::new();
        HdrEncoder::new(&mut packed).encode(&pixels, width, height).unwrap();
        HdrEncoder::new(&mut raw).write_image(&bytes[1..], width as u32, height as u32,
            ExtendedColorType::Rgb32F).unwrap();
        assert_eq!(packed, raw);
        let channels: Vec<_> = pixels.iter().map(|p| p.0).collect();
        println!("{width}|{height}|{channels:?}|{bytes:?}|{packed:?}");
    }
    let mut sink = Vec::new();
    let result = HdrEncoder::new(&mut sink).write_image(&[1, 2, 3], 1, 1, ExtendedColorType::Rgb8);
    assert!(matches!(result, Err(ImageError::Unsupported(_))));
    assert!(sink.is_empty());
}
"""

# The encoder consumes its writer. A second run fails at the final byte, so a
# missing suffix cannot pass simply because the successful run returned Ok.
WRITER = r"""
namespace baport
priv struct HdrSink { expected: Vec<u8>, at: u64, stop: bool }
impl BaTrait_std_io_Write for HdrSink {
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> { assert false }
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        assert arg1.len() > 0u64 && arg0.at < arg0.expected.len()
        assert arg1[0] == arg0.expected[arg0.at]
        arg0.at = arg0.at + 1u64
        if arg0.stop && arg0.at == arg0.expected.len() {
            return .Err(BaIoError { kind: .InvalidData, message: "reached final byte" })
        }
        .Ok(1u64)
    }
}
"""


def vector(values):
    return "[" + ", ".join(f"{n}u8" for n in values) + "]"


def probes(oracle, names):
    output = [WRITER]
    for index, row in enumerate(oracle.splitlines()):
        width, height, channels, raw, expected = map(json.loads, row.split("|"))
        pixels = ", ".join(
            "Rgb<f32> { field0: [" + ", ".join(f"{x}f32" for x in rgb) + "] }"
            for rgb in channels
        )
        for operation, declaration, args in [
            ("encode", f"let pixels: Vec<Rgb<f32>> = [{pixels}]", f"pixels, {width}, {height}"),
            ("write_image", f"let data: Vec<u8> = {vector(raw)}", f"data[1..], {width}, {height}, .Rgb32F"),
        ]:
            for stop, check in [
                ("false", ".Ok(()) => true"),
                ("true", '.Err(e) => match e.value { .IoError { field0: io } => io.message == "reached final byte", _ => false }'),
            ]:
                output.append(f"""
test "HDR {operation} {index} fail {stop}" {{
    {declaration}
    let sink = HdrSink {{ expected: {vector(expected)}, at: 0, stop: {stop} }}
    let encoder = HdrEncoder<HdrSink> {{ w: move sink }}
    let result = provide {{ BaFfi }} {{ try {names[operation]}(move encoder, {args}) }}
    assert match result {{ {check}, _ => false }}
}}""")
    output.append(f"""
test "reject unsupported color before any writes" {{
    let sink = HdrSink {{ expected: [], at: 0, stop: false }}
    let encoder = HdrEncoder<HdrSink> {{ w: move sink }}
    let result = provide {{ BaFfi }} {{ try {names['write_image']}(move encoder, [1u8, 2u8, 3u8], 1, 1, .Rgb8) }}
    assert match result {{ .Err(e) => match e.value {{ .Unsupported {{ field0: reason }} =>
        match reason.kind {{ .Color {{ field0: .Rgb8 }} => true, _ => false }}, _ => false }}, _ => false }}
}}""")
    return "\n".join(output)


SMALL = r"""
use std::io::{self, Write};
pub struct Sink<W> { pub w: W }
fn project(x: u8) -> u8 { assert!(x < 255); x + 1 }
impl<W: Write> Sink<W> {
    pub fn flush(&mut self) -> io::Result<()> { self.w.flush() }
    fn consume(mut self, mut input: impl ExactSizeIterator<Item = u8>) -> io::Result<()> {
        self.w.write_all(&[input.len() as u8])?;
        let mut first = vec![0u8; 1];
        for (dst, item) in first.iter_mut().zip(&mut input) { *dst = item; }
        self.w.write_all(&first)?;
        for item in input { self.w.write_all(&[item])?; }
        Ok(())
    }
    pub fn lazy(self, data: &[u8]) -> io::Result<()> {
        self.consume(data.iter().map(|&x| project(x)))
    }
    pub fn captured(self, data: &[u8], add: u8) -> io::Result<()> {
        self.consume(data.iter().map(|&x| project(x + add)))
    }
    pub fn caught(self, data: &[u8]) -> io::Result<()> {
        let _ = self.consume(data.iter().map(|&x| project(x)));
        Ok(())
    }
    pub fn exclusive(self, data: &mut [u8]) -> io::Result<()> {
        self.consume(data.iter_mut().map(|x| { *x += 1; project(*x) }))
    }
}
"""


class MappedExact(unittest.TestCase):
    def native(self, root, port, probes, count):
        (port / "probe_test.blood").write_text(probes)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", root / "test-db"],
            cwd=port, text=True, capture_output=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
        )
        log = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, log[-3000:])
        self.assertIn(f"executed={count}", log)

    @unittest.skipUnless(rustc_installed(), "requires Blood and the pinned nightly")
    def test_lazy_and_refusals(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source, port = root / "sample.rs", root / "port"
            source.write_text(SMALL)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            rows = {r["rust"].split("::")[-1]: r for r in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertTrue(rows["captured"]["todo"])
            self.assertTrue(rows["exclusive"]["todo"])
            self.assertTrue(rows["caught"]["todo"])
            self.assertIsNone(rows["lazy"]["todo"])
            self.native(root, port, WRITER + f"""
test "writer failure prevents evaluating the first projection" {{
    let sink = HdrSink {{ expected: [1u8], at: 0, stop: true }}
    let encoder = Sink<HdrSink> {{ w: move sink }}
    let result = try {rows['lazy']['name']}(move encoder, [255u8])
    assert match result {{ .Err(_) => true, _ => false }}
}}""", 1)

    @unittest.skipUnless(installed(), "requires Blood, pinned nightly and BA_IMAGE_CHECKOUT")
    def test_image(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f"""
[package]
name = "hdr-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(IMAGE.resolve()))}, default-features = false, features = ["hdr"] }}
""")
            oracle = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True,
            )
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            rows = json.loads((port / "translation.json").read_text())["functions"]
            names = {}
            for method in ["encode", "write_image"]:
                row, = [r for r in rows if "hdr::encoder::HdrEncoder" in r["rust"] and r["rust"].endswith("::" + method)]
                self.assertIsNone(row["todo"])
                self.assertEqual(row["needs"], ["BaFfi"])
                names[method] = row["name"]
            self.native(root, port, probes(oracle, names), 13)
