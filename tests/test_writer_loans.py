"""Differential proof for temporary ownership of writers stored in values."""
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


SOURCE = r"""
use std::io::{self, Write};

pub struct Ab<W: Write> { wrapped: W, n: usize }
impl<W: Write> Drop for Ab<W> {
    fn drop(&mut self) {
        let _ = self.wrapped.write_all(&[b'D']);
    }
}
impl<W: Write> Ab<W> {
    fn replace_inside(&mut self, other: W) { self.wrapped = other; }
    fn replace_inside_mem(&mut self, other: W) -> W { std::mem::replace(&mut self.wrapped, other) }
    fn replace_whole(&mut self, other: Self) { *self = other; }
    fn pass_whole(&mut self) { inspect_ab(self); }
    fn new(wrapped: W, n: usize) -> Self { Self { wrapped, n } }
    fn new_res(wrapped: W, n: usize) -> io::Result<Self> {
        let mut line: Vec<u8> = Vec::new();
        line.try_reserve_exact(n + 1)?;
        Ok(Self { wrapped, n })
    }
    fn put(&mut self, x: u8) -> io::Result<()> {
        self.wrapped.write_all(&[x])?;
        self.n += 1;
        Ok(())
    }
}
pub fn tunnel_dyn(writer: &mut dyn Write, second: bool) -> io::Result<()> {
    let mut a = Ab::new(writer, 0);
    a.put(1)?;
    if second { a.put(2)?; }
    Ok(())
}
pub fn tunnel_gen<W: Write>(writer: &mut W, second: bool) -> io::Result<()> {
    let mut a = Ab::new(writer, 0);
    a.put(1)?;
    if second { a.put(2)?; }
    Ok(())
}
pub fn tunnel_res(writer: &mut dyn Write, second: bool) -> io::Result<()> {
    let mut a = Ab::new_res(writer, 0)?;
    a.put(1)?;
    if second { a.put(2)?; }
    Ok(())
}
pub fn consume_gen<W: Write>(mut a: Ab<&mut W>) -> io::Result<()> {
    a.put(1)?;
    Ok(())
}
pub fn escape<'a>(writer: &'a mut dyn Write) -> Ab<&'a mut dyn Write> {
    Ab::new(writer, 0)
}
pub fn overwrite<'a>(writer: &'a mut dyn Write, other: &'a mut dyn Write) {
    let mut a = Ab::new(writer, 0);
    a = Ab::new(other, 1);
}
fn inspect_ab<W: Write>(_owner: &Ab<W>) {}
pub struct Sink;
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { Ok(buf.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
pub fn reassign_inside(writer: &mut Sink) {
    let mut other_sink = Sink;
    let other = &mut other_sink;
    let mut a = Ab::new(writer, 0);
    a.replace_inside(other);
}
pub fn reassign_inside_mem(writer: &mut Sink) {
    let mut other_sink = Sink;
    let other = &mut other_sink;
    let mut a = Ab::new(writer, 0);
    let _old = a.replace_inside_mem(other);
}
pub fn reassign_whole(writer: &mut Sink) {
    let mut other_sink = Sink;
    let other = &mut other_sink;
    let mut a = Ab::new(writer, 0);
    a.replace_whole(Ab::new(other, 1));
}
pub fn pass_whole_owner(writer: &mut Sink) {
    let mut a = Ab::new(writer, 0);
    a.pass_whole();
}
pub struct Relay;
impl Relay {
    fn piece(&self, writer: &mut dyn Write, x: u8) -> io::Result<()> {
        writer.write_all(&[x])
    }
}
pub fn forward_method(writer: &mut dyn Write, second: bool) -> io::Result<()> {
    let relay = Relay;
    relay.piece(writer, 1)?;
    if second { relay.piece(writer, 2)?; }
    Ok(())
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
    for (second, mode, fail_at) in [
        (true, 0u64, 99u64), (false, 0, 99),
        (true, 1, 1), (true, 1, 2), (true, 1, 3), (false, 1, 2),
        (true, 2, 99), (true, 3, 99), (true, 4, 99),
    ] {
        let mut w = log(mode, fail_at);
        let result = tunnel_dyn(&mut w, second);
        report("dyn", result, w);
    }
    for (second, mode, fail_at) in [
        (true, 0u64, 99u64), (true, 1, 1), (true, 1, 2), (true, 1, 3), (true, 4, 99),
    ] {
        let mut w = log(mode, fail_at);
        let result = tunnel_gen(&mut w, second);
        report("gen", result, w);
    }
    for (second, mode, fail_at) in [
        (true, 0u64, 99u64), (true, 1, 1), (true, 1, 2), (true, 1, 3), (true, 4, 99),
    ] {
        let mut w = log(mode, fail_at);
        let result = tunnel_res(&mut w, second);
        report("res", result, w);
    }
    for (second, mode, fail_at) in [
        (true, 0u64, 99u64), (true, 1, 1), (true, 1, 2), (false, 1, 2), (true, 4, 99),
    ] {
        let mut w = log(mode, fail_at);
        let result = forward_method(&mut w, second);
        report("fwd", result, w);
    }
}
"""

