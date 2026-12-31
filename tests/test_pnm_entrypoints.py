"""Rust oracles for the public PNM codec and its two mutable loans."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import BLOOD_PREAMBLE as READER
from test_pnm_checked_headers import BLOOD_PREAMBLE as SINK
from test_pnm_write_image import CLI, IMAGE, TOOLCHAIN, installed, rust_array


# Magic, width, maximum sample, raster. Include short and malformed inputs
# after a successful prefix so the state of both mutable arguments matters.
READ = [
    (1, 4, 1, b"0110"),
    (4, 5, 1, b"\x60"),
    (2, 4, 6, b"0 1 3 6"),
    (5, 4, 10, bytes([0, 1, 9, 10])),
    (2, 3, 1000, b"1 255 1000"),
    (5, 3, 4095, b"\x01\x00\x07\xff\x0f\xff"),
    (6, 1, 255, b"\x01\x14\xff"),
    (3, 1, 7, b"0 2 7"),
    (5, 4, 255, b"\x11\x55"),
    (2, 3, 255, b"2 X"),
]
WRITE = [
    ("L8", 3, [0, 127, 255], 0),
    ("Rgb16", 1, [1, 2, 3, 4, 5, 6], 0),
    ("L16", 3, [0, 1, 255, 0, 255, 255], 1),
    ("L8", 2, [1], 0),
]


def read_case(magic, width, maximum, data):
    kind = "Bitmap" if magic in (1, 4) else "Graymap" if magic in (2, 5) else "Pixmap"
    encoding = "Ascii" if magic < 4 else "Binary"
    sample = "U8" if maximum < 256 else "U16"
    variant = {"Bitmap": "PbmBit", "Graymap": "Gray" + sample, "Pixmap": "RGB" + sample}[kind]
    size = width * (3 if kind == "Pixmap" else 1) * (1 if maximum < 256 else 2)
    extra = {"Bitmap": "", "Graymap": f", maxwhite: {maximum}", "Pixmap": f", maxval: {maximum}"}[kind]
    maximum_text = "" if kind == "Bitmap" else f"{maximum}\n"
    header = f"P{magic}\n{width} 1\n{maximum_text}".encode()
    record = (f".{kind} {{ field0: {kind}Header {{ width: {width}, height: 1, "
              f"encoding: .{encoding}{extra} }} }}")
    return header, size, record, variant


def oracle(root):
    (root / "src").mkdir()
    (root / "Cargo.toml").write_text(
        '[package]\nname = "pnm-entry"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
        f'[dependencies]\nimage = {{ path = "{IMAGE.resolve()}", default-features = false, features = ["pnm"] }}\n'
    )
    source = [r"""
use image::codecs::pnm::{PnmDecoder, PnmEncoder};
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageError};
use std::io::{self, Read};

struct Reader<'a>(&'a [u8]);
impl Read for Reader<'_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> { self.0.read(data) }
}

