"""Differential proof for image's real AutoBreak bodies and structured drop lowering."""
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


RUST_ORACLE = r'''
#[path="autobreak.rs"]
mod autobreak;
use autobreak::AutoBreak;
use std::io::{self, Write};

struct Rec {
    data: Vec<u8>,
    events: Vec<u8>,
    offered: Vec<u8>,
    lens: Vec<u64>,
    write_calls: u64,
    flush_calls: u64,
    mode: u64,
}

impl Write for Rec {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_calls += 1;
        self.events.push(1);
        self.offered.extend_from_slice(buf);
        self.lens.push(buf.len() as u64);
        match self.mode {
            1 => {
                let n = buf.len().min(2);
                self.data.extend_from_slice(&buf[..n]);
                Ok(n)
            }
            2 if self.write_calls == 1 => Err(io::ErrorKind::Interrupted.into()),
            3 if self.write_calls == 1 => Ok(0),
            4 if self.write_calls == 1 => {
                let n = buf.len().min(2);
                self.data.extend_from_slice(&buf[..n]);
                Ok(n)
            }
            4 if self.write_calls == 2 => Err(io::ErrorKind::InvalidData.into()),
            _ => {
                self.data.extend_from_slice(buf);
                Ok(buf.len())
            }
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flush_calls += 1;
        self.events.push(2);
        if self.mode == 5 {
            Err(io::ErrorKind::InvalidData.into())
        } else {
            Ok(())
        }
    }
}

fn hex(xs: &[u8]) -> String {
    xs.iter().map(|x| format!("{:02x}", x)).collect()
}
fn nums(xs: &[u64]) -> String {
    xs.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}
fn errcode(e: &io::Error) -> u64 {
    match e.kind() {
        io::ErrorKind::Interrupted => 1,
        io::ErrorKind::WriteZero => 2,
        io::ErrorKind::InvalidData => 3,
        _ => 99,
    }
}
fn wout(r: io::Result<usize>) -> u64 {
    match r { Ok(n) => 1000 + n as u64, Err(e) => errcode(&e) }
}
fn uout(r: io::Result<()>) -> u64 {
    match r { Ok(()) => 0, Err(e) => errcode(&e) }
}
fn finish(name: &str, outcomes: &[u64], w: &Rec) {
    println!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        name,
        nums(outcomes),
        hex(&w.data),
        nums(&w.events.iter().map(|x| *x as u64).collect::<Vec<_>>()),
        hex(&w.offered),
        nums(&w.lens),
        w.write_calls,
        w.flush_calls,
    );
}
fn run_case(name: &str, mode: u64, cap: usize, chunks: &[&[u8]], flush_after: bool) {
    let mut w = Rec { data: vec![], events: vec![], offered: vec![], lens: vec![], write_calls: 0, flush_calls: 0, mode };
    let mut outcomes = Vec::new();
    {
        let mut ab = AutoBreak::new(&mut w, cap).unwrap();
        for chunk in chunks {
            outcomes.push(wout(ab.write(chunk)));
        }
        if flush_after {
            outcomes.push(uout(ab.flush()));
        }
    }
    finish(name, &outcomes, &w);
}
fn main() {
    run_case("aligned", 0, 10, &[b"0123456789", b"0123456789"], false);
    run_case("greater", 0, 10, &[b"012", b"345", b"0123456789", b"012345678910", b"_"], false);
    run_case("partial", 1, 10, &[b"abcdefghi"], true);
    run_case("interrupted", 2, 10, &[b"abcdefghi"], true);
    run_case("writezero", 3, 10, &[b"abcdefghi"], true);
    run_case("partialfail", 4, 10, &[b"abcdefghi"], true);
    run_case("flusherr", 5, 10, &[b"abcdefghi"], true);
    run_case("boundary", 0, 5, &[b"ab", b"cde", b"x"], false);
    run_case("emptydrop", 0, 10, &[], false);
    run_case("small", 0, 10, &[b"abc"], false);
}
'''