BLOOD_PREAMBLE = r"""
priv struct LoanWriteLog { data: Vec<u8>, events: Vec<u8>, write_calls: u64, mode: u64, fail_at: u64, interrupted_seen: bool }
impl BaTrait_std_io_Write for LoanWriteLog {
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
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        let at: u64 = 0u64
        while at < arg1.len() {
            match BaTrait_std_io_Write.write(mut arg0, arg1[at..]) {
                .Ok(n) => {
                    if n == 0u64 {
                        return .Err(BaIoError { kind: .WriteZero, message: "write zero" })
                    }
                    at = at + n
                },
                .Err(e) => {
                    match e.kind {
                        .Interrupted => {},
                        _ => return .Err(e)
                    }
                }
            }
        }
        .Ok(())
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

priv fn loan_error_code(move result: std.Result<(), BaError0>) -> u64 {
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
    source.write_text(SOURCE + ORACLE_SUFFIX)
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
    call = {
        "dyn": "tunnel_dyn<LoanWriteLog>",
        "gen": "tunnel_gen<LoanWriteLog>",
        "res": "tunnel_res<LoanWriteLog>",
        "fwd": "forward_method<LoanWriteLog>",
    }[label]
    modes = {
        "dyn": [(True,0,99),(False,0,99),(True,1,1),(True,1,2),(True,1,3),(False,1,2),(True,2,99),(True,3,99),(True,4,99)],
        "gen": [(True,0,99),(True,1,1),(True,1,2),(True,1,3),(True,4,99)],
        "res": [(True,0,99),(True,1,1),(True,1,2),(True,1,3),(True,4,99)],
        "fwd": [(True,0,99),(True,1,1),(True,1,2),(False,1,2),(True,4,99)],
    }
    seen = sum(1 for prior in range(index) if blood_case.rows[prior].split("|")[0] == label)
    second, mode, fail_at = modes[label][seen]
    provide_open = "    provide { Reserve } {\n" if label == "res" else ""
    provide_close = "    }\n" if label == "res" else ""
    indent = "    " if label == "res" else ""
    body = f"""
test "writer loan case {index}" {{
    let w = LoanWriteLog {{ data: [], events: [], write_calls: 0u64, mode: {mode}u64, fail_at: {fail_at}u64, interrupted_seen: false }}
{provide_open}{indent}    let result = try {call}(mut w, {str(second).lower()})
{indent}    assert loan_error_code(move result) == {code}u64
{provide_close}    assert w.write_calls == {write_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
}}
"""
    blood_case.rows[index] = row
    return body
blood_case.rows = {}


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class WriterLoans(unittest.TestCase):
    def test_writer_loans_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            self.assertEqual(len(rows), 24)
            blood_case.rows = {}
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["tunnel_dyn"])
            self.assertIsNone(functions["tunnel_gen"])
            self.assertIsNone(functions["tunnel_res"])
            self.assertIsNone(functions["forward_method"])
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, row) for i, row in enumerate(rows))
            (port / "writer_loan_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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

    def test_unsupported_loan_shapes_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertEqual(functions["consume_gen"], "borrowed generic argument &mut W")
            self.assertIsNotNone(functions["escape"])
            self.assertIsNotNone(functions["overwrite"])
            self.assertEqual(functions["reassign_inside"], "mutated stored mutable object")
            self.assertEqual(functions["reassign_inside_mem"], "mutated stored mutable object")
            self.assertEqual(functions["reassign_whole"], "mutated stored mutable object")
            self.assertEqual(functions["pass_whole_owner"], "mutated stored mutable object")
