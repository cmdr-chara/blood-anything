"""Differential proof for forwarding a dyn Read object into BWBit::from_bytes."""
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


# The witness deliberately overrides read_exact. That is the operation a Rust
# trait object really dispatches; it also lets the oracle count virtual calls
# and control exactly how many bytes are consumed before an error.
RUST_ORACLE = r"""
use std::io::{self, Read};

#[derive(Debug)]
enum ImageError {
    Io(io::ErrorKind),
    SampleOutOfBounds(u8),
}
impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self { ImageError::Io(e.kind()) }
}
impl From<DecoderError> for ImageError {
    fn from(e: DecoderError) -> Self {
        match e { DecoderError::SampleOutOfBounds(v) => ImageError::SampleOutOfBounds(v) }
    }
}
enum DecoderError { SampleOutOfBounds(u8) }
type ImageResult<T> = Result<T, ImageError>;

struct U8;
impl U8 {
    fn from_bytes(
        reader: &mut dyn Read,
        output_buf: &mut [u8],
        _width: u32,
        _height: u32,
        _components: u32,
    ) -> ImageResult<()> {
        reader.read_exact(output_buf)?;
        Ok(())
    }
}
struct BWBit;
impl BWBit {
    fn from_bytes(
        reader: &mut dyn Read,
        output_buf: &mut [u8],
        width: u32,
        height: u32,
        components: u32,
    ) -> ImageResult<()> {
        U8::from_bytes(reader, output_buf, width, height, components)?;
        if let Some(val) = output_buf.iter().find(|&val| *val > 1) {
            return Err(ImageError::SampleOutOfBounds(*val));
        }
        Ok(())
    }
}

struct Log { data: Vec<u8>, at: usize, calls: u64 }
impl Read for Log {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let available = self.data.len() - self.at;
        let count = available.min(buf.len());
        for i in 0..count {
            buf[i] = self.data[self.at];
            self.at += 1;
        }
        Ok(count)
    }
    fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.calls += 1;
        let available = self.data.len() - self.at;
        let count = available.min(buf.len());
        for i in 0..count {
            buf[i] = self.data[self.at];
            self.at += 1;
        }
        if count < buf.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

fn run(data: &[u8], len: usize) -> (u64, Vec<u8>, usize, u64) {
    let mut log = Log { data: data.to_vec(), at: 0, calls: 0 };
    let mut output = vec![9u8; len];
    let result = BWBit::from_bytes(&mut log, &mut output, 0, 0, 1);
    let code = match result {
        Ok(()) => 0,
        Err(ImageError::Io(io::ErrorKind::UnexpectedEof)) => 1,
        Err(ImageError::SampleOutOfBounds(v)) => 1000 + v as u64,
        Err(_) => 99,
    };
    (code, output, log.at, log.calls)
}

fn report(data: &[u8], len: usize) {
    let (code, output, at, calls) = run(data, len);
    let bytes = output.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    println!("{code}|{bytes}|{at}|{calls}");
}
"""

BLOOD_PREAMBLE = r"""
priv struct PnmLog { data: Vec<u8>, at: u64, calls: u64 }
impl BaTrait_std_io_Read for PnmLog {
    fn read(mut arg0: Self, mut arg1: [u8]) -> std.Result<u64, BaIoError> {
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
    fn read_exact(mut arg0: Self, mut arg1: [u8]) -> std.Result<(), BaIoError> {
        arg0.calls = arg0.calls + 1u64
        let available: u64 = arg0.data.len() - arg0.at
        let count: u64 = if available < arg1.len() { available } else { arg1.len() }
        let i: u64 = 0u64
        while i < count {
            arg1[i] = arg0.data[arg0.at]
            arg0.at = arg0.at + 1u64
            i = i + 1u64
        }
        if count < arg1.len() {
            return .Err(BaIoError { kind: .UnexpectedEof, message: "eof" })
        }
        .Ok(())
    }
}
fn bwbit_code(move result: std.Result<(), BaError0>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match e.value {
            .IoError { field0 } => match field0.kind {
                .UnexpectedEof => 1u64,
                _ => 99u64
            },
            .Decoding { field0 } => match field0.underlying {
                .Some(.AsDecoderError_4 { value }) => match value {
                    .SampleOutOfBounds { field0: v } => 1000u64 + v.to_u64(),
                    _ => 98u64
                },
                _ => 97u64
            },
            _ => 96u64
        }
    }
}
"""


