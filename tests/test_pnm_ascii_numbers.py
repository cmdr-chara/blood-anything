"""Differential proof for PNM ASCII sample decoding."""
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


# Cases are byte strings, output-buffer lengths, and scripted reader modes.
# mode 0: normal; 1: one Interrupted retry; 2: Interrupted poisons the byte
# slot and the next successful one-byte read consumes input without writing it;
# 3: immediate non-Interrupted error; 4: non-Interrupted error after one byte.
U8_CASES = [
    (b"123", 0, 0),
    (b"1 23 45", 3, 0),
    (b" \t\n1 \r23\n45 ", 3, 0),
    (b"12#", 1, 0),
    (b"5 x", 2, 0),
    (b"256", 1, 0),
    (b"", 1, 0),
    (b" \t", 1, 0),
    (b"1\xff", 1, 0),
    (b"7", 1, 1),
    (b"7", 1, 2),
    (b"7", 1, 3),
    (b"7ignored", 1, 4),
]
U16_CASES = [
    (b"123", 0, 0),
    (b"1 258", 5, 0),
    (b"300 65535", 4, 0),
    (b"65536", 2, 0),
    (b"12 ", 4, 0),
    (b"300", 2, 4),
]
GENERIC_CASES = [
    (b"42", 0),
    (b"256", 0),
]


RUST_ORACLE = r"""
use std::io::{self, Read};

#[derive(Debug)]
enum ImageError {
    Io(io::ErrorKind),
    Decoder(DecoderError),
}
#[derive(Debug)]
enum DecoderError { InvalidDigit, InputTooShort, Overflow }
type ImageResult<T> = Result<T, ImageError>;
impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self { ImageError::Io(e.kind()) }
}
impl From<DecoderError> for ImageError {
    fn from(e: DecoderError) -> Self { ImageError::Decoder(e) }
}

fn read_separated_ascii<T: TryFrom<u16>>(reader: &mut dyn Read) -> ImageResult<T> {
    let is_separator = |v: &u8| matches!(*v, b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r' | b' ');

    let mut v: u16 = 0;
    let mut had_any = false;
    #[allow(clippy::unbuffered_bytes)]
    for rc in reader
        .bytes()
        .skip_while(|v| v.as_ref().ok().is_some_and(is_separator))
        .take_while(|v| v.as_ref().ok().is_some_and(|c| !is_separator(c)))
    {
        let c = rc?;
        let digit = match c {
            b'0'..=b'9' => u16::from(c - b'0'),
            _ => return Err(DecoderError::InvalidDigit.into()),
        };
        v = v
            .checked_mul(10)
            .ok_or(DecoderError::Overflow)?;
        v = v
            .checked_add(digit)
            .ok_or(DecoderError::Overflow)?;
        had_any = true;
    }

    if !had_any {
        return Err(DecoderError::InputTooShort.into());
    }

    Ok(T::try_from(v).or(Err(DecoderError::Overflow))?)
}

fn u8_from_ascii(reader: &mut dyn Read, output_buf: &mut [u8]) -> ImageResult<()> {
    for b in output_buf {
        *b = read_separated_ascii(reader)?;
    }
    Ok(())
}
fn u16_from_ascii(reader: &mut dyn Read, output_buf: &mut [u8]) -> ImageResult<()> {
    for chunk in output_buf.as_chunks_mut::<2>().0.iter_mut() {
        let v = read_separated_ascii::<u16>(reader)?;
        chunk.copy_from_slice(&v.to_ne_bytes());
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
        Err(ImageError::Decoder(DecoderError::InvalidDigit)) => 2,
        Err(ImageError::Decoder(DecoderError::Overflow)) => 3,
        Err(ImageError::Io(io::ErrorKind::Interrupted)) => 4,
        Err(ImageError::Io(io::ErrorKind::InvalidData)) => 5,
        Err(_) => 99,
    }
}
fn bytes_text(output: &[u8]) -> String {
    output.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}
fn report_u8(data: &[u8], len: usize, mode: u64) {
    let mut log = Log { data: data.to_vec(), at: 0, calls: 0, mode };
    let mut output = vec![9u8; len];
    let result = u8_from_ascii(&mut log, &mut output);
    println!("{}|{}|{}|{}", code(&result), bytes_text(&output), log.at, log.calls);
}
fn report_u16(data: &[u8], len: usize, mode: u64) {
    let mut log = Log { data: data.to_vec(), at: 0, calls: 0, mode };
    let mut output = vec![9u8; len];
    let result = u16_from_ascii(&mut log, &mut output);
    println!("{}|{}|{}|{}", code(&result), bytes_text(&output), log.at, log.calls);
}

struct AsciiValue(u8);
impl TryFrom<u16> for AsciiValue {
    type Error = ();
    fn try_from(v: u16) -> Result<Self, Self::Error> {
        if v <= 255 { Ok(AsciiValue(v as u8)) } else { Err(()) }
    }
}
fn report_generic(data: &[u8], mode: u64) {
    let mut log = Log { data: data.to_vec(), at: 0, calls: 0, mode };
    let result = read_separated_ascii::<AsciiValue>(&mut log);
    let (c, value) = match result {
        Ok(v) => (0, v.0 as u64),
        Err(ImageError::Decoder(DecoderError::InputTooShort)) => (1, 255),
        Err(ImageError::Decoder(DecoderError::InvalidDigit)) => (2, 255),
        Err(ImageError::Decoder(DecoderError::Overflow)) => (3, 255),
        Err(ImageError::Io(io::ErrorKind::Interrupted)) => (4, 255),
        Err(ImageError::Io(io::ErrorKind::InvalidData)) => (5, 255),
        Err(_) => (99, 255),
    };
    println!("{}|{}|{}|{}", c, value, log.at, log.calls);
}
"""


