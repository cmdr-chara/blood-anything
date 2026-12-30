"""Differential proof for std::io::Write::write_fmt fragment semantics."""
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


WRITE_SOURCE = r"""
use std::io::{self, Write};
pub fn dynamic_numbers(w: &mut dyn Write, x: u32, y: u16) -> io::Result<()> {
    writeln!(w, "x={} y={}", x, y)
}
pub fn dynamic_signed(w: &mut dyn Write, x: i32) -> io::Result<()> {
    writeln!(w, "n={}", x)
}
pub fn dynamic_literal(w: &mut dyn Write) -> io::Result<()> {
    write!(w, "hello")
}
pub fn dynamic_empty(w: &mut dyn Write) -> io::Result<()> {
    write!(w, "")
}
pub fn dynamic_mixed(w: &mut dyn Write, b: bool, c: char, s: &str) -> io::Result<()> {
    writeln!(w, "b={} c={} s={}", b, c, s)
}
pub fn generic_numbers<W: Write + ?Sized>(w: &mut W, x: u32, y: u16) -> io::Result<()> {
    writeln!(w, "x={} y={}", x, y)
}
pub enum IoFmtKind { Alpha, Beta, Custom(String) }
impl IoFmtKind {
    fn name(&self) -> &str {
        match self { IoFmtKind::Alpha => "ALPHA", IoFmtKind::Beta => "BETA", IoFmtKind::Custom(s) => s }
    }
}
pub struct IoFmtWrap<'a>(pub &'a Option<IoFmtKind>);
impl std::fmt::Display for IoFmtWrap<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(kind) => writeln!(f, "KIND {}", kind.name()),
            None => Ok(()),
        }
    }
}
pub fn dynamic_custom<W: Write + ?Sized>(w: &mut W, value: &Option<IoFmtKind>) -> io::Result<()> {
    writeln!(w, "x={} end", IoFmtWrap(value))
}
pub struct CountingOverride { pub write_calls: u64, pub fmt_calls: u64 }
impl Write for CountingOverride {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { self.write_calls += 1; Ok(buf.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
    fn write_fmt(&mut self, _args: std::fmt::Arguments<'_>) -> io::Result<()> { self.fmt_calls += 1; Ok(()) }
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
struct AllLog {
    data: Vec<u8>, events: Vec<u8>, write_calls: u64, all_calls: u64,
}
impl Write for AllLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_calls += 1;
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.all_calls += 1;
        self.events.extend_from_slice(buf);
        self.events.push(b'|');
        self.data.extend_from_slice(buf);
        Ok(())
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
    let cases = [
        ("numbers", 12u32, 7u16, 0u64, 99u64),
        ("numbers", 12, 7, 1, 1),
        ("numbers", 12, 7, 1, 3),
        ("numbers", 12, 7, 1, 5),
        ("numbers", 12, 7, 1, 6),
        ("numbers", 12, 7, 2, 99),
        ("numbers", 12, 7, 3, 99),
        ("numbers", 12, 7, 4, 99),
    ];
    for (label, x, y, mode, fail_at) in cases {
        let mut w = log(mode, fail_at);
        let result = dynamic_numbers(&mut w, x, y);
        report(label, result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (2, 99), (1, 2), (1, 3), (4, 99)] {
        let mut w = log(mode, fail_at);
        let result = dynamic_signed(&mut w, -3i32);
        report("signed", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (1, 1), (2, 99), (4, 99)] {
        let mut w = log(mode, fail_at);
        let result = dynamic_literal(&mut w);
        report("literal", result, w);
    }
    for mode in [0u64, 1, 4] {
        let mut w = log(mode, 1);
        let result = dynamic_empty(&mut w);
        report("empty", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (2, 99), (1, 4)] {
        let mut w = log(mode, fail_at);
        let result = dynamic_mixed(&mut w, true, 'z', "hi");
        report("mixed", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (1, 3), (2, 99)] {
        let mut w = log(mode, fail_at);
        let result = generic_numbers(&mut w, 12u32, 7u16);
        report("generic", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (1, 2), (1, 4), (2, 99)] {
        let mut w = log(mode, fail_at);
        let value = Some(IoFmtKind::Alpha);
        let result = dynamic_custom(&mut w, &value);
        report("customsome", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (1, 2), (2, 99)] {
        let mut w = log(mode, fail_at);
        let value = Some(IoFmtKind::Custom("xy".to_owned()));
        let result = dynamic_custom(&mut w, &value);
        report("customstring", result, w);
    }
    for (mode, fail_at) in [(0u64, 99u64), (1, 2)] {
        let mut w = log(mode, fail_at);
        let value: Option<IoFmtKind> = None;
        let result = dynamic_custom(&mut w, &value);
        report("customnone", result, w);
    }
    let mut w = AllLog { data: Vec::new(), events: Vec::new(), write_calls: 0, all_calls: 0 };
    let result = dynamic_mixed(&mut w, true, 'z', "hi");
    println!("alloverride|{}|{}|{}|{}|{}", result.is_ok() as u8, bytes(&w.data), bytes(&w.events), w.write_calls, w.all_calls);
    let mut w = CountingOverride { write_calls: 0, fmt_calls: 0 };
    let result = dynamic_literal(&mut w);
    println!("override|{}|{}|{}", result.is_ok() as u8, w.write_calls, w.fmt_calls);
}
"""

