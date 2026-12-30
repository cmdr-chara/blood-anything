"""Differential proof for image's real TupleEncoding::write_image."""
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
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else ROOT.parent / "clones" / "image"


def installed():
    return (
        IMAGE.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


# kind: 1/2 PbmBits u8/u16, 3/4 Bytes u8/u16, 5/6 Ascii u8/u16.
CASES = [
    ("pbm8", 1, [0, 1, 0, 0, 1, 1, 0, 1, 0, 0, 0, 1], [], 5, 0, 99),
    ("pbm16", 2, [], [0, 1, 0, 0, 1, 0, 1, 0, 0, 1], 9, 0, 99),
    ("pbmwidth0", 1, [0, 1], [], 0, 0, 99),
    ("bytes8", 3, [0, 1, 127, 128, 255], [], 0, 0, 99),
    ("bytes8partial", 3, [0, 1, 127, 128, 255], [], 0, 2, 99),
    ("bytes8fail", 3, [0, 1, 127, 128, 255], [], 0, 1, 1),
    ("bytes8interrupted", 3, [0, 1, 127, 128, 255], [], 0, 3, 99),
    ("bytes8zero", 3, [0, 1, 127, 128, 255], [], 0, 4, 99),
    ("bytes8empty", 3, [], [], 0, 0, 99),
    ("bytes16", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 0, 99),
    ("bytes16partial", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 2, 99),
    ("bytes16fail1", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 1, 1),
    ("bytes16fail3", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 1, 3),
    ("bytes16interrupted", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 3, 99),
    ("bytes16zero", 4, [], [0, 1, 255, 256, 4096, 65535], 0, 4, 99),
    ("bytes16empty", 4, [], [], 0, 0, 99),
    ("ascii8", 5, [0, 1, 10, 100, 255] * 5, [], 0, 0, 99),
    ("ascii8partial", 5, [0, 1, 10, 100, 255, 0, 1, 10], [], 0, 2, 99),
    ("ascii8fail", 5, [0, 1, 10, 100, 255] * 5, [], 0, 1, 2),
    ("ascii8interrupted", 5, [0, 1, 10, 100, 255, 0, 1, 10, 100, 255], [], 0, 3, 99),
    ("ascii8zero", 5, [0, 1, 10, 100, 255], [], 0, 4, 99),
    ("ascii8empty", 5, [], [], 0, 0, 99),
    ("ascii16", 6, [], [0, 1, 10, 1000, 65535] * 4, 0, 0, 99),
    ("ascii16fail", 6, [], [0, 1, 10, 1000, 65535] * 3, 0, 1, 1),
    ("ascii16empty", 6, [], [], 0, 0, 99),
]

PROBE = r'''
pub fn oracle_write_image(
    kind: u8,
    samples8: &[u8],
    samples16: &[u16],
    width: u32,
    writer: &mut dyn Write,
) -> ImageResult<()> {
    let tuple = match kind {
        1 => TupleEncoding::PbmBits { samples: FlatSamples::U8(samples8), width },
        2 => TupleEncoding::PbmBits { samples: FlatSamples::U16(samples16), width },
        3 => TupleEncoding::Bytes { samples: FlatSamples::U8(samples8) },
        4 => TupleEncoding::Bytes { samples: FlatSamples::U16(samples16) },
        5 => TupleEncoding::Ascii { samples: FlatSamples::U8(samples8) },
        _ => TupleEncoding::Ascii { samples: FlatSamples::U16(samples16) },
    };
    tuple.write_image(writer)
}
'''

ORACLE_PREFIX = r'''
use image::codecs::pnm::oracle_write_image;
use image::ImageError;
use std::io::{self, Write};
struct Log {
    data: Vec<u8>, events: Vec<u8>, write_calls: u64,
    mode: u64, fail_at: u64, interrupted_seen: bool,
}
impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_calls += 1;
        self.events.extend_from_slice(buf);
        self.events.push(b'|');
        if self.mode == 1 && self.write_calls == self.fail_at {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.mode == 3 && !self.interrupted_seen {
            self.interrupted_seen = true;
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.mode == 4 { return Ok(0); }
        if self.mode == 2 && !buf.is_empty() {
            self.data.push(buf[0]);
            return Ok(1);
        }
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
fn bytes(xs: &[u8]) -> String {
    xs.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}
fn run(label: &str, kind: u8, samples8: &[u8], samples16: &[u16], width: u32, mode: u64, fail_at: u64) {
    let mut log = Log { data: Vec::new(), events: Vec::new(), write_calls: 0, mode, fail_at, interrupted_seen: false };
    let result = oracle_write_image(kind, samples8, samples16, width, &mut log);
    let code = match result {
        Ok(()) => 0,
        Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::Interrupted => 1,
        Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::WriteZero => 2,
        Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::InvalidData => 3,
        Err(_) => 99,
    };
    println!("{}|{}|{}|{}|{}", label, code, bytes(&log.data), bytes(&log.events), log.write_calls);
}
fn main() {
'''

BLOOD_PREAMBLE = r'''
priv struct PnmWriteLog { data: Vec<u8>, events: Vec<u8>, write_calls: u64, mode: u64, fail_at: u64, interrupted_seen: bool }
impl BaTrait_std_io_Write for PnmWriteLog {
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> { .Ok(()) }
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.write_calls = arg0.write_calls + 1u64
        let i: u64 = 0u64
        while i < arg1.len() {
            arg0.events.push(arg1[i])
            i = i + 1u64
        }
        arg0.events.push(124u8)
        if (arg0.mode == 1u64) && (arg0.write_calls == arg0.fail_at) {
            return .Err(BaIoError { kind: .InvalidData, message: "invalid data" })
        }
        if (arg0.mode == 3u64) && !arg0.interrupted_seen {
            arg0.interrupted_seen = true
            return .Err(BaIoError { kind: .Interrupted, message: "interrupted" })
        }
        if arg0.mode == 4u64 { return .Ok(0u64) }
        if (arg0.mode == 2u64) && (arg1.len() > 0u64) {
            arg0.data.push(arg1[0u64])
            return .Ok(1u64)
        }
        let j: u64 = 0u64
        while j < arg1.len() {
            arg0.data.push(arg1[j])
            j = j + 1u64
        }
        .Ok(arg1.len())
    }
}
layer Reserve: BaVecReserve_u8 {
    fn exact(mut source: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 1 && align == 1
        let items = std.buf.filled<u8>(additional, 0u8)
        items.truncate(0)
        source = std.Vec<u8> { items: items }
        .Ok(())
    }
}
priv fn write_image_error_code(move result: std.Result<(), BaError0>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match move e.value {
            .IoError { field0: io } => match io.kind {
                .Interrupted => 1u64,
                .WriteZero => 2u64,
                .InvalidData => 3u64,
                _ => 99u64
            },
            _ => 98u64
        }
    }
}
'''


def rust_array(values, suffix):
    return "[" + ", ".join(f"{value}{suffix}" for value in values) + "]"


def rust_rows(root, env):
    oracle_image = root / "image-oracle"
    oracle_image.mkdir()
    for name in ["Cargo.toml", "Cargo.lock", "README.md"]:
        shutil.copy2(IMAGE / name, oracle_image / name)
    shutil.copytree(IMAGE / "src", oracle_image / "src")
    encoder = oracle_image / "src/codecs/pnm/encoder.rs"
    encoder.write_text(encoder.read_text() + PROBE)
    module = oracle_image / "src/codecs/pnm/mod.rs"
    module.write_text(module.read_text().replace(
        "pub use self::encoder::PnmEncoder;",
        "pub use self::encoder::{oracle_write_image, PnmEncoder};",
        1,
    ))
    oracle = root / "oracle"
    (oracle / "src").mkdir(parents=True)
    (oracle / "Cargo.toml").write_text(f'''[package]
name = "pnm-write-image-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = "{oracle_image.as_posix()}", default-features = false, features = ["pnm"] }}
''')
    lines = []
    for label, kind, samples8, samples16, width, mode, fail_at in CASES:
        lines.append(
            f'    run("{label}", {kind}, &{rust_array(samples8, "u8")}, '
            f'&{rust_array(samples16, "u16")}, {width}, {mode}, {fail_at});'
        )
    (oracle / "src/main.rs").write_text(ORACLE_PREFIX + "\n".join(lines) + "\n}\n")
    proc = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
        cwd=oracle,
        env=env,
        text=True,
        capture_output=True,
    )
    if proc.returncode != 0:
        raise AssertionError(proc.stdout + proc.stderr)
    rows = [line for line in proc.stdout.splitlines() if "|" in line]
    if [row.split("|")[0] for row in rows] != [case[0] for case in CASES]:
        raise AssertionError(proc.stdout)
    return rows


