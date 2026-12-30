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
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SERDEP = '''
pub trait Error: Sized {
    fn custom(msg: &str) -> Self;
}
pub trait Visitor<'de>: Sized {
    type Value;
    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: Error;
    fn visit_some<D>(self, d: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>;
    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: Error;
    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E>
    where
        E: Error;
}
pub trait Deserializer<'de>: Sized {
    type Error: Error;
    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>;
    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>;
}
'''

USER = '''
use serdecore::{Deserializer, Error, Visitor};

pub struct Err1 {
    pub code: i32,
}
impl Error for Err1 {
    fn custom(_msg: &str) -> Self {
        Err1 { code: 1 }
    }
}

pub enum Val {
    Null,
    Bool(bool),
}

pub struct ValDe {
    pub v: Val,
}
impl<'de> Deserializer<'de> for ValDe {
    type Error = Err1;
    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Err1>
    where
        V: Visitor<'de>,
    {
        match self.v {
            Val::Null => visitor.visit_unit(),
            Val::Bool(b) => visitor.visit_bool(b),
        }
    }
    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value, Err1>
    where
        V: Visitor<'de>,
    {
        match self.v {
            Val::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }
}
'''

CONVERSION = '''
use std::io::{self, Write};
pub struct ImageError { pub code: i32 }
impl From<io::Error> for ImageError {
    fn from(_e: io::Error) -> Self { ImageError { code: 2 } }
}
pub fn write_header<W: Write>(w: &mut W, n: u32) -> Result<u32, ImageError> {
    w.write_all(&[n as u8])?;
    Ok(n + 1)
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WitnessErrorBridge(unittest.TestCase):
    def test_owned_field_as_exclusive_object(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "packet.rs"
            source.write_text("""
use std::io::{self, Write};
pub struct Packet { a: u8, b: u8 }
pub struct Out<W> { writer: W }
impl Packet {
    pub fn emit(&self, w: &mut dyn Write) -> io::Result<()> {
        w.write_all(&[self.a, self.b])
    }
}
pub fn send<W: Write>(mut out: Out<W>, data: Packet) -> io::Result<Out<W>> {
    data.emit(&mut out.writer)?;
    data.emit(&mut out.writer)?;
    Ok(out)
}
pub fn forward<W: Write>(out: Out<W>, data: Packet) -> io::Result<Out<W>> {
    send(out, data)
}
pub fn twice<W: Write>(out: Out<W>, data: Packet) -> io::Result<Out<W>> {
    forward(out, data)
}
pub fn borrowed<W: Write>(out: &mut Out<W>, data: Packet) -> io::Result<()> {
    data.emit(&mut out.writer)
}
pub fn nested<W: Write>(mut out: Out<Out<W>>, data: Packet) -> io::Result<()> {
    data.emit(&mut out.writer.writer)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("Packet_emit", "send", "forward", "twice"):
                self.assertIsNone(functions[name], name)
            for name in ("borrowed", "nested"):
                self.assertTrue(functions[name], name)
            (port / "packet_test.blood").write_text("""
namespace baport
priv struct Sink { calls: u64, stop: u64 }
impl BaTrait_std_io_Write for Sink {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        assert arg1.len() == 2 && arg1[0] == 7 && arg1[1] == 12
        arg0.calls = arg0.calls + 1u64
        if arg0.calls == arg0.stop {
            return .Err(BaIoError { kind: .BrokenPipe, message: "pipe" })
        }
        .Ok(arg1.len())
    }
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        assert arg1.len() == 2 && arg1[0] == 7 && arg1[1] == 12
        arg0.calls = arg0.calls + 1u64
        if arg0.calls == arg0.stop {
            return .Err(BaIoError { kind: .BrokenPipe, message: "pipe" })
        }
        .Ok(())
    }
}
test "both writes advance the same owned field" {
    let out = Out<Sink> { writer: Sink { calls: 0, stop: 0 } }
    let result = try send<Sink>(move out, move Packet { a: 7, b: 12 })
    assert match result { .Ok(v) => v.writer.calls == 2, _ => false }
}
test "the second error reaches both callers" {
    let out = Out<Sink> { writer: Sink { calls: 0, stop: 2 } }
    let result = try twice<Sink>(move out, move Packet { a: 7, b: 12 })
    assert match result {
        .Err(e) => e.value.kind == BaIoErrorKind.BrokenPipe && e.value.message == "pipe",
        _ => false
    }
}
""")
            subprocess.run(["blood", "check", "--all-errors", "--db", root / "check"], cwd=port, check=True)
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}, check=True,
            )

    def test_shared_object_forwarded_to_static_operation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            dep = root / "auxiliary"
            dep.mkdir()
            package = '[package]\nname="{}"\nversion="0.1.0"\nedition="2021"\n[lib]\npath="lib.rs"\n'
            (dep / "Cargo.toml").write_text(package.format("auxiliary"))
            manifest = root / "Cargo.toml"
            manifest.write_text(package.format("fixture") + '[dependencies]\nauxiliary={path="auxiliary"}\n')
            (dep / "lib.rs").write_text("""
pub trait Label { fn offset(&self) -> u32; }
pub trait Code { fn build(value: u32, obj: &dyn Label) -> Self; }
impl Code for u32 {
    fn build(value: u32, obj: &dyn Label) -> Self { value + obj.offset() }
}
pub trait Sink: Sized {
    type Output;
    fn accept(self, n: u32) -> Result<Self::Output, u32>;
    fn bias(&self) -> u32;
}
impl<T: Sink> Label for T {
    fn offset(&self) -> u32 { self.bias() }
}
""")
            (root / "lib.rs").write_text("""
use auxiliary::{Code, Label, Sink};
pub struct Source { pub value: u32 }
impl Source {
    fn payload(&self) -> u32 { self.value * 2 }
    pub fn report<R: Code>(&self, label: &dyn Label) -> R {
        Code::build(self.payload(), label)
    }
}
pub fn route<S: Sink>(source: &Source, sink: S) -> Result<S::Output, u32> {
    if source.value > 10 { sink.accept(source.value) }
    else { Err(source.report(&sink)) }
}
pub fn wrap<S: Sink>(source: &Source, sink: S) -> Result<S::Output, u32> {
    route(source, sink)
}
pub fn owned<S: Sink>(source: Source, sink: S) -> Result<S::Output, u32> {
    Err(source.report(&sink))
}
pub fn indirect<S: Sink>(source: &Source, sink: S) -> Result<S::Output, u32> {
    let other = sink;
    Err(source.report(&other))
}
pub fn effects<R: Code>(source: &Source, label: &dyn Label) -> R {
    assert!(source.value > 0);
    Code::build(source.payload(), label)
}
pub struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { panic!("must not disappear") }
}
impl Sink for Guard {
    type Output = u32;
    fn bias(&self) -> u32 { 1 }
    fn accept(self, n: u32) -> Result<u32, u32> { Ok(n) }
}
pub fn guarded(source: &Source) -> Result<u32, u32> {
    route(source, Guard)
}
""")
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

            def run(*command, cwd=port):
                result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                return result.stdout or result.stderr

            run(*CLI, manifest, port, cwd=root)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("Source_report", "Source_report__u32", "route", "wrap", "owned"):
                self.assertIsNone(functions[name])
            for name in ("indirect", "effects", "guarded"):
                self.assertIsNotNone(functions[name])

            (root / "src").mkdir()
            (root / "src/main.rs").write_text("""
use fixture::{Source, owned, route, wrap};
struct Probe(u32);
impl auxiliary::Sink for Probe {
    type Output = u32;
    fn bias(&self) -> u32 { self.0 }
    fn accept(self, n: u32) -> Result<u32, u32> { Ok(n + self.0) }
}
fn main() {
    let small = Source { value: 4 };
    let large = Source { value: 17 };
    println!("{}", small.report::<u32>(&Probe(7)));
    println!("{}", route(&small, Probe(9)).unwrap_err());
    println!("{}", wrap(&large, Probe(13)).unwrap());
    println!("{}", wrap(&small, Probe(15)).unwrap_err());
    println!("{}", owned(small, Probe(19)).unwrap_err());
}
""")
            direct, error, ok, forwarded, by_value = run("cargo", "run", "--quiet", cwd=root).splitlines()
            with (port / "port.blood").open("a") as f:
                f.write("""
pub struct Probe { bias: u32 }
impl BaTrait_auxiliary_Sink<u32> for Probe {
    fn accept(move arg0: Self, move arg1: u32) -> std.Result<u32, u32> {
        .Ok(arg1 + arg0.bias)
    }
}
impl BaShared_auxiliary_Code_build<u32> for Probe {
    fn invoke(input: u32, object: Self) -> u32 { input + object.bias }
}
test "direct generic and specialized calls retain the object" {
    let p = Probe { bias: 7 }
    let s = Source { value: 4 }
    assert Source_report<u32, Probe>(s, p) == %s
    assert Source_report__u32<Probe>(s, p) == %s
    assert p.bias == 7
}
test "dispatch and forwarding" {
    let r = (try route<u32, Probe>(Source { value: 4 }, Probe { bias: 9 }))
    assert match r { .Err(e) => e.value == %s, _ => false }
    let a = (try wrap<u32, Probe>(Source { value: 17 }, Probe { bias: 13 }))
    assert match a { .Ok(n) => n == %s, _ => false }
    let b = (try wrap<u32, Probe>(Source { value: 4 }, Probe { bias: 15 }))
    assert match b { .Err(e) => e.value == %s, _ => false }
    let c = (try owned<u32, Probe>(Source { value: 4 }, Probe { bias: 19 }))
    assert match c { .Err(e) => e.value == %s, _ => false }
}
""" % (direct, direct, error, ok, forwarded, by_value))
            check = json.loads(run("blood", "check", "--json", "--all-errors", "--db", root / "check"))
            self.assertTrue(check["ok"], check)
            result = run("blood", "test", "--engine", "native", "--db", root / "native")
            self.assertIn("picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", result)

    def test_projection_error_normalizes_across_crates(self):
        # A genuine two-crate Cargo fixture: the Visitor trait lives in the
        # dependency, shaped like serde_core with 'de and where clauses.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            dep = root / "serdecore"
            dep.mkdir()
            (dep / "Cargo.toml").write_text(
                '[package]\nname="serdecore"\nversion="0.1.0"\nedition="2021"\n[lib]\npath="lib.rs"\n'
            )
            (dep / "lib.rs").write_text(SERDEP)
            manifest = root / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="user"\nversion="0.1.0"\nedition="2021"\n[lib]\npath="lib.rs"\n'
                '[dependencies]\nserdecore={path="serdecore"}\n'
            )
            (root / "lib.rs").write_text(USER)
            port = root / "port"
            result = subprocess.run(
                [*CLI, manifest, port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["ValDe_deserialize_any"])
            self.assertIsNone(functions["ValDe_deserialize_option"])
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            (port / "witness_test.blood").write_text(
                '''