BLOOD_PREAMBLE = r"""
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
priv struct FmtAllOverrideLog { data: Vec<u8>, events: Vec<u8>, write_calls: u64, all_calls: u64 }
impl BaTrait_std_io_Write for FmtAllOverrideLog {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.write_calls = arg0.write_calls + 1u64
        let i: u64 = 0u64
        while i < arg1.len() {
            arg0.data.push(arg1[i])
            i = i + 1u64
        }
        .Ok(arg1.len())
    }
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        arg0.all_calls = arg0.all_calls + 1u64
        let i: u64 = 0u64
        while i < arg1.len() {
            arg0.events.push(arg1[i])
            arg0.data.push(arg1[i])
            i = i + 1u64
        }
        arg0.events.push(124u8)
        .Ok(())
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
"""


def vec_assertions(name, text):
    values = [] if text == "" else [int(part) for part in text.split(",")]
    lines = [f"    assert {name}.len() == {len(values)}u64"]
    lines.extend(f"    assert {name}[{i}] == {value}u8" for i, value in enumerate(values))
    return "\n".join(lines)


def rust_rows(root):
    source = root / "oracle.rs"
    source.write_text(WRITE_SOURCE + ORACLE_SUFFIX)
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    return subprocess.check_output([binary], text=True).splitlines()