def vec_assertions(name, text):
    values = [] if text == "" else [int(part) for part in text.split(",")]
    lines = [f"    assert {name}.len() == {len(values)}u64"]
    lines.extend(f"    assert {name}[{i}] == {value}u8" for i, value in enumerate(values))
    return "\n".join(lines)


def blood_array(values, suffix):
    return "[" + ", ".join(f"{value}{suffix}" for value in values) + "]"


def tuple_expression(kind, samples8, samples16, width):
    flat8 = f".U8 {{ field0: {blood_array(samples8, 'u8')} }}"
    flat16 = f".U16 {{ field0: {blood_array(samples16, 'u16')} }}"
    if kind == 1:
        return f".PbmBits {{ samples: {flat8}, width: {width}u32 }}"
    if kind == 2:
        return f".PbmBits {{ samples: {flat16}, width: {width}u32 }}"
    if kind == 3:
        return f".Bytes {{ samples: {flat8} }}"
    if kind == 4:
        return f".Bytes {{ samples: {flat16} }}"
    if kind == 5:
        return f".Ascii {{ samples: {flat8} }}"
    return f".Ascii {{ samples: {flat16} }}"


def blood_case(index, row, case):
    _, code, data, events, write_calls = row.split("|")
    label, kind, samples8, samples16, width, mode, fail_at = case
    return f'''
test "pnm write image case {index}" {{
    let w = PnmWriteLog {{ data: [], events: [], write_calls: 0u64, mode: {mode}u64, fail_at: {fail_at}u64, interrupted_seen: false }}
    provide {{ Reserve }} {{
    let tuple: TupleEncoding = {tuple_expression(kind, samples8, samples16, width)}
    let result = try codecs__pnm__encoder__TupleEncoding_____write_image<PnmWriteLog>(tuple, mut w)
    assert write_image_error_code(move result) == {code}u64
    assert w.write_calls == {write_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
    }}
}}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmWriteImage(unittest.TestCase):
    def test_write_image_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            rows = rust_rows(root, env)
            port = root / "port"
            subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port],
                check=True,
                capture_output=True,
                text=True,
                env=env,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item.get("todo") for item in report["functions"]}
            self.assertIsNone(functions["codecs__pnm__encoder__TupleEncoding_____write_image"])
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, row, case) for i, (row, case) in enumerate(zip(rows, CASES)))
            (port / "pnm_write_image_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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
            self.assertIn(f"executed={len(rows)} passed={len(rows)} failed=0", run.stdout + run.stderr)
