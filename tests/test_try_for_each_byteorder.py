"""Differential proof for try_for_each and byteorder writes on writer objects."""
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
use byteorder_lite::{BigEndian, LittleEndian, WriteBytesExt};
use std::io::{self, Write};

pub enum E2 { Io(io::Error) }

pub fn write_each(writer: &mut dyn Write, samples: &[u16]) -> io::Result<()> {
    samples.iter().try_for_each(|&sample| writer.write_u16::<BigEndian>(sample))
}
pub fn write_each_map(writer: &mut dyn Write, samples: &[u16]) -> Result<(), E2> {
    samples.iter().try_for_each(|&sample| {
        writer.write_u16::<BigEndian>(sample).map_err(E2::Io)
    })
}
pub fn write_little(writer: &mut dyn Write, samples: &[u16]) -> io::Result<()> {
    samples.iter().try_for_each(|&sample| writer.write_u16::<LittleEndian>(sample))
}
pub fn write_one(writer: &mut dyn Write, sample: u16) -> io::Result<()> {
    writer.write_u16::<BigEndian>(sample)
}
pub fn write_empty(writer: &mut dyn Write) -> io::Result<()> {
    let samples: &[u16] = &[];
    samples.iter().try_for_each(|&sample| writer.write_u16::<BigEndian>(sample))
}
"""

ORACLE = r"""
use bo_try_fixture::*;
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
struct AllLog { data: Vec<u8>, events: Vec<u8>, write_calls: u64, all_calls: u64 }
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
fn code(result: io::Result<()>) -> u8 {
    match result {
        Ok(()) => 0,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => 1,
        Err(e) if e.kind() == io::ErrorKind::WriteZero => 2,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => 3,
        Err(_) => 99,
    }
}
fn log(mode: u64, fail_at: u64) -> Log {
    Log { data: Vec::new(), events: Vec::new(), write_calls: 0, mode, fail_at, interrupted_seen: false }
}
fn report(label: &str, result: io::Result<()>, w: Log) {
    println!("{}|{}|{}|{}|{}", label, code(result), bytes(&w.data), bytes(&w.events), w.write_calls);
}
fn report_map(label: &str, result: Result<(), E2>, w: Log) {
    let io = result.map_err(|e| match e { E2::Io(io) => io });
    report(label, io, w);
}
fn main() {
    let samples = [0u16, 1, 255, 256, 4660, 65535];
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(1,3),(1,5),(1,8),(2,99),(3,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = write_each(&mut w, &samples);
        report(&format!("each-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,3),(2,99),(3,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = write_each_map(&mut w, &samples);
        report_map(&format!("map-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(1,2),(2,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = write_little(&mut w, &[1u16, 256, 4660, 65535]);
        report(&format!("little-m{mode}-f{fail_at}"), result, w);
    }
    for (mode, fail_at) in [(0u64,99u64),(1,1),(2,99),(4,99)] {
        let mut w = log(mode, fail_at);
        let result = write_one(&mut w, 4660);
        report(&format!("one-m{mode}-f{fail_at}"), result, w);
    }
    for mode in [0u64, 1, 4] {
        let mut w = log(mode, 1);
        let result = write_empty(&mut w);
        report(&format!("empty-m{mode}"), result, w);
    }
    let mut w = AllLog { data: Vec::new(), events: Vec::new(), write_calls: 0, all_calls: 0 };
    let result = write_each(&mut w, &samples[..3]);
    println!("alloverride|{}|{}|{}|{}|{}", result.is_ok() as u8, bytes(&w.data), bytes(&w.events), w.write_calls, w.all_calls);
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

priv fn io_error_code(move result: std.Result<(), BaError0>) -> u64 {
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
priv fn mapped_error_code(move result: std.Result<(), BaError1>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match move e.value {
            .Io { field0: io } => match io.kind {
                .Interrupted => 1u64,
                .WriteZero => 2u64,
                .InvalidData => 3u64,
                _ => 99u64
            }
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
    (root / "src/main.rs").write_text(ORACLE)
    proc = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
        cwd=root,
        text=True,
        capture_output=True,
    )
    if proc.returncode:
        raise AssertionError(proc.stdout + proc.stderr)
    return proc.stdout.splitlines()


MODES = {
    "each": [(0, 99), (1, 1), (1, 2), (1, 3), (1, 5), (1, 8), (2, 99), (3, 99), (4, 99)],
    "map": [(0, 99), (1, 1), (1, 3), (2, 99), (3, 99), (4, 99)],
    "little": [(0, 99), (1, 1), (1, 2), (2, 99), (4, 99)],
    "one": [(0, 99), (1, 1), (2, 99), (4, 99)],
    "empty": [(0, 1), (1, 1), (4, 1)],
}


def blood_case(index, row):
    parts = row.split("|")
    if parts[0] == "alloverride":
        ok, data, events, write_calls, all_calls = parts[1:]
        return f"""
test "byteorder write_all override case {index}" {{
    let w = FmtAllOverrideLog {{ data: [], events: [], write_calls: 0u64, all_calls: 0u64 }}
    let result = try write_each<FmtAllOverrideLog>(mut w, [0u16, 1u16, 255u16])
    assert io_error_code(move result) == {1 - int(ok)}u64
    assert w.write_calls == {write_calls}u64
    assert w.all_calls == {all_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
}}
"""
    label, code, data, events, write_calls = parts
    stem = label.split("-")[0]
    seen = sum(1 for prior in range(index) if blood_case.rows[prior].split("|")[0].split("-")[0] == stem)
    mode, fail_at = MODES[stem][seen]
    call = {
        "each": "write_each<FmtWriteLog>(mut w, [0u16, 1u16, 255u16, 256u16, 4660u16, 65535u16])",
        "map": "write_each_map<FmtWriteLog>(mut w, [0u16, 1u16, 255u16, 256u16, 4660u16, 65535u16])",
        "little": "write_little<FmtWriteLog>(mut w, [1u16, 256u16, 4660u16, 65535u16])",
        "one": "write_one<FmtWriteLog>(mut w, 4660u16)",
        "empty": "write_empty<FmtWriteLog>(mut w)",
    }[stem]
    error = "mapped_error_code" if stem == "map" else "io_error_code"
    body = f"""
test "byteorder case {index}" {{
    let w = FmtWriteLog {{ data: [], events: [], write_calls: 0u64, mode: {mode}u64, fail_at: {fail_at}u64, interrupted_seen: false }}
    let result = try {call}
    assert {error}(move result) == {code}u64
    assert w.write_calls == {write_calls}u64
{vec_assertions('w.data', data)}
{vec_assertions('w.events', events)}
}}
"""
    blood_case.rows[index] = row
    return body
blood_case.rows = {}


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class TryForEachByteOrder(unittest.TestCase):
    def make_crate(self, root, source=SOURCE, dependency='"=0.1.0"'):
        (root / "src").mkdir()
        (root / "src/lib.rs").write_text(source)
        (root / "Cargo.toml").write_text(f"""[package]
name = "bo_try_fixture"
version = "0.1.0"
edition = "2024"

[dependencies]
byteorder-lite = {dependency}
""")

    def translate(self, root):
        port = root / "port"
        proc = subprocess.run([*CLI, root / "Cargo.toml", port], capture_output=True, text=True)
        if proc.returncode:
            raise AssertionError(proc.stdout + proc.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_try_for_each_byteorder_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            self.make_crate(root)
            rows = rust_rows(root)
            blood_case.rows = {}
            report = self.translate(root)
            functions = {item["name"]: item.get("todo") for item in report["functions"]}
            self.assertEqual(
                functions,
                dict.fromkeys(["write_each", "write_each_map", "write_little", "write_one", "write_empty"]),
            )
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(i, row) for i, row in enumerate(rows))
            port = root / "port"
            (port / "try_each_test.blood").write_text("namespace baport\n" + "\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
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

    def test_unproven_try_for_each_and_byteorder_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = "#![feature(try_trait_v2)]\n" + SOURCE + r"""
struct OverrideTry<'a> { data: &'a [u16], at: usize }
impl Iterator for OverrideTry<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        let out = self.data.get(self.at).copied();
        self.at += usize::from(out.is_some());
        out
    }
    fn try_for_each<F, R>(&mut self, mut f: F) -> R
    where F: FnMut(u16) -> R, R: std::ops::Try<Output = ()> {
        let _ = f(0);
        panic!("custom try_for_each")
    }
}
pub fn custom_try(writer: &mut dyn Write, values: &[u16]) -> io::Result<()> {
    let mut it = OverrideTry { data: values, at: 0 };
    it.try_for_each(|sample| writer.write_u16::<BigEndian>(sample))
}
pub fn write_u32_unsupported(writer: &mut dyn Write, sample: u32) -> io::Result<()> {
    writer.write_u32::<BigEndian>(sample)
}
"""
            self.make_crate(root, source)
            report = self.translate(root)
            functions = {item["name"]: item.get("todo") for item in report["functions"]}
            self.assertIsNotNone(functions["custom_try"])
            self.assertIsNotNone(functions["write_u32_unsupported"])
