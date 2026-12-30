"""Differential proof for the mutable dyn Write wrapper used by PBM encoding."""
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


# The writer overrides write_all and flush. The outer function therefore has
# to dispatch through the real object vtable: the calls below are not the
# default forwarding implementations, and their count/order is observable.
RUST_ORACLE = r"""
use std::collections::TryReserveError;
use std::io::{self, Write};

fn vec_try_with_capacity<T>(capacity: usize) -> Result<Vec<T>, TryReserveError> {
    let mut v = Vec::new();
    v.try_reserve_exact(capacity)?;
    Ok(v)
}

struct SampleWriter<'a>(&'a mut dyn Write);
impl<'a> SampleWriter<'a> {
    fn write_pbm_bits<V: Copy + PartialEq + Default>(self, samples: &[V], width: u32) -> io::Result<()> {
        if width == 0 {
            return Ok(());
        }
        let line_width = width.div_ceil(8);
        let mut line_buffer: Vec<u8> = vec_try_with_capacity(line_width as usize)?;

        for line in samples.chunks(width as usize) {
            for byte_bits in line.chunks(8) {
                let mut byte = 0u8;
                for i in 0..8 {
                    // Black pixels are encoded as 1s
                    if let Some(&v) = byte_bits.get(i) {
                        if v == V::default() {
                            byte |= 1u8 << (7 - i);
                        }
                    }
                }
                line_buffer.push(byte);
            }
            self.0.write_all(line_buffer.as_slice())?;
            line_buffer.clear();
        }

        self.0.flush()
    }
}

struct Log { data: Vec<u8>, write_calls: u64, flush_calls: u64, events: Vec<u8>, mode: u64 }
impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.write_calls += 1;
        self.events.push(1);
        if self.mode == 1 && self.write_calls == 1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.mode == 2 && self.write_calls == 1 {
            if let Some(first) = buf.first() {
                self.data.push(*first);
            }
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.data.extend_from_slice(buf);
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flush_calls += 1;
        self.events.push(2);
        if self.mode == 3 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

fn report(samples: &[u8], width: u32, mode: u64) {
    let mut log = Log { data: Vec::new(), write_calls: 0, flush_calls: 0, events: Vec::new(), mode };
    let result = {
        let writer = SampleWriter(&mut log);
        writer.write_pbm_bits(samples, width)
    };
    let code = match result {
        Ok(()) => 0,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => 1,
        Err(e) if e.kind() == io::ErrorKind::WriteZero => 2,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => 3,
        Err(_) => 99,
    };
    let data = log.data.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    let events = log.events.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    println!("{}|{}|{}|{}|{}", code, data, log.write_calls, log.flush_calls, events);
}
"""

BLOOD_PREAMBLE = r"""
priv struct PbmWriteLog { data: Vec<u8>, write_calls: u64, flush_calls: u64, events: Vec<u8>, mode: u64 }
impl BaTrait_std_io_Write for PbmWriteLog {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        for byte in arg1 { arg0.data.push(byte) }
        .Ok(arg1.len())
    }
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        arg0.write_calls = arg0.write_calls + 1u64
        arg0.events.push(1u8)
        if (arg0.mode == 1u64) && (arg0.write_calls == 1u64) {
            return .Err(BaIoError { kind: .Interrupted, message: "interrupted" })
        }
        if (arg0.mode == 2u64) && (arg0.write_calls == 1u64) {
            if arg1.len() > 0u64 {
                arg0.data.push(arg1[0u64])
            }
            return .Err(BaIoError { kind: .WriteZero, message: "write zero" })
        }
        let i: u64 = 0u64
        while i < arg1.len() {
            arg0.data.push(arg1[i])
            i = i + 1u64
        }
        .Ok(())
    }
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> {
        arg0.flush_calls = arg0.flush_calls + 1u64
        arg0.events.push(2u8)
        if arg0.mode == 3u64 {
            return .Err(BaIoError { kind: .InvalidData, message: "invalid data" })
        }
        .Ok(())
    }
}
impl BaTrait_std_default_Default for u8 { fn default() -> u8 { 0u8 } }
layer Reserve: BaVecReserve_u8 {
    fn exact(mut source: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 1 && align == 1
        let items = std.buf.filled<u8>(additional, 0u8)
        items.truncate(0)
        source = std.Vec<u8> { items: items }
        .Ok(())
    }
}
fn pbm_write_error_code(move result: std.Result<(), BaError3>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match e.value.kind {
            .Interrupted => 1u64,
            .WriteZero => 2u64,
            .InvalidData => 3u64,
            _ => 99u64
        }
    }
}
"""


def rust_rows(root):
    source = root / "oracle.rs"
    cases = [
        ([], 0, 0),
        ([0], 1, 0),
        ([7], 1, 0),
        ([0, 1, 0, 1, 1, 0, 0, 1], 8, 0),
        ([0, 1, 0, 1, 1, 0, 0, 1, 0], 9, 0),
        ([0, 1, 0, 1, 1, 0, 0, 1], 8, 1),
        ([0, 1, 0, 1, 1, 0, 0, 1], 8, 2),
        ([0, 1, 0, 1, 1, 0, 0, 1, 0], 9, 3),
    ]
    main = "fn main() {\n" + "\n".join(
        f"    report(&{samples}, {width}u32, {mode}u64);" for samples, width, mode in cases
    ) + "\n}\n"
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