fn main() {
"""]
    for case in READ:
        header, size, _, _ = read_case(*case)
        source.append(f"""
    let data = {rust_array(header + case[-1], "u8")};
    let mut decoder = PnmDecoder::new(Reader(&data)).unwrap();
    let mut out = vec![9u8; {size}];
    let status = match decoder.read_image(&mut out) {{
        Ok(info) => format!("{{:?}}", info.original_color_type.unwrap()),
        Err(ImageError::IoError(_)) => "IoError".into(),
        Err(ImageError::Decoding(_)) => "Decoding".into(),
        Err(e) => panic!("{{e:?}}"),
    }};
    let at = {len(case[-1])} - decoder.into_inner().0.0.len();
    println!("{{status}}|{{at}}|{{out:?}}");
""")
    for color, width, data, offset in WRITE:
        source.append(f"""
    #[repr(align(2))] struct Aligned{color}{width}([u8; {len(data) + offset}]);
    let input = Aligned{color}{width}({rust_array([0] * offset + data, "u8")});
    let pixels = &input.0[{offset}..];
    let mut out = Vec::new();
    let color = ExtendedColorType::{color};
    let ok = PnmEncoder::new(&mut out).encode(pixels, {width}, 1, color).is_ok();
    if ok {{
        let mut other = Vec::new();
        PnmEncoder::new(&mut other).write_image(pixels, {width}, 1, color).unwrap();
        assert_eq!(other, out);
    }}
    println!("{{ok}}|{{out:?}}");
""")
    (root / "src/main.rs").write_text("".join(source) + "}\n")
    return subprocess.check_output(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


def read_test(i, case, row):
    _, size, record, variant = read_case(*case)
    status, at, expected = row.split("|")
    if status in {"IoError", "Decoding"}:
        check = f".Err(e) => match move e.value {{ .{status} {{ field0: _ }} => true, _ => false }}"
    else:
        check = f".Ok(info) => match info.original_color_type {{ .Some(.{status}) => true, _ => false }}"
    return f"""
test "decode PNM {i}" {{
    let input = PnmLog {{ data: {list(case[-1])}, at: 0, calls: 0 }}
    let header = PnmHeader {{ decoded: {record}, encoded: .None }}
    let decoder = PnmDecoder<PnmLog> {{ reader: move input, header: move header, tuple: .{variant} }}
    let output: Vec<u8> = {[9] * size}
    let result = try codecs__pnm__decoder__PnmDecoder_R__read_image<PnmLog>(mut decoder, mut output[..])
    let valid = match move result {{ {check}, _ => false }}
    assert valid
    assert decoder.reader.at == {at}u64
    let expected: Vec<u8> = {expected}
    for i in 0u64..expected.len() {{ assert output[i] == expected[i] }}
}}
"""


def write_test(i, case, row):
    color, width, data, offset = case
    ok, expected = row.split("|")
    entry = ""
    if ok == "true":
        entry = f"""
        let next = PnmEncoder<HeaderSink> {{ writer: log, header: .Dynamic }}
        let written = try codecs__pnm__encoder__PnmEncoder_W__write_image<HeaderSink>(
            move next, input[{offset}..], {width}u32, 1u32, .{color})
        assert written is .Ok(_)
"""
    return f"""
test "encode PNM {i}" {{
    let input: Vec<u8> = {[0] * offset + data}
    let log = HeaderSink {{ data: [0u8; 128], len: 0 }}
    let encoder = PnmEncoder<HeaderSink> {{ writer: log, header: .Dynamic }}
    let sample = codecs__pnm__encoder__FlatSamples__a__from(input[{offset}..])
    provide {{ Reserve }} {{
        let result = try codecs__pnm__encoder__PnmEncoder_W__encode<HeaderSink>(
            mut encoder, sample, {width}u32, 1u32, .{color})
        let success = match move result {{ .Ok(_) => true, _ => false }}
        assert success == {ok}
        {entry}
    }}
    let expected: Vec<u8> = {expected}
    assert encoder.writer.len == expected.len()
    for i in 0u64..expected.len() {{ assert encoder.writer.data[i] == expected[i] }}
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and image")
class PnmEntrypoints(unittest.TestCase):
    def test_public_paths(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual(len(rows), len(READ) + len(WRITE))
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("read_samples", "read_image"):
                self.assertIsNone(todos[f"codecs__pnm__decoder__PnmDecoder_R__{name}"])
            for name in ("encode", "write_image"):
                self.assertIsNone(todos[f"codecs__pnm__encoder__PnmEncoder_W__{name}"])
            lines = ["namespace baport", READER, SINK]
            lines.extend(read_test(i, case, rows[i]) for i, case in enumerate(READ))
            lines.extend(write_test(i, case, rows[len(READ) + i]) for i, case in enumerate(WRITE))
            (port / "entry_test.blood").write_text("\n".join(lines))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output[:3000])
            self.assertIn(f"executed={len(rows)} passed={len(rows)} failed=0 skipped=0 refused=0", output)

    def test_open_dispatch_and_effectful_conversion_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(r"""
use std::io::{self, Read};

pub trait Open {
    fn fill(source: &mut dyn Read, buf: &mut [u8]) -> io::Result<()>;
}
pub struct Holder<R> { stream: R }
pub fn open<R: Read, S: Open>(holder: &mut Holder<R>, buf: &mut [u8]) -> io::Result<()> {
    S::fill(&mut holder.stream, buf)
}

#[derive(Clone, Copy)]
pub enum Block<'a> { Bytes(&'a [u8]) }
impl<'a> From<&'a [u8]> for Block<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        assert!(!bytes.is_empty());
        Self::Bytes(bytes)
    }
}
pub fn convert<'a, S: Into<Block<'a>>>(data: S) -> usize {
    let block = data.into();
    match block { Block::Bytes(bytes) => bytes.len() }
}
pub fn effect(bytes: &[u8]) -> usize { convert(bytes) }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(todos["open"])
            self.assertIsNotNone(todos["effect"])
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True, capture_output=True)