BLOOD_PREAMBLE = r"""
priv struct AsciiLog { data: Vec<u8>, at: u64, calls: u64, mode: u64 }
fn AsciiLog.normal_byte(mut arg0: AsciiLog, mut arg1: [u8]) -> std.Result<u64, BaIoError> {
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
impl BaTrait_std_io_Read for AsciiLog {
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
            let available: u64 = arg0.data.len() - arg0.at
            for i in 0u64..available { arg1[i] = arg0.data[arg0.at + i] }
            arg0.at = arg0.at + available
            return .Err(BaIoError { kind: .UnexpectedEof, message: "eof" })
        }
        for i in 0u64..arg1.len() { arg1[i] = arg0.data[arg0.at + i] }
        arg0.at = arg0.at + arg1.len()
        .Ok(())
    }
}
fn ascii_error_code(move error: BaError0) -> u64 {
    match move error.value {
        .IoError { field0 } => match field0.kind {
            .Interrupted => 4u64,
            .InvalidData => 5u64,
            _ => 99u64
        },
        .Decoding { field0 } => match field0.underlying {
            .Some(.AsDecoderError_4 { value }) => match value {
                .InputTooShort => 1u64,
                .InvalidDigit { field0: _ } => 2u64,
                .Overflow { field0: _ } => 3u64,
                _ => 98u64
            },
            _ => 97u64
        },
        _ => 96u64
    }
}
fn ascii_code(move result: std.Result<(), BaError0>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => ascii_error_code(move e)
    }
}
@derive(Copy)
priv struct AsciiValue { v: u8 }
impl BaTrait_std_convert_TryFrom<()> for AsciiValue {
    fn try_from_u16(move arg0: u16) -> std.Result<Self, ()> {
        if arg0 <= 255u16 { .Ok(AsciiValue { v: arg0.to_u8() }) } else { .Err(()) }
    }
}
"""


def bytes_literal(data):
    return "[" + ", ".join(f"{byte}u8" for byte in data) + "]"


def rust_rows(root):
    source = root / "oracle.rs"
    main = ["fn main() {"]
    for data, length, mode in U8_CASES:
        vals = ", ".join(str(v) for v in data)
        main.append(f"    report_u8(&[{vals}], {length}, {mode});")
    for data, length, mode in U16_CASES:
        vals = ", ".join(str(v) for v in data)
        main.append(f"    report_u16(&[{vals}], {length}, {mode});")
    for data, mode in GENERIC_CASES:
        vals = ", ".join(str(v) for v in data)
        main.append(f"    report_generic(&[{vals}], {mode});")
    main.append("}")
    source.write_text(RUST_ORACLE + "\n" + "\n".join(main) + "\n")
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    lines = subprocess.check_output([binary], text=True).splitlines()
    count = len(U8_CASES) + len(U16_CASES) + len(GENERIC_CASES)
    assert len(lines) == count, lines
    return lines


def output_assertions(index, output_name, bytes_text):
    if not bytes_text:
        return ""
    return "\n    ".join(
        f"assert {output_name}[{i}] == {byte}u8"
        for i, byte in enumerate(bytes_text.split(","))
    )