namespace baport
pub struct U64Vis { tag: u32 }
impl BaTrait_serdecore_Visitor<u64> for U64Vis {
    fn visit_bool_Err1(move arg0: Self, move arg1: bool) -> std.Result<u64, Err1> { std.Result<u64, Err1>.Ok(if arg1 { 11 } else { 10 }) }
    fn visit_none_Err1(move arg0: Self) -> std.Result<u64, Err1> { std.Result<u64, Err1>.Ok(20) }
    fn visit_some_ValDe(move arg0: Self, move arg1: ValDe) -> std.Result<u64, Err1> {
        std.Result<u64, Err1>.Ok(match arg1.v { .Bool { field0: b } => if b { 31 } else { 30 }, .Null => 39 })
    }
    fn visit_unit_Err1(move arg0: Self) -> std.Result<u64, Err1> { std.Result<u64, Err1>.Ok(40) }
}
fn tag(r: std.Result<u64, BaError0>) -> u64 { match r { .Ok(v) => v, .Err(_) => 99 } }
test "deserialize option through witness" {
    let vis = U64Vis { tag: 0 }
    assert tag(try ValDe_deserialize_option(ValDe { v: Val.Null }, vis)) == 20
    let vis2 = U64Vis { tag: 0 }
    assert tag(try ValDe_deserialize_option(ValDe { v: Val.Bool { field0: true } }, vis2)) == 31
    let vis3 = U64Vis { tag: 0 }
    assert tag(try ValDe_deserialize_any(ValDe { v: Val.Null }, vis3)) == 40
    let vis4 = U64Vis { tag: 0 }
    assert tag(try ValDe_deserialize_any(ValDe { v: Val.Bool { field0: false } }, vis4)) == 10
}
'''
            )
            subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_witness_operation_error_conversion(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "fixture.rs"
            source.write_text(CONVERSION)
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(functions["write_header"])
            (port / "conv_test.blood").write_text(
                '''