def rust_rows(root):
    source = root / "oracle.rs"
    cases = [
        ("[0u8, 1u8, 0u8]", 3),
        ("[0u8, 2u8, 1u8]", 3),
        ("[2u8]", 3),
        ("[0u8, 1u8]", 0),
        ("[1u8]", 1),
    ]
    main = "fn main() {\n" + "\n".join(f"    report(&{data}, {length});" for data, length in cases) + "\n}\n"
    source.write_text(RUST_ORACLE + main)
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    lines = subprocess.check_output([binary], text=True).splitlines()
    assert len(lines) == len(cases)
    return list(zip(cases, lines))


def blood_case(index, data, length, expected):
    code, bytes_text, at, calls = expected.split("|")
    values = data[1:-1].replace("u8", "")
    initial = ", ".join(["9u8"] * length)
    out_type = "Vec<u8>" if length else "Vec<u8>"
    return f"""
test "bwbit forwarding case {index}" {{
    let input{index}: Vec<u8> = [{values}]
    let log{index} = PnmLog {{ data: input{index}, at: 0u64, calls: 0u64 }}
    let output{index}: {out_type} = [{initial}]
    let result{index} = try codecs__pnm__decoder__BWBit_from_bytes<PnmLog>(mut log{index}, mut output{index}[..], 0u32, 0u32, 1u32)
    assert bwbit_code(move result{index}) == {code}u64
    assert log{index}.at == {at}u64
    assert log{index}.calls == {calls}u64
    assert output{index}.len() == {length}u64
    {chr(10).join(f"assert output{index}[{i}] == {byte}u8" for i, byte in enumerate(bytes_text.split(',')) if byte)}
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmBWBitForwarding(unittest.TestCase):
    def test_bwbit_from_bytes_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["codecs__pnm__decoder__BWBit_from_bytes"])
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, data, length, expected) for i, ((data, length), expected) in enumerate(rows))
            (port / "bwbit_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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
            self.assertIn("executed=5 passed=5 failed=0", run.stdout + run.stderr)

    def test_forwarding_is_typed_and_static(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::{self, Read, Write};
fn read_inner(reader: &mut dyn Read, buf: &mut [u8]) -> io::Result<()> {
    reader.read_exact(buf)
}
pub fn mismatched(reader: &mut dyn Write, buf: &mut [u8]) -> io::Result<()> {
    read_inner(reader as *mut dyn Write as *mut dyn Read, buf)
}
""")
            # The cast above is rejected by rustc before translation, so this
            # probe instead uses a type-checked indirect witness below.
            source.write_text(r"""
use std::io::{self, Read, Write};
trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}
fn read_inner(reader: &mut dyn Read, buf: &mut [u8]) -> io::Result<()> {
    reader.read_exact(buf)
}
fn write_inner(writer: &mut dyn Write, buf: &[u8]) -> io::Result<()> {
    writer.write_all(buf)
}
pub fn correct(reader: &mut dyn Read, buf: &mut [u8]) -> io::Result<()> {
    read_inner(reader, buf)
}
pub fn unrelated(writer: &mut dyn Write, buf: &[u8]) -> io::Result<()> {
    write_inner(writer, buf)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["correct"])
            self.assertIsNone(functions["unrelated"])
            generated = (port / "port.blood").read_text()
            correct = generated[generated.index("pub fn correct"):]
            unrelated = generated[generated.index("pub fn unrelated"):]
            self.assertIn("BaTrait_std_io_Read", correct)
            self.assertIn("BaTrait_std_io_Write", unrelated)
            self.assertNotIn("BaTrait_std_io_Write", correct.split("\n}\n", 1)[0])
            self.assertNotIn("BaTrait_std_io_Read", unrelated.split("\n}\n", 1)[0])


if __name__ == "__main__":
    unittest.main()
