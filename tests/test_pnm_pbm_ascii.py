"""Differential proof for PBM ASCII raster decoding."""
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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else None


def installed():
    return (
        IMAGE is not None
        and IMAGE.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


# mode 0 normal; 1 Interrupted retry; 2 Interrupted poisons the persistent byte
# slot and the next successful one-byte read consumes without writing;
# 3 immediate InvalidData; 4 InvalidData on the second read.
CASES = [
    (b"0 1\n01", 4, 0),
    (b" \t0\r\n1 ", 2, 0),
    (b"01xxxx", 2, 0),
    (b"", 1, 0),
    (b" \t", 1, 0),
    (b"x", 1, 0),
    (b"1\xff", 2, 0),
    (b"0", 1, 1),
    (b"0", 1, 2),
    (b"0", 1, 3),
    (b"01", 2, 4),
]

RUST_ORACLE = r"""
use std::io::{self, Read};
#[derive(Debug)]
enum ImageError { Io(io::ErrorKind), Decoder(DecoderError) }
#[derive(Debug)]
enum DecoderError { InputTooShort, UnexpectedByteInRaster(u8) }
type ImageResult<T> = Result<T, ImageError>;
impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self { ImageError::Io(e.kind()) }
}
impl From<DecoderError> for ImageError {
    fn from(e: DecoderError) -> Self { ImageError::Decoder(e) }
}
fn pbm_from_ascii(reader: &mut dyn Read, output_buf: &mut [u8]) -> ImageResult<()> {
    #[allow(clippy::unbuffered_bytes)]
    let mut bytes = reader.bytes();
    for b in output_buf {
        loop {
            let byte = bytes
                .next()
                .ok_or_else::<ImageError, _>(|| DecoderError::InputTooShort.into())??;
            match byte {
                b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r' | b' ' => continue,
                b'0' => *b = 255,
                b'1' => *b = 0,
                c => return Err(DecoderError::UnexpectedByteInRaster(c).into()),
            }
            break;
        }
    }
    Ok(())
}
struct Log { data: Vec<u8>, at: usize, calls: u64, mode: u64 }
impl Log {
    fn normal_byte(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let available = self.data.len() - self.at;
        let count = available.min(buf.len());
        for i in 0..count {
            buf[i] = self.data[self.at];
            self.at += 1;
        }
        Ok(count)
    }
}
impl Read for Log {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.mode == 1 && self.calls == 1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.mode == 2 && self.calls == 1 {
            if !buf.is_empty() { buf[0] = b'M'; }
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.mode == 2 && self.calls == 2 {
            if self.at < self.data.len() {
                self.at += 1;
                return Ok(1.min(buf.len()));
            }
            return Ok(0);
        }
        if self.mode == 3 && self.calls == 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.mode == 4 && self.calls == 2 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.normal_byte(buf)
    }
}
fn code(result: &ImageResult<()>) -> u64 {
    match result {
        Ok(()) => 0,
        Err(ImageError::Decoder(DecoderError::InputTooShort)) => 1,
        Err(ImageError::Decoder(DecoderError::UnexpectedByteInRaster(v))) => 2000 + *v as u64,
        Err(ImageError::Io(io::ErrorKind::Interrupted)) => 4,
        Err(ImageError::Io(io::ErrorKind::InvalidData)) => 5,
        Err(_) => 99,
    }
}
fn report(data: &[u8], len: usize, mode: u64) {
    let mut log = Log { data: data.to_vec(), at: 0, calls: 0, mode };
    let mut output = vec![9u8; len];
    let result = pbm_from_ascii(&mut log, &mut output);
    let bytes = output.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    println!("{}|{}|{}|{}", code(&result), bytes, log.at, log.calls);
}
"""

BLOOD_PREAMBLE = r"""
priv struct PbmLog { data: Vec<u8>, at: u64, calls: u64, mode: u64 }
fn PbmLog.normal_byte(mut arg0: PbmLog, mut arg1: [u8]) -> std.Result<u64, BaIoError> {
    let available: u64 = arg0.data.len() - arg0.at
    let count: u64 = if available < arg1.len() { available } else { arg1.len() }
    let i: u64 = 0u64
    while i < count {
        arg1[i] = arg0.data[arg0.at]
        arg0.at = arg0.at + 1u64
        i = i + 1u64
    }
    .Ok(count)
}
impl BaTrait_std_io_Read for PbmLog {
    fn read(mut arg0: Self, mut arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.calls = arg0.calls + 1u64
        if arg0.mode == 1u64 && arg0.calls == 1u64 {
            return .Err(BaIoError { kind: .Interrupted, message: "retry" })
        }
        if arg0.mode == 2u64 && arg0.calls == 1u64 {
            if arg1.len() > 0u64 { arg1[0] = 77u8 }
            return .Err(BaIoError { kind: .Interrupted, message: "retry" })
        }
        if arg0.mode == 2u64 && arg0.calls == 2u64 {
            if arg0.at < arg0.data.len() {
                arg0.at = arg0.at + 1u64
                return .Ok(if arg1.len() < 1u64 { arg1.len() } else { 1u64 })
            }
            return .Ok(0u64)
        }
        if arg0.mode == 3u64 && arg0.calls == 1u64 {
            return .Err(BaIoError { kind: .InvalidData, message: "scripted" })
        }
        if arg0.mode == 4u64 && arg0.calls == 2u64 {
            return .Err(BaIoError { kind: .InvalidData, message: "scripted" })
        }
        arg0.normal_byte(mut arg1)
    }
    fn read_exact(mut arg0: Self, mut arg1: [u8]) -> std.Result<(), BaIoError> {
        if arg0.data.len() - arg0.at < arg1.len() {
            return .Err(BaIoError { kind: .UnexpectedEof, message: "eof" })
        }
        for i in 0u64..arg1.len() { arg1[i] = arg0.data[arg0.at + i] }
        arg0.at = arg0.at + arg1.len()
        .Ok(())
    }
}
fn pbm_error_code(move error: BaError0) -> u64 {
    match move error.value {
        .IoError { field0 } => match field0.kind {
            .Interrupted => 4u64,
            .InvalidData => 5u64,
            _ => 99u64
        },
        .Decoding { field0 } => match field0.underlying {
            .Some(.AsDecoderError_4 { value }) => match value {
                .InputTooShort => 1u64,
                .UnexpectedByteInRaster { field0: v } => 2000u64 + v.to_u64(),
                _ => 98u64
            },
            _ => 97u64
        },
        _ => 96u64
    }
}
fn pbm_code(move result: std.Result<(), BaError0>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => pbm_error_code(move e)
    }
}
"""


def bytes_literal(data):
    return "[" + ", ".join(f"{byte}u8" for byte in data) + "]"


def rust_rows(root):
    main = ["fn main() {"]
    for data, length, mode in CASES:
        vals = ", ".join(str(v) for v in data)
        main.append(f"    report(&[{vals}], {length}, {mode});")
    main.append("}")
    source = root / "oracle.rs"
    source.write_text(RUST_ORACLE + "\n" + "\n".join(main) + "\n")
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    lines = subprocess.check_output([binary], text=True).splitlines()
    assert len(lines) == len(CASES), lines
    return lines


def blood_case(index, data, length, mode, expected):
    code, bytes_text, at, calls = expected.split("|")
    initial = ", ".join(["9u8"] * length)
    byte_assertions = "\n    ".join(
        f"assert output{index}[{i}] == {byte}u8"
        for i, byte in enumerate(bytes_text.split(","))
        if byte
    )
    return f"""
    let input{index}: Vec<u8> = {bytes_literal(data)}
    let log{index} = PbmLog {{ data: input{index}, at: 0u64, calls: 0u64, mode: {mode}u64 }}
    let output{index}: Vec<u8> = [{initial}]
    let result{index} = try codecs__pnm__decoder__PbmBit_from_ascii<PbmLog>(mut log{index}, mut output{index}[..])
    assert pbm_code(move result{index}) == {code}u64
    assert log{index}.at == {at}u64
    assert log{index}.calls == {calls}u64
    assert output{index}.len() == {length}u64
    {byte_assertions}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmPbmAscii(unittest.TestCase):
    def test_pbm_ascii_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["codecs__pnm__decoder__PbmBit_from_ascii"])
            body = ['test "pbm ascii rust oracle" {']
            for index, ((data, length, mode), expected) in enumerate(zip(CASES, rows)):
                body.append(blood_case(index, data, length, mode, expected))
            body.append("}\n")
            (port / "pbm_test.blood").write_text(
                "namespace baport\n" + BLOOD_PREAMBLE + "\n" + "\n".join(body)
            )
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1 failed=0", run.stdout + run.stderr)

    def test_bytes_wrapper_escape_is_not_rewritten(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::Read;
fn sink<T>(value: T) -> usize { std::mem::size_of_val(&value) }
pub fn escaped_bytes(reader: &mut dyn Read) -> usize {
    let bytes = reader.bytes();
    sink(bytes)
}
pub fn hinted_bytes(reader: &mut dyn Read) -> (usize, Option<usize>) {
    let bytes = reader.bytes();
    bytes.size_hint()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(functions["escaped_bytes"])
            self.assertIsNotNone(functions["hinted_bytes"])


if __name__ == "__main__":
    unittest.main()