namespace baport
pub struct FailWriter { calls: u64, fail: bool }
impl BaTrait_std_io_Write for FailWriter {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.calls = arg0.calls + 1
        if arg0.fail { .Err(BaIoError { kind: .BrokenPipe, message: "pipe" }) } else { .Ok(arg1.len()) }
    }
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        arg0.calls = arg0.calls + 1
        if arg0.fail { .Err(BaIoError { kind: .BrokenPipe, message: "pipe" }) } else { .Ok(()) }
    }
}
fn outcome(r: std.Result<u32, BaError0>) -> u64 { match r { .Ok(v) => (v).to_u64(), .Err(e) => 1000 + (e.value.code).to_u64() } }
test "witness operation error conversion" {
    let ok_writer = FailWriter { calls: 0, fail: false }
    assert outcome(try write_header(mut ok_writer, 5)) == 6
    assert ok_writer.calls == 1
    let bad_writer = FailWriter { calls: 0, fail: true }
    assert outcome(try write_header(mut bad_writer, 5)) == 1002
    assert bad_writer.calls == 1
}
'''
            )
            subprocess.run(["blood", "test"], cwd=port, check=True)


if __name__ == "__main__":
    unittest.main()


class ReborrowWitnessTest(unittest.TestCase):
    def test_reborrow_argument_passes_mutable_place(self):
        import subprocess, tempfile, os
        root = tempfile.mkdtemp()
        src = os.path.join(root, "src")
        os.makedirs(src)
        open(os.path.join(root, "Cargo.toml"), "w").write(
            '[package]\nname="recvfix"\nversion="0.1.0"\nedition="2021"\n')
        open(os.path.join(src, "lib.rs"), "w").write(RECV_RUST)
        out = os.path.join(root, "out")
        r = subprocess.run(
            ["python3", "skills/blood-anything/scripts/ba.py", "translate",
             os.path.join(root, "Cargo.toml"), out, "--rustc"],
            cwd=ROOT, capture_output=True)
        data = json.load(open(os.path.join(out, "translation.json")))
        names = {f["name"] for f in data["functions"] if not f.get("todo")}
        self.assertIn("Decoder_R__read_header", names)
        self.assertIn("fill_array", names)
        self.assertIn("fill_slice", names)
        self.assertIn("read_twice", names)
        self.assertIn("read_byte", names)
        self.assertIn("read_owned", names)
        self.assertIn("forward_owned", names)
        self.assertNotIn("read_projected", names)
        self.assertNotIn("capture_reader", names)
        self.assertNotIn("return_reader", names)
        self.assertIn("read_prefix", names)
        self.assertIn("read_suffix", names)
        self.assertNotIn("escape_last", names)
        port = Path(out, "port.blood").read_text()
        self.assertIn("fill_prefix", names)
        self.assertIn("fill_middle", names)
        self.assertIn("fill_header", names)
        self.assertIn("fill_window", names)
        self.assertIn("forward_window", names)
        self.assertIn("indirect_window", names)
        for name in ("fill_custom", "fill_computed", "fill_effect", "nested_effect", "fill_borrowed"):
            self.assertRegex(port, rf"// TODO {name} .*trait operation receiver")
        test = """namespace baport

pub struct Feed { bytes: [u8; 4], pos: u64 }
impl BaTrait_std_io_Read for Feed {
    fn read_exact(mut arg0: Self, mut arg1: [u8]) -> std.Result<(), BaIoError> {
        let n = arg1.len()
        if arg0.pos + n > 4 {
            return std.Result<(), BaIoError>.Err(BaIoError { kind: BaIoErrorKind.UnexpectedEof, message: "short" })
        }
        let i: u64 = 0
        while i < n {
            arg1[i] = arg0.bytes[arg0.pos + i]
            i = i + 1
        }
        arg0.pos = arg0.pos + n
        std.Result<(), BaIoError>.Ok(())
    }
}
test "the owned reader retains its position after virtual dispatch" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 1 }
    let one = try read_owned<Feed>(move f)
    assert match one { .Ok(v) => v.0 == 8 && v.1.pos == 2, _ => false }
    let g = Feed { bytes: [7, 8, 9, 10], pos: 3 }
    let two = try forward_owned<Feed>(move g)
    assert match two { .Ok(v) => v.0 == 10 && v.1.pos == 4, _ => false }
    let h = Feed { bytes: [7, 8, 9, 10], pos: 4 }
    let failure = try forward_owned<Feed>(move h)
    assert match failure { .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof, _ => false }
}
test "virtual reads share one exclusive receiver and propagate the second error" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 0 }
    let buf: [u8; 2] = [0, 0]
    let first = try read_twice<Feed>(mut f, mut buf)
    assert match first { .Ok(_) => true, .Err(_) => false }
    assert f.pos == 4 && buf[0] == 9 && buf[1] == 10
    f.pos = 1
    let second = try read_twice<Feed>(mut f, mut buf)
    assert match second { .Ok(_) => false, .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof }
    assert f.pos == 3 && buf[0] == 8 && buf[1] == 9
}
test "a bounded mutable view leaves the tail intact" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 1 }
    let buf: [u8; 3] = [1, 2, 3]
    assert match (try fill_prefix<Feed>(mut f, mut buf, 0)) { .Ok(_) => true, _ => false }
    assert f.pos == 1 && buf[0] == 1
    assert match (try fill_prefix<Feed>(mut f, mut buf, 2)) { .Ok(_) => true, _ => false }
    assert f.pos == 3 && buf[0] == 8 && buf[1] == 9 && buf[2] == 3
    assert match (try fill_prefix<Feed>(mut f, mut buf, 3)) { .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof, _ => false }
    assert f.pos == 3 && buf[0] == 8 && buf[1] == 9 && buf[2] == 3
    assert match (try fill_middle<Feed>(mut f, mut buf, 2)) { .Ok(_) => true, _ => false }
    assert f.pos == 4 && buf[0] == 8 && buf[1] == 10 && buf[2] == 3
    f.pos = 0
    assert match (try fill_window<Feed>(mut f, mut buf, 3, 0)) { .Ok(_) => true, _ => false }
    assert match (try indirect_window<Feed>(mut f, mut buf, 2)) { .Ok(_) => true, _ => false }
    assert f.pos == 2 && buf[0] == 8 && buf[1] == 7 && buf[2] == 8
    assert match (try fill_window<Feed>(mut f, mut buf, 0, 3)) { .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof, _ => false }
    assert f.pos == 2 && buf[0] == 8 && buf[1] == 7 && buf[2] == 8
}
test "owned header fields bound the exclusive read" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 1 }
    let buf: [u8; 4] = [11, 12, 13, 14]
    let h = Bounds { start: 1, end: 3 }
    assert match (try fill_header<Feed>(mut f, mut buf, h)) { .Ok(_) => true, _ => false }
    assert buf == [11u8, 8u8, 9u8, 14u8] && f.pos == 3
    let short = Bounds { start: 2, end: 4 }
    let result = try fill_header<Feed>(mut f, mut buf, short)
    assert match result { .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof, _ => false }
    assert buf == [11u8, 8u8, 9u8, 14u8] && f.pos == 3
}
test "full slices write into the original array and caller slice" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 0 }
    let a = try fill_array<Feed>(mut f)
    assert match a { .Ok(v) => v == 8, .Err(_) => false }
    let buf: [u8; 2] = [0, 0]
    let b = try fill_slice<Feed>(mut f, mut buf)
    assert match b { .Ok(_) => true, .Err(_) => false }
    assert buf[0] == 9 && buf[1] == 10 && f.pos == 4
    let c = try fill_array<Feed>(mut f)
    assert match c { .Ok(_) => false, .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof }
}
test "split endpoints share the caller buffer and respect read errors" {
    let f = Feed { bytes: [7, 8, 9, 10], pos: 0 }
    let empty: Vec<u8> = []
    assert match (try read_prefix<Feed>(mut f, mut empty[..])) { .Ok(_) => true, _ => false }
    assert f.pos == 0
    let buf: [u8; 3] = [11, 12, 13]
    assert match (try read_prefix<Feed>(mut f, mut buf)) { .Ok(_) => true, _ => false }
    assert buf[0] == 7 && buf[1] == 8 && buf[2] == 0 && f.pos == 2
    assert match (try read_suffix<Feed>(mut f, mut buf)) { .Ok(_) => true, _ => false }
    assert buf[0] == 0 && buf[1] == 9 && buf[2] == 10 && f.pos == 4
    let result = try read_prefix<Feed>(mut f, mut buf)
    assert match result { .Ok(_) => false, .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof }
    assert buf[2] == 10 && f.pos == 4
}
test "reborrow read_exact fills place and short read fails" {
    let d = Decoder { reader: Feed { bytes: [7, 8, 9, 10], pos: 0 } }
    let rv = (try Decoder_R__read_header<Feed>(mut d))
    assert match rv { .Ok(v) => v.to_u64() == 7, .Err(_) => false }
    let d2 = Decoder { reader: Feed { bytes: [1, 2, 3, 4], pos: 3 } }
    let r = match (try Decoder_R__read_header<Feed>(mut d2)) { .Ok(_) => false, .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof }
    assert r == true
}
"""
        blood_test = os.path.join(out, "port_test.blood")
        open(blood_test, "w").write(test)
        pkg = os.path.join(out, "package.blood")
        if not os.path.exists(pkg):
            open(pkg, "w").write("package\n")
        r = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", os.path.join(root, "db")],
            cwd=out, capture_output=True,
        )
        output = r.stdout + r.stderr
        self.assertIn(b"listed=0 picked=7 executed=7 passed=7 failed=0 skipped=0 refused=0", output, output[-1000:])


RECV_RUST = '''use std::io::{self, Read};
pub fn read_byte(r: &mut dyn Read) -> io::Result<u8> {
    let mut buf = [0u8; 1];
    r.read_exact(&mut buf)?;
    Ok(buf[0])
}
pub fn read_owned<R: Read>(mut r: R) -> io::Result<(u8, R)> {
    let byte = read_byte(&mut r)?;
    Ok((byte, r))
}
pub fn forward_owned<R: Read>(r: R) -> io::Result<(u8, R)> {
    read_owned(r)
}
pub fn read_projected<R: Read>(d: &mut Decoder<R>) -> io::Result<u8> {
    read_byte(&mut d.reader)
}
pub fn read_twice(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<()> {
    r.read_exact(buf)?;
    r.read_exact(buf)
}
pub fn capture_reader(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<()> {
    let mut read = || r.read_exact(buf);
    read()
}
pub fn return_reader<'a>(r: &'a mut dyn Read, buf: &mut [u8]) -> io::Result<&'a mut dyn Read> {
    r.read_exact(buf)?;
    Ok(r)
}
pub fn read_prefix<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<()> {
    let Some((last, head)) = buf.split_last_mut() else { return Ok(()) };
    r.read_exact(head)?;
    *last = 0;
    Ok(())
}
pub fn read_suffix<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<()> {
    let Some((first, tail)) = buf.split_first_mut() else { return Ok(()) };
    r.read_exact(tail)?;
    *first = 0;
    Ok(())
}
pub fn escape_last(buf: &mut [u8]) -> Option<&mut u8> {
    let Some((last, _head)) = buf.split_last_mut() else { return None };
    Some(last)
}
pub fn fill_array<R: Read>(r: &mut R) -> io::Result<u8> {
    let mut buf = [0u8; 2];
    r.read_exact(&mut buf[..])?;
    Ok(buf[1])
}
pub fn fill_slice<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<()> {
    r.read_exact(&mut buf[..])
}
pub fn fill_custom<R: Read, B>(r: &mut R, buf: &mut B) -> io::Result<()>
where B: std::ops::IndexMut<std::ops::RangeFull, Output = [u8]> {
    r.read_exact(&mut buf[..])
}
pub fn fill_prefix<R: Read>(r: &mut R, buf: &mut [u8], n: usize) -> io::Result<()> {
    r.read_exact(&mut buf[..n])
}
pub fn fill_middle<R: Read>(r: &mut R, buf: &mut [u8], n: u8) -> io::Result<()> {
    r.read_exact(&mut buf[1..n as usize])
}
#[derive(Clone, Copy)]
pub struct Bounds { pub start: u8, pub end: u8 }
pub fn fill_header<R: Read>(r: &mut R, buf: &mut [u8], h: Bounds) -> io::Result<()> {
    r.read_exact(&mut buf[h.start as usize..h.end as usize])
}
pub fn fill_borrowed<R: Read>(r: &mut R, buf: &mut [u8], h: &Bounds) -> io::Result<()> {
    r.read_exact(&mut buf[..h.end as usize])
}
pub fn fill_window<R: Read>(r: &mut R, buf: &mut [u8], offset: usize, n: usize) -> io::Result<()> {
    r.read_exact(&mut buf[offset..][..n])
}
pub fn forward_window<R: Read>(r: &mut R, buf: &mut [u8], n: usize) -> io::Result<()> {
    fill_window(r, buf, 1, n)
}
pub fn indirect_window<R: Read>(r: &mut R, buf: &mut [u8], n: usize) -> io::Result<()> {
    forward_window(r, buf, n)
}
pub fn nested_effect<R: Read>(r: &mut R, buf: &mut [u8], n: &mut usize) -> io::Result<()> {
    r.read_exact(&mut buf[{ *n += 1; *n }..][..1])
}
pub fn fill_effect<R: Read>(r: &mut R, buf: &mut [u8], n: &mut u8) -> io::Result<()> {
    r.read_exact(&mut buf[0..{ *n += 1; *n } as usize])
}
pub fn fill_computed<R: Read>(r: &mut R, buf: &mut [u8], n: usize) -> io::Result<()> {
    r.read_exact(&mut buf[..n + 1])
}
pub struct Decoder<R: Read> { reader: R }
impl<R: Read> Decoder<R> {
    pub fn read_header(&mut self) -> io::Result<u32> {
        let mut buffer = [0u8; 4];
        self.reader.read_exact(&mut buffer)?;
        Ok(buffer[0] as u32)
    }
}
'''