BLOOD_PREAMBLE = r"""
priv struct AbWriteLog { data: Vec<u8>, events: Vec<u8>, offered: Vec<u8>, lens: Vec<u64>, write_calls: u64, flush_calls: u64, mode: u64 }
impl BaTrait_std_io_Write for AbWriteLog {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.write_calls = arg0.write_calls + 1u64
        arg0.events.push(1u8)
        arg0.lens.push(arg1.len())
        let copyi: u64 = 0u64
        while copyi < arg1.len() { arg0.offered.push(arg1[copyi]); copyi = copyi + 1u64 }
        if arg0.mode == 1u64 {
            let n: u64 = if arg1.len() < 2u64 { arg1.len() } else { 2u64 }
            let j: u64 = 0u64
            while j < n { arg0.data.push(arg1[j]); j = j + 1u64 }
            let out: std.Result<u64, BaIoError> = .Ok(n)
            return out
        }
        if (arg0.mode == 2u64) && (arg0.write_calls == 1u64) {
            let out: std.Result<u64, BaIoError> = .Err(BaIoError { kind: .Interrupted, message: "interrupted" })
            return out
        }
        if (arg0.mode == 3u64) && (arg0.write_calls == 1u64) {
            let out: std.Result<u64, BaIoError> = .Ok(0u64)
            return out
        }
        if (arg0.mode == 4u64) && (arg0.write_calls == 1u64) {
            let n: u64 = if arg1.len() < 2u64 { arg1.len() } else { 2u64 }
            let j: u64 = 0u64
            while j < n { arg0.data.push(arg1[j]); j = j + 1u64 }
            let out: std.Result<u64, BaIoError> = .Ok(n)
            return out
        }
        if (arg0.mode == 4u64) && (arg0.write_calls == 2u64) {
            let out: std.Result<u64, BaIoError> = .Err(BaIoError { kind: .InvalidData, message: "invalid data" })
            return out
        }
        let j: u64 = 0u64
        while j < arg1.len() { arg0.data.push(arg1[j]); j = j + 1u64 }
        let out: std.Result<u64, BaIoError> = .Ok(arg1.len())
        out
    }
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> {
        arg0.flush_calls = arg0.flush_calls + 1u64
        arg0.events.push(2u8)
        if arg0.mode == 5u64 {
            let out: std.Result<(), BaIoError> = .Err(BaIoError { kind: .InvalidData, message: "invalid data" })
            return out
        }
        let out: std.Result<(), BaIoError> = .Ok(())
        out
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
fn ab_write_code(move result: std.Result<u64, BaError3>) -> u64 {
    match move result {
        .Ok(v) => 1000u64 + v,
        .Err(e) => match e.value.kind { .Interrupted => 1u64, .WriteZero => 2u64, .InvalidData => 3u64, _ => 99u64 }
    }
}
fn ab_unit_code(move result: std.Result<(), BaError3>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match e.value.kind { .Interrupted => 1u64, .WriteZero => 2u64, .InvalidData => 3u64, _ => 99u64 }
    }
}
"""

CASES = {
    "aligned": (0, 10, [[48,49,50,51,52,53,54,55,56,57],[48,49,50,51,52,53,54,55,56,57]], False),
    "greater": (0, 10, [[48,49,50],[51,52,53],[48,49,50,51,52,53,54,55,56,57],[48,49,50,51,52,53,54,55,56,57,49,48],[95]], False),
    "partial": (1, 10, [[97,98,99,100,101,102,103,104,105]], True),
    "interrupted": (2, 10, [[97,98,99,100,101,102,103,104,105]], True),
    "writezero": (3, 10, [[97,98,99,100,101,102,103,104,105]], True),
    "partialfail": (4, 10, [[97,98,99,100,101,102,103,104,105]], True),
    "flusherr": (5, 10, [[97,98,99,100,101,102,103,104,105]], True),
    "boundary": (0, 5, [[97,98],[99,100,101],[120]], False),
    "emptydrop": (0, 10, [], False),
    "small": (0, 10, [[97,98,99]], False),
}


def rust_rows(root):
    shutil.copy(IMAGE / "src/codecs/pnm/autobreak.rs", root / "autobreak.rs")
    source = root / "oracle.rs"
    source.write_text(RUST_ORACLE)
    binary = root / "oracle-bin"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", source, "-o", binary],
        check=True,
        capture_output=True,
        text=True,
    )
    lines = subprocess.check_output([binary], text=True).splitlines()
    rows = {}
    for line in lines:
        name, outcomes, data, events, offered, lens, writes, flushes = line.split("|")
        rows[name] = {
            "outcomes": [] if outcomes == "" else [int(x) for x in outcomes.split(",")],
            "data": data,
            "events": [] if events == "" else [int(x) for x in events.split(",")],
            "offered": offered,
            "lens": [] if lens == "" else [int(x) for x in lens.split(",")],
            "writes": int(writes),
            "flushes": int(flushes),
        }
    assert set(rows) == set(CASES)
    return rows


def vec_assertions(name, values, suffix):
    lines = [f"    assert {name}.len() == {len(values)}u64"]
    lines.extend(f"    assert {name}[{i}] == {value}{suffix}" for i, value in enumerate(values))
    return "\n".join(lines)


def hex_values(text):
    return [int(text[i:i + 2], 16) for i in range(0, len(text), 2)]