def blood_case(index, row):
    parts = row.split("|")
    if parts[0] == "alloverride":
        ok, data, events, write_calls, all_calls = parts[1:]
        return f"""
test "write fmt write_all override case {index}" {{
    let w{index} = FmtAllOverrideLog {{ data: [], events: [], write_calls: 0u64, all_calls: 0u64 }}
    let result{index} = try dynamic_mixed<FmtAllOverrideLog>(mut w{index}, true, 122u32, "hi")
    assert write_fmt_error_code(move result{index}) == {1 - int(ok)}u64
    assert w{index}.write_calls == {write_calls}u64
    assert w{index}.all_calls == {all_calls}u64
{vec_assertions('w'+str(index)+'.data', data)}
{vec_assertions('w'+str(index)+'.events', events)}
}}
"""
    if parts[0] == "override":
        ok, write_calls, fmt_calls = parts[1:]
        return f"""
test "write fmt override case {index}" {{
    let w{index} = CountingOverride {{ write_calls: 0u64, fmt_calls: 0u64 }}
    let result{index} = try dynamic_literal<CountingOverride>(mut w{index})
    assert write_fmt_error_code(move result{index}) == {1 - int(ok)}u64
    assert w{index}.write_calls == {write_calls}u64
    assert w{index}.fmt_calls == {fmt_calls}u64
}}
"""
    label, code, data, events, write_calls = parts
    calls = {
        "numbers": "dynamic_numbers<FmtWriteLog>(mut w, 12u32, 7u16)",
        "signed": "dynamic_signed<FmtWriteLog>(mut w, -3i32)",
        "literal": "dynamic_literal<FmtWriteLog>(mut w)",
        "empty": "dynamic_empty<FmtWriteLog>(mut w)",
        "mixed": "dynamic_mixed<FmtWriteLog>(mut w, true, 122u32, \"hi\")",
        "generic": "generic_numbers<FmtWriteLog>(mut w, 12u32, 7u16)",
        "customsome": "dynamic_custom<FmtWriteLog>(mut w, custom_some)",
        "customstring": "dynamic_custom<FmtWriteLog>(mut w, custom_string)",
        "customnone": "dynamic_custom<FmtWriteLog>(mut w, custom_none)",
    }
    modes = {
        "numbers": [(0, 99), (1, 1), (1, 3), (1, 5), (1, 6), (2, 99), (3, 99), (4, 99)],
        "signed": [(0, 99), (2, 99), (1, 2), (1, 3), (4, 99)],
        "literal": [(0, 99), (1, 1), (2, 99), (4, 99)],
        "empty": [(0, 1), (1, 1), (4, 1)],
        "mixed": [(0, 99), (2, 99), (1, 4)],
        "generic": [(0, 99), (1, 3), (2, 99)],
        "customsome": [(0, 99), (1, 2), (1, 4), (2, 99)],
        "customstring": [(0, 99), (1, 2), (2, 99)],
        "customnone": [(0, 99), (1, 2)],
    }
    seen = sum(1 for prior in range(index) if blood_case.rows[prior].split("|")[0] == label)
    mode, fail_at = modes[label][seen]
    body = f"""
test "write fmt case {index}" {{
    let w = FmtWriteLog {{ data: [], events: [], write_calls: 0u64, mode: {mode}u64, fail_at: {fail_at}u64, interrupted_seen: false }}
    let alpha_kind: IoFmtKind = .Alpha
    let custom_some: Option<IoFmtKind> = .Some(alpha_kind)
    let string_kind: IoFmtKind = .Custom {{ field0: "xy" }}
    let custom_string: Option<IoFmtKind> = .Some(string_kind)
    let custom_none: Option<IoFmtKind> = .None
    let result = try {calls[label].replace('mut w', 'mut w')}
    assert write_fmt_error_code(move result) == {code}u64
    assert w.write_calls == {write_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
}}
"""
    blood_case.rows[index] = row
    return body
blood_case.rows = {}


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class IoWriteFmt(unittest.TestCase):
    def test_write_fmt_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            blood_case.rows = {}
            source = root / "input.rs"
            source.write_text(WRITE_SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report)
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, row) for i, row in enumerate(rows))
            (port / "write_fmt_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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

    def test_unsupported_formatting_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
use std::io::{self, Write};
use std::cell::Cell;
pub fn width<W: Write>(w: &mut W, x: u32) -> io::Result<()> {
    writeln!(w, "{:4}", x)
}
struct Custom;
impl std::fmt::Display for Custom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:4}", 1u32) }
}
pub fn custom<W: Write>(w: &mut W, x: Custom) -> io::Result<()> {
    writeln!(w, "{}", x)
}
pub struct Risky(bool);
impl std::fmt::Display for Risky {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        assert!(self.0);
        f.write_str("risky")
    }
}
pub fn custom_panic<W: Write>(w: &mut W, x: &Risky) -> io::Result<()> {
    writeln!(w, "{}", x)
}
pub struct CountingCell(Cell<u64>);
impl std::fmt::Display for CountingCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.set(self.0.get() + 1);
        write!(f, "n={}", self.0.get())
    }
}
pub fn custom_cell<W: Write>(w: &mut W, x: &CountingCell) -> io::Result<()> {
    writeln!(w, "{}", x)
}
pub fn indirect(w: &mut dyn Write, args: std::fmt::Arguments<'_>) -> io::Result<()> {
    w.write_fmt(args)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(functions["width"])
            self.assertIsNotNone(functions["custom"])
            self.assertIsNotNone(functions["custom_panic"])
            self.assertIsNotNone(functions["custom_cell"])
            self.assertEqual(functions["indirect"], "io fmt arguments provenance")
