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
        port = Path(out, "port.blood").read_text()
        for name in ("fill_custom", "fill_prefix"):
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
            ["blood", "test", "--db", os.path.join(root, "db")],
            cwd=out, capture_output=True,
        )
        output = r.stdout + r.stderr
        self.assertIn(b"passed=2", output, output[-400:])
        self.assertIn(b"failed=0", output, output[-400:])
        self.assertIn(b"refused=0", output, output[-400:])


RECV_RUST = '''use std::io::{self, Read};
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
pub struct Decoder<R: Read> { reader: R }
impl<R: Read> Decoder<R> {
    pub fn read_header(&mut self) -> io::Result<u32> {
        let mut buffer = [0u8; 4];
        self.reader.read_exact(&mut buffer)?;
        Ok(buffer[0] as u32)
    }
}
'''