def blood_case(name, expected):
    mode, cap, chunks, flush_after = CASES[name]
    lines = [f'test "autobreak {name}" {{']
    lines.append(f"    let log = AbWriteLog {{ data: [], events: [], offered: [], lens: [], write_calls: 0u64, flush_calls: 0u64, mode: {mode}u64 }}")
    lines.append("    provide { Reserve } {")
    lines.append(f"        let ab = codecs__pnm__autobreak__AutoBreak_W__new<AbWriteLog>(move log, {cap}u64)?")
    outcome_iter = iter(expected["outcomes"])
    for index, chunk in enumerate(chunks):
        outcome = next(outcome_iter)
        values = ", ".join(f"{x}u8" for x in chunk)
        lines.append(f"        let input{index}: Vec<u8> = [{values}]")
        lines.append(f"        let wr{index} = try codecs__pnm__autobreak__AutoBreak_W__write<AbWriteLog>(mut ab, input{index}[..])")
        lines.append(f"        assert ab_write_code(move wr{index}) == {outcome}u64")
    if flush_after:
        outcome = next(outcome_iter)
        lines.append("        let fr = try codecs__pnm__autobreak__AutoBreak_W__flush<AbWriteLog>(mut ab)")
        lines.append(f"        assert ab_unit_code(move fr) == {outcome}u64")
    lines.append("        codecs__pnm__autobreak__AutoBreak_W__drop<AbWriteLog>(mut ab)")
    lines.append(vec_assertions("((ab.wrapped).data)", hex_values(expected["data"]), "u8"))
    lines.append(vec_assertions("((ab.wrapped).events)", expected["events"], "u8"))
    lines.append(vec_assertions("((ab.wrapped).offered)", hex_values(expected["offered"]), "u8"))
    lines.append(vec_assertions("((ab.wrapped).lens)", expected["lens"], "u64"))
    lines.append(f"    assert (ab.wrapped).write_calls == {expected['writes']}u64")
    lines.append(f"    assert (ab.wrapped).flush_calls == {expected['flushes']}u64")
    lines.append("    }")
    lines.append("}")
    return "\n".join(lines)