def blood_case_block(index, family, data, length, mode, expected):
    code, bytes_text, at, calls = expected.split("|")
    initial = ", ".join(["9u8"] * length)
    fn = "codecs__pnm__decoder__U8_from_ascii" if family == "u8" else "codecs__pnm__decoder__U16_from_ascii"
    assertions = output_assertions(index, f"output{index}", bytes_text)
    return f"""
    let input{index}: Vec<u8> = {bytes_literal(data)}
    let log{index} = AsciiLog {{ data: input{index}, at: 0u64, calls: 0u64, mode: {mode}u64 }}
    let output{index}: Vec<u8> = [{initial}]
    let result{index} = try {fn}<AsciiLog>(mut log{index}, mut output{index}[..])
    assert ascii_code(move result{index}) == {code}u64
    assert log{index}.at == {at}u64
    assert log{index}.calls == {calls}u64
    assert output{index}.len() == {length}u64
    {assertions}
"""


def blood_generic_block(index, data, mode, expected):
    code, value, at, calls = expected.split("|")
    return f"""
    let inputg{index}: Vec<u8> = {bytes_literal(data)}
    let logg{index} = AsciiLog {{ data: inputg{index}, at: 0u64, calls: 0u64, mode: {mode}u64 }}
    let resultg{index} = try read_separated_ascii<(), AsciiValue, AsciiLog>(mut logg{index})
    let codeg{index}: u64 = match move resultg{index} {{
        .Ok(v) => {{ assert v.v == {value}u8
            0u64 }},
        .Err(e) => ascii_error_code(move e)
    }}
    assert codeg{index} == {code}u64
    assert logg{index}.at == {at}u64
    assert logg{index}.calls == {calls}u64
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmAsciiNumbers(unittest.TestCase):
    def test_ascii_numbers_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            lines = rust_rows(root)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            for name in [
                "read_separated_ascii",
                "codecs__pnm__decoder__U8_from_ascii",
                "codecs__pnm__decoder__U16_from_ascii",
            ]:
                self.assertIsNone(functions[name], (name, functions[name]))
            instances = {f["name"]: f["todo"] for f in report.get("instances", [])}
            self.assertIsNone(instances["read_separated_ascii__u8"])
            self.assertIsNone(instances["read_separated_ascii__u16"])

            cursor = 0
            u8_rows = lines[cursor:cursor + len(U8_CASES)]
            cursor += len(U8_CASES)
            u16_rows = lines[cursor:cursor + len(U16_CASES)]
            cursor += len(U16_CASES)
            generic_rows = lines[cursor:]
            blocks = [BLOOD_PREAMBLE]
            u8_body = []
            for index, ((data, length, mode), expected) in enumerate(zip(U8_CASES, u8_rows)):
                u8_body.append(blood_case_block(index, "u8", data, length, mode, expected))
            blocks.append('test "pnm ascii u8 rust oracle" {' + "".join(u8_body) + "\n}\n")
            u16_body = []
            for index, ((data, length, mode), expected) in enumerate(zip(U16_CASES, u16_rows), 100):
                u16_body.append(blood_case_block(index, "u16", data, length, mode, expected))
            blocks.append('test "pnm ascii u16 rust oracle" {' + "".join(u16_body) + "\n}\n")
            generic_body = []
            for index, ((data, mode), expected) in enumerate(zip(GENERIC_CASES, generic_rows)):
                generic_body.append(blood_generic_block(index, data, mode, expected))
            blocks.append('test "pnm ascii direct generic rust oracle" {' + "".join(generic_body) + "\n}\n")
            (port / "ascii_test.blood").write_text("namespace baport\n" + "\n".join(blocks))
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
            self.assertIn("executed=3 passed=3 failed=0", run.stdout + run.stderr)

    def test_non_for_loop_consumers_are_not_rewritten(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::Read;
pub fn fold_ascii(reader: &mut dyn Read) -> u64 {
    reader.bytes()
        .skip_while(|v| v.as_ref().ok().is_some_and(|c| *c == b' '))
        .take_while(|v| v.as_ref().ok().is_some_and(|c| *c != b' '))
        .fold(0u64, |n, _| n + 1)
}
pub fn try_fold_ascii(reader: &mut dyn Read) -> Option<u64> {
    reader.bytes()
        .skip_while(|v| v.as_ref().ok().is_some_and(|c| *c == b' '))
        .take_while(|v| v.as_ref().ok().is_some_and(|c| *c != b' '))
        .try_fold(0u64, |n, _| Some(n + 1))
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(functions["fold_ascii"])
            self.assertIsNotNone(functions["try_fold_ascii"])


if __name__ == "__main__":
    unittest.main()
