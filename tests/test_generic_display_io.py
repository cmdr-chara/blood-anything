"""Differential proof for generic Display holes in io::Write::write_fmt."""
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


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


GENERIC_SOURCE = r"""
use std::fmt;
use std::io::{self, Write};
pub fn drain<W: Write, V>(writer: &mut W, samples: V) -> io::Result<()>
where
    V: Iterator,
    V::Item: fmt::Display,
{
    for value in samples {
        write!(writer, "{value} ")?;
    }
    Ok(())
}
pub fn pair<W: Write, T: fmt::Display>(writer: &mut W, left: T, right: T) -> io::Result<()> {
    write!(writer, "[{left}|{right}]")
}
"""

ORACLE_SUFFIX = r"""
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
        if self.mode == 4 {
            return Ok(0);
        }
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
fn report(label: &str, result: io::Result<()>, log: Log) {
    let code = match result {
        Ok(()) => 0,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => 1,
        Err(e) if e.kind() == io::ErrorKind::WriteZero => 2,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => 3,
        Err(_) => 99,
    };
    println!("{}|{}|{}|{}|{}", label, code, bytes(&log.data), bytes(&log.events), log.write_calls);
}
fn log(mode: u64, fail_at: u64) -> Log {
    Log { data: Vec::new(), events: Vec::new(), write_calls: 0, mode, fail_at, interrupted_seen: false }
}
fn main() {
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,3),(1,4),(1,5),(1,6),(1,7),(1,8),(2,99),(3,99),(4,99)] {
        let values = [0u8, 7, 255];
        let mut w = log(mode, fail_at);
        let result = drain(&mut w, values.iter().copied());
        report(&format!("u8-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,6),(2,99),(4,99)] {
        let values = [0u16, 42, 65535];
        let mut w = log(mode, fail_at);
        let result = drain(&mut w, values.iter().copied());
        report(&format!("u16-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,3),(1,4),(1,7),(1,10),(2,99),(3,99),(4,99)] {
        let values = [-128i8, -1, 0, 127];
        let mut w = log(mode, fail_at);
        let result = drain(&mut w, values.iter().copied());
        report(&format!("i8-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,5),(2,99),(4,99)] {
        let values = [true, false];
        let mut w = log(mode, fail_at);
        let result = drain(&mut w, values.iter().copied());
        report(&format!("bool-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,3),(1,4),(1,5),(2,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = pair(&mut w, 5u8, 12u8);
        report(&format!("pairu8-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,3),(1,4),(1,5),(1,6),(2,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = pair(&mut w, -5i8, 0i8);
        report(&format!("pairi8-m{mode}-f{fail_at}"), result, w);
    }
}
"""

BLOOD_PREAMBLE = r"""
priv struct U8Iter { data: Vec<u8>, at: u64 }
impl BaTrait_std_iter_Iterator<u8> for U8Iter {
    fn next(mut arg0: Self) -> Option<u8> {
        if arg0.at < arg0.data.len() {
            let x = arg0.data[arg0.at]
            arg0.at = arg0.at + 1u64
            .Some(x)
        } else { .None }
    }
}
impl BaTrait_std_iter_IntoIterator<u8, U8Iter> for U8Iter {}
priv struct U16Iter { data: Vec<u16>, at: u64 }
impl BaTrait_std_iter_Iterator<u16> for U16Iter {
    fn next(mut arg0: Self) -> Option<u16> {
        if arg0.at < arg0.data.len() {
            let x = arg0.data[arg0.at]
            arg0.at = arg0.at + 1u64
            .Some(x)
        } else { .None }
    }
}
impl BaTrait_std_iter_IntoIterator<u16, U16Iter> for U16Iter {}
priv struct I8Iter { data: Vec<i8>, at: u64 }
impl BaTrait_std_iter_Iterator<i8> for I8Iter {
    fn next(mut arg0: Self) -> Option<i8> {
        if arg0.at < arg0.data.len() {
            let x = arg0.data[arg0.at]
            arg0.at = arg0.at + 1u64
            .Some(x)
        } else { .None }
    }
}
impl BaTrait_std_iter_IntoIterator<i8, I8Iter> for I8Iter {}
priv struct BoolIter { data: Vec<bool>, at: u64 }
impl BaTrait_std_iter_Iterator<bool> for BoolIter {
    fn next(mut arg0: Self) -> Option<bool> {
        if arg0.at < arg0.data.len() {
            let x = arg0.data[arg0.at]
            arg0.at = arg0.at + 1u64
            .Some(x)
        } else { .None }
    }
}
impl BaTrait_std_iter_IntoIterator<bool, BoolIter> for BoolIter {}

priv struct FmtWriteLog { data: Vec<u8>, events: Vec<u8>, write_calls: u64, mode: u64, fail_at: u64, interrupted_seen: bool }
impl BaTrait_std_io_Write for FmtWriteLog {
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
        if arg0.mode == 4u64 {
            return .Ok(0u64)
        }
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

priv fn write_fmt_error_code(move result: std.Result<(), BaError0>) -> u64 {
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

priv fn vec_u8(values: [u8]) -> Vec<u8> {
    let out: Vec<u8> = []
    for x in values { out.push(x) }
    out
}
priv fn vec_u16(values: [u16]) -> Vec<u16> {
    let out: Vec<u16> = []
    for x in values { out.push(x) }
    out
}
priv fn vec_i8(values: [i8]) -> Vec<i8> {
    let out: Vec<i8> = []
    for x in values { out.push(x) }
    out
}
priv fn vec_bool(values: [bool]) -> Vec<bool> {
    let out: Vec<bool> = []
    for x in values { out.push(x) }
    out
}
"""