def vec_assertions(name, text):
    values = [] if text == "" else [int(part) for part in text.split(",")]
    lines = [f"    assert {name}.len() == {len(values)}u64"]
    lines.extend(f"    assert {name}[{i}] == {value}u8" for i, value in enumerate(values))
    return "\n".join(lines)


def blood_case(index, case, expected):
    samples, width, mode = case
    code, data, write_calls, flush_calls, events = expected.split("|")
    sample_text = ", ".join(f"{value}u8" for value in samples)
    return f"""
test "pbm write bits case {index}" {{
    let samples{index}: Vec<u8> = [{sample_text}]
    let log{index} = PbmWriteLog {{ data: [], write_calls: 0u64, flush_calls: 0u64, events: [], mode: {mode}u64 }}
    provide {{ Reserve }} {{
        let result{index} = try codecs__pnm__encoder__SampleWriter_____write_pbm_bits<u8, PbmWriteLog>(mut log{index}, samples{index}[..], {width}u32)
        assert pbm_write_error_code(move result{index}) == {code}u64
    }}
    assert log{index}.write_calls == {write_calls}u64
    assert log{index}.flush_calls == {flush_calls}u64
{vec_assertions(f"log{index}.data", data)}
{vec_assertions(f"log{index}.events", events)}
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmWritePbmBits(unittest.TestCase):
    def test_write_pbm_bits_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["codecs__pnm__encoder__SampleWriter_____write_pbm_bits"])
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, case, expected) for i, (case, expected) in enumerate(rows))
            (port / "pbm_write_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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
            self.assertIn("executed=8 passed=8 failed=0", run.stdout + run.stderr)


    def test_try_reserve_error_conversion_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io;
pub fn reserve_io() -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    v.try_reserve_exact(usize::MAX)?;
    Ok(v)
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let result = reserve_io();
    let code = match result {
        Ok(_) => 0,
        Err(e) if e.kind() == io::ErrorKind::OutOfMemory => 1,
        Err(_) => 99,
    };
    println!("{code}");
}
""")
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            expected = subprocess.check_output([binary], text=True).strip()
            self.assertEqual(expected, "1")
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["reserve_io"])
            generated = (port / "port.blood").read_text()
            self.assertIn("BaIoErrorKind.OutOfMemory", generated)
            (port / "reserve_test.blood").write_text(r"""namespace baport
layer ReserveHuge: BaVecReserve_u8 {
    fn exact(mut source: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 1 && align == 1 && additional == 18446744073709551615u64
        .Err(Ext_std__collections__TryReserveError { kind: .CapacityOverflow })
    }
}
fn reserve_code(move result: std.Result<Vec<u8>, BaError0>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match e.value.kind { .OutOfMemory => 1u64, _ => 99u64 }
    }
}
test "try reserve conversion" {
    provide { ReserveHuge } {
        let result = try reserve_io()
        assert reserve_code(move result) == 1u64
    }
}
""")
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


    def test_flush_on_drop_shape_translates_direct_drop_body(self):
        # The minimal flush-on-drop shape that used to be a hard compiler
        # limit now has a direct destructor body. Automatic owner-drop glue is
        # proved separately in test_autobreak_drop.py.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::{self, Write};
pub struct FlushOnDrop<W: Write> {
    writer: W,
    panicked: bool,
}
impl<W: Write> FlushOnDrop<W> {
    pub fn new(writer: W) -> Self {
        Self { writer, panicked: false }
    }
    pub fn write_one(&mut self, byte: u8) -> io::Result<usize> {
        self.panicked = true;
        let result = self.writer.write(&[byte]);
        self.panicked = false;
        result
    }
}
impl<W: Write> Drop for FlushOnDrop<W> {
    fn drop(&mut self) {
        if !self.panicked {
            let _ = self.writer.write_all(b"x");
        }
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["diagnostics"], [])
            self.assertEqual(report["translated"], 3)
            self.assertEqual(report["blocked"], 0)
            self.assertTrue(all(f.get("todo") is None for f in report["functions"]))
            generated = (port / "port.blood").read_text()
            start = generated.index("pub fn FlushOnDrop_W__drop")
            body = generated[start:generated.index("\n}\n", start)]
            self.assertIn("BaTrait_std_io_Write.write_all(mut this.writer", body)

    def test_wrapper_constructor_is_not_erased(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::{self, Write};
struct SampleWriter<'a>(&'a mut dyn Write);
impl<'a> SampleWriter<'a> {
    pub fn flush_only(self) -> io::Result<()> {
        self.0.flush()
    }
}
fn consume(_: SampleWriter<'_>) {}
pub fn construct(writer: &mut dyn Write) {
    consume(SampleWriter(writer));
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["SampleWriter__a__flush_only"])
            self.assertEqual(functions["construct"], "stored loan wrapper")


if __name__ == "__main__":
    unittest.main()
