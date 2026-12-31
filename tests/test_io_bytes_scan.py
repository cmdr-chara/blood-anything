"""Differential checks for generic Read::bytes loops and temporary cursors."""
import json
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

RUST = r"""
use std::io::Read;

pub enum ObservedRead { End, Fault(std::io::Error), Byte(u8) }

pub trait Packet: Read {
    fn first(&mut self) -> ObservedRead {
        match self.bytes().next() {
            None => ObservedRead::End,
            Some(Err(error)) => ObservedRead::Fault(error),
            Some(Ok(byte)) => ObservedRead::Byte(byte),
        }
    }
}

pub fn count_until<R: Read>(src: &mut R) -> u32 {
    let events = src.bytes().scan(true, |state, item| {
        let byte = match item {
            Err(err) => return Some((*state, Err(err))),
            Ok(byte) => byte,
        };
        if byte == b'!' { return None; }
        let keep = *state && byte != b'#';
        *state = keep || byte == b'\n';
        Some((keep, Ok(byte)))
    });
    let mut total = 0;
    let mut found = false;
    for (_, item) in events.filter(|pair| pair.0) {
        match item {
            Ok(b' ' | b'\n') => { if found { break; } }
            Ok(byte) if !byte.is_ascii() => return 999,
            Ok(byte) => {
                total += u32::from(byte);
                found = true;
            }
            Err(_) => break,
        }
    }
    total
}

pub fn owned<R: Read>(src: R) -> bool {
    src.bytes().next().is_some()
}

pub fn captured<R: Read>(src: &mut R, threshold: u8) -> u32 {
    let mut n = 0;
    for keep in src.bytes().scan(true, |active, item| {
        *active = *active && item.unwrap() > threshold;
        Some(*active)
    }) {
        if keep { n += 1; }
    }
    n
}
"""

ORACLE = r"""
struct Stream { data: Vec<u8>, at: usize, calls: usize }
impl Packet for Stream {}
impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        assert_eq!(buf.len(), 1);
        self.calls += 1;
        if self.at == self.data.len() { return Ok(0); }
        let byte = self.data[self.at];
        self.at += 1;
        match byte {
            254 => Err(std::io::ErrorKind::Interrupted.into()),
            255 => Err(std::io::ErrorKind::InvalidData.into()),
            _ => { buf[0] = byte; Ok(1) }
        }
    }
}
fn run(data: Vec<u8>) {
    let mut src = Stream { data, at: 0, calls: 0 };
    let value = count_until(&mut src);
    let at = src.at;
    let next = match src.first() {
        ObservedRead::End => 256,
        ObservedRead::Fault(error) => {
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            257
        }
        ObservedRead::Byte(byte) => u32::from(byte),
    };
    println!("{value} {at} {next} {} {}", src.at, src.calls);
}
"""

BLOOD = """
namespace baport
priv struct Stream { data: Vec<u8>, at: u64, calls: u64 }
impl BaTrait_Packet for Stream {}
impl BaTrait_std_io_Read for Stream {
    fn read(mut src: Self, mut buf: [u8]) -> std.Result<u64, BaIoError> {
        assert buf.len() == 1
        src.calls += 1
        if src.at == src.data.len() { return .Ok(0) }
        let byte = src.data[src.at]
        src.at += 1
        if byte == 254 { return .Err(BaIoError { kind: .Interrupted, message: "retry" }) }
        if byte == 255 { return .Err(BaIoError { kind: .InvalidData, message: "bad" }) }
        buf[0] = byte
        .Ok(1)
    }
}
"""

CASES = (
    b"", b" 23 4", b"ab!c", b"a#comment\nb\n!", b"a\xffb", b"#\xff\nc",
    b"\xfea\xfeb \xfec", b"c \xff", b"\x80x", b"#ignored",
)


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class IoBytesScan(unittest.TestCase):
    def test_consumption_matches_rust(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            source, port = root / "input.rs", root / "port"
            source.write_text(RUST)
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("Packet::first", "count_until"):
                self.assertIsNone(functions[name]["todo"])
                self.assertEqual(functions[name]["mut_params"], [0])
            for name in ("owned", "captured"):
                self.assertIsNotNone(functions[name]["todo"])

            oracle, binary = root / "oracle.rs", root / "oracle"
            calls = "".join(f"run(vec!{list(data)});" for data in CASES)
            oracle.write_text(RUST + ORACLE + "fn main() {" + calls + "}")
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", binary],
                check=True,
            )
            expected = subprocess.check_output([binary], text=True).splitlines()
            tests = [BLOOD]
            for i, (data, row) in enumerate(zip(CASES, expected, strict=True)):
                value, at, next_byte, end, reads = row.split()
                tests.append(f"""
test "reader {i}" {{
    let data: Vec<u8> = {list(data)}
    let src = Stream {{ data: data, at: 0u64, calls: 0u64 }}
    assert count_until<Stream>(mut src) == {value}u32
    assert src.at == {at}u64
    let observed: u32 = match move first<Stream>(mut src) {{
        .End => 256u32,
        .Fault {{ field0 }} => {{ assert field0.kind == .InvalidData
            257u32 }},
        .Byte {{ field0 }} => field0.to_u32(),
    }}
    assert observed == {next_byte}u32
    assert src.at == {end}u64
    assert src.calls == {reads}u64
}}
""")
            (port / "stream_test.blood").write_text("".join(tests))
            run = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn(f"executed={len(CASES)} passed={len(CASES)} failed=0", run.stdout + run.stderr)

    def test_text_header_field(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            source, port = root / "fields.rs", root / "port"
            source.write_text(r"""
#[allow(deprecated)]
pub fn field_size(i: i32) -> i32 {
    let line;
    if i < 0 {
        line = "  naïve\t2".to_string();
    } else if i > 0 {
        line = "  depth  3 ".to_string();
    } else {
        line = "tag".to_string();
    }
    let text = line.trim_left().trim_right();
    let (field, _) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
    field.len() as i32
}
""")
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"], check=True, capture_output=True, text=True
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["field_size"])
            self.assertEqual(report["verified_samples"], 32)