def vec_assertions(name, text):
    values = [] if text == "" else [int(part) for part in text.split(",")]
    lines = [f"    assert {name}.len() == {len(values)}u64"]
    lines.extend(f"    assert {name}[{i}] == {value}u8" for i, value in enumerate(values))
    return "\n".join(lines)


def rust_rows(root):
    source = root / "oracle.rs"
    source.write_text(GENERIC_SOURCE + ORACLE_SUFFIX)
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    return subprocess.check_output([binary], text=True).splitlines()


def blood_case(index, row):
    label, code, data, events, write_calls = row.split("|")
    family, mode, fail_at = re.fullmatch(r"(u8|u16|i8|bool|pairu8|pairi8)-m(\d+)-f(\d+)", label).groups()
    calls = {
        "u8": "drain<FmtWriteLog, u8, U8Iter>(mut w, U8Iter { data: vec_u8([0u8, 7u8, 255u8]), at: 0u64 })",
        "u16": "drain<FmtWriteLog, u16, U16Iter>(mut w, U16Iter { data: vec_u16([0u16, 42u16, 65535u16]), at: 0u64 })",
        "i8": "drain<FmtWriteLog, i8, I8Iter>(mut w, I8Iter { data: vec_i8([-128i8, -1i8, 0i8, 127i8]), at: 0u64 })",
        "bool": "drain<FmtWriteLog, bool, BoolIter>(mut w, BoolIter { data: vec_bool([true, false]), at: 0u64 })",
        "pairu8": "pair<FmtWriteLog, u8>(mut w, 5u8, 12u8)",
        "pairi8": "pair<FmtWriteLog, i8>(mut w, -5i8, 0i8)",
    }
    return f"""
test "generic display case {index}" {{
    let w = FmtWriteLog {{ data: [], events: [], write_calls: 0u64, mode: {mode}u64, fail_at: {fail_at}u64, interrupted_seen: false }}
    let result = try {calls[family]}
    assert write_fmt_error_code(move result) == {code}u64
    assert w.write_calls == {write_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class GenericDisplayIo(unittest.TestCase):
    def test_generic_display_fragments_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            source = root / "input.rs"
            source.write_text(GENERIC_SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report)
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, row) for i, row in enumerate(rows))
            (port / "generic_display_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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

    def test_unsupported_generic_instantiation_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::fmt;
use std::io::{self, Write};
pub fn show<W: Write, T: fmt::Display>(writer: &mut W, value: T) -> io::Result<()> {
    write!(writer, "{value} ")
}
pub fn show_f32<W: Write>(writer: &mut W, value: f32) -> io::Result<()> {
    show(writer, value)
}
pub fn show_width<W: Write, T: fmt::Display>(writer: &mut W, value: T) -> io::Result<()> {
    write!(writer, "{value:4}")
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["show"])
            self.assertIsNotNone(functions["show_f32"])
            self.assertIsNotNone(functions["show_width"])
            blood = (port / "port.blood").read_text()
            self.assertIn("pub trait BaDisplayPieces", blood)
            self.assertNotIn("impl BaDisplayPieces for f32", blood)