NEGATIVE_SOURCE = r'''
pub struct Loud { pub x: u32 }
impl Drop for Loud { fn drop(&mut self) { self.x = self.x.wrapping_add(1); } }
pub struct Inner { pub x: u32 }
impl Drop for Inner { fn drop(&mut self) { self.x = self.x.wrapping_add(2); } }
pub struct Outer { pub inner: Inner }
impl Drop for Outer { fn drop(&mut self) { self.inner.x = self.inner.x.wrapping_add(3); } }
pub struct Wrap<T> { pub inner: T }
impl<T> Drop for Wrap<T> { fn drop(&mut self) { } }
pub fn overwrite() -> u32 {
    let mut loud = Loud { x: 1 };
    loud = Loud { x: 2 };
    loud.x
}
pub fn param_drop(x: Loud) -> u32 { x.x }
pub fn temporary() -> u32 {
    Loud { x: 3 }.x
}
pub fn moved_into_vec() -> u32 {
    let loud = Loud { x: 1 };
    let mut values = Vec::new();
    values.push(loud);
    values.len() as u32
}
pub fn returned() -> Loud {
    let loud = Loud { x: 1 };
    loud
}
pub fn nested() -> u32 {
    let outer = Outer { inner: Inner { x: 1 } };
    outer.inner.x
}
pub fn nested_generic() -> u32 {
    let outer = Wrap { inner: Inner { x: 1 } };
    outer.inner.x
}
pub fn result_payload() -> u32 {
    let result: Result<u32, Loud> = Err(Loud { x: 1 });
    match result {
        Err(ref e) => e.x,
        Ok(value) => value,
    }
}
pub fn scoped_positive() -> u32 {
    let mut loud = Loud { x: 1 };
    loud.x += 1;
    loud.x
}
pub fn early(cond: bool) -> u32 {
    let loud = Loud { x: 1 };
    if cond { return 7; }
    loud.x
}
pub fn fallible(cond: bool) -> Result<u32, u8> {
    let loud = Loud { x: 1 };
    if cond { return Err(9); }
    Ok(loud.x)
}
fn source(cond: bool) -> Result<u32, u8> { if cond { Err(3) } else { Ok(4) } }
pub fn question(cond: bool) -> Result<u32, u8> {
    let loud = Loud { x: 1 };
    let value = source(cond)?;
    Ok(value + loud.x)
}
pub fn two(cond: bool) -> u32 {
    let first = Loud { x: 1 };
    let second = Loud { x: 2 };
    if cond { first.x } else { second.x }
}
pub fn inner_positive(cond: bool) -> u32 {
    let mut total = 0;
    {
        let loud = Loud { x: 1 };
        total += loud.x;
    }
    if cond { total += 1; }
    total
}
pub fn loop_positive(n: u32) -> u32 {
    let mut total = 0;
    for i in 0..n {
        let loud = Loud { x: 1 };
        if i == 0 { continue; }
        if i > 3 { break; }
        total += loud.x;
    }
    total
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class AutoBreakDrop(unittest.TestCase):
    def translate_image(self, root):
        port = root / "port"
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True, env=env)
        report = json.loads((port / "translation.json").read_text())
        return port, {f["name"]: f["todo"] for f in report["functions"]}, env

    def test_real_autobreak_bodies_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = rust_rows(root)
            port, functions, env = self.translate_image(root)
            for name in [
                "codecs__pnm__autobreak__AutoBreak_W__new",
                "codecs__pnm__autobreak__AutoBreak_W__flush_buf",
                "codecs__pnm__autobreak__AutoBreak_W__write",
                "codecs__pnm__autobreak__AutoBreak_W__flush",
                "codecs__pnm__autobreak__AutoBreak_W__drop",
            ]:
                self.assertIsNone(functions[name], name)
            tests = [BLOOD_PREAMBLE]
            tests.extend(blood_case(name, rows[name]) for name in CASES)
            (port / "autobreak_test.blood").write_text("namespace baport\n" + "\n".join(tests))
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
                timeout=240,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertRegex(run.stdout, r"executed=10 passed=10")

    def test_drop_lowering_accepts_scope_and_rejects_unproved_paths(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "dropprobe.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "dropport"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True, env=env)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["scoped_positive"])
            self.assertEqual(functions["overwrite"], "reassigned observable drop local")
            self.assertEqual(functions["param_drop"], "unregistered observable drop")
            self.assertEqual(functions["temporary"], "temporary observable drop")
            self.assertEqual(functions["moved_into_vec"], "moved observable drop local")
            self.assertEqual(functions["returned"], "moved observable drop local")
            self.assertEqual(functions["nested"], "unsupported item Outer")
            self.assertEqual(functions["nested_generic"], "drop field glue")
            self.assertEqual(functions["result_payload"], "unregistered observable drop")
            for name in ["early", "fallible", "question", "two", "inner_positive", "loop_positive"]:
                self.assertIsNone(functions[name], name)
            text = (port / "port.blood").read_text()
            self.assertIn("defer Loud_drop(mut loud)", text)
            for name in ["early", "fallible", "question"]:
                start = text.index(f"pub fn {name}")
                body = text[start:text.index("\n}\n", start)]
                self.assertIn("defer Loud_drop(mut loud)", body, name)
            start = text.index("pub fn two")
            body = text[start:text.index("\n}\n", start)]
            first = body.index("defer Loud_drop(mut first)")
            second = body.index("defer Loud_drop(mut second)")
            self.assertLess(first, second)
            start = text.index("pub fn loop_positive")
            body = text[start:text.index("\n}\n", start)]
            loop_at = body.index("for baItem")
            defer_at = body.index("defer Loud_drop(mut loud)")
            self.assertLess(loop_at, defer_at)
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--db", root / "drop-check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_values_whose_destructor_would_run_elsewhere_stay_blocked(self):
        source = """
pub struct Guard { pub n: u32 }
impl Drop for Guard { fn drop(&mut self) { assert!(self.n != 0); } }
pub struct Holder { pub g: Guard }
pub fn pass<T>(x: T) -> T { x }
pub fn eat<T>(_x: T) -> u32 { 1 }
pub fn param(g: Guard) -> u32 { g.n }
pub fn eaten(g: Guard) -> u32 { eat(g) }
pub fn held(n: u32) -> u32 { let h = Holder { g: Guard { n } }; h.g.n }
pub fn eaten_holder(n: u32) -> u32 { eat(Holder { g: Guard { n } }) }
pub fn mapped(n: u32) -> Option<u32> { Some(Guard { n }).map(|g| g.n) }
pub fn captured(n: u32) -> usize {
    let g = Box::new(Guard { n });
    (0..3u32).filter_map(move |_| Some(g.n.to_string())).take(0).count()
}
pub fn through(g: Guard) -> Guard { pass(g) }
pub fn local(n: u32) -> u32 { let g = Guard { n }; g.n }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "input.rs").write_text(source)
            subprocess.run([*CLI, root / "input.rs", root / "port"], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((root / "port/translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("param", "eaten", "held", "eaten_holder", "mapped", "captured"):
                self.assertRegex(todos[name] or "", "observable drop", name)
            for name in ("through", "local"):
                self.assertIsNone(todos[name], name)


if __name__ == "__main__":
    unittest.main()
