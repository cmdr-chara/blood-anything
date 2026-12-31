"""Bounded cursor copies and ordered lookups under a shared static lock."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_custom_partial_eq_chain import CLI, TOOLCHAIN, installed

LIB = r"""
use std::{io::{self, Read, BufRead, Seek, Cursor}, ffi::OsString, sync::RwLock};
type Row = (&'static [u8], &'static [u8], OsString);
static TABLE: RwLock<Vec<Row>> = RwLock::new(Vec::new());
pub fn lookup(bytes: &[u8]) -> Option<OsString> {
    let list = TABLE.read().unwrap();
    for &(prefix, flags, ref out) in &*list {
        if flags.is_empty() {
            if bytes.starts_with(prefix) { return Some(out.clone()); }
        } else if bytes.len() >= prefix.len() &&
            bytes.iter().zip(prefix.iter()).zip(flags.iter().chain(std::iter::repeat(&0xff)))
                .all(|((&x,&y),&m)| x & m == y) {
            return Some(out.clone());
        }
    }
    None
}
#[derive(Clone)]
pub enum Kind { BuiltIn(u32), External(OsString) }
pub struct State<R> { pub inner: R, pub kind: Option<Kind> }
impl<R: BufRead + Seek> State<R> {
    pub fn classify(mut self) -> io::Result<Self> {
        let kind = self.peek()?;
        self.kind = kind.or(self.kind);
        Ok(self)
    }
    pub fn peek(&mut self) -> io::Result<Option<Kind>> {
        let mut bytes = [0;16];
        let n = io::copy(&mut self.inner.by_ref().take(16), &mut Cursor::new(&mut bytes[..]))?;
        self.inner.seek_relative(-(n as i64))?;
        let bytes = &bytes[..n as usize];
        if let Some(ext) = lookup(bytes) {
            return Ok(Some(Kind::External(ext)));
        }
        if bytes.starts_with(b"OK") { return Ok(Some(Kind::BuiltIn(7))); }
        Ok(None)
    }
}
"""

SETUP = r"""
    TABLE.write().unwrap().extend([
        (b"A" as &[u8], b"" as &[u8], OsString::from("X")),
        (b"OK!", &[223, 223], OsString::from("Y")),
        (b"A", b"", OsString::from("Z")),
    ]);
"""

ORACLE = r"""
use std::io::{ErrorKind, SeekFrom};
struct Tape { data: Vec<u8>, at: usize, calls: u64, trace: u64, fail: u8, seeks: u64 }
impl Read for Tape {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        self.trace = self.trace * 31 + out.len() as u64 + out[0] as u64;
        if self.calls == 1 {
            out[0] = 77;
            return Err(ErrorKind::Interrupted.into());
        }
        if self.fail == 1 && self.calls == 3 {
            return Err(ErrorKind::InvalidData.into());
        }
        let n = 3.min(out.len()).min(self.data.len() - self.at);
        out[..n].copy_from_slice(&self.data[self.at..self.at+n]);
        self.at += n;
        Ok(n)
    }
}
impl BufRead for Tape {
    fn fill_buf(&mut self) -> io::Result<&[u8]> { panic!() }
    fn consume(&mut self, _: usize) { panic!() }
}
impl Seek for Tape {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> { panic!() }
    fn seek_relative(&mut self, offset: i64) -> io::Result<()> {
        self.seeks += 1;
        assert_eq!(offset, -(self.at as i64));
        if self.fail == 2 { return Err(ErrorKind::InvalidInput.into()); }
        self.at = 0;
        Ok(())
    }
}
fn run(data: Vec<u8>, fail: u8) {
    let source = || State {
        inner: Tape { data: data.clone(), at: 0, calls: 0, trace: 0, fail, seeks: 0 },
        kind: Some(Kind::BuiltIn(12)),
    };
    let mut before = source();
    let mut code = 0;
    if let Err(e) = before.peek() {
        code = match e.kind() {
            ErrorKind::InvalidData => 1,
            ErrorKind::InvalidInput => 2,
            _ => unreachable!(),
        };
    }
    let kind = match source().classify() {
        Ok(s) => match s.kind.unwrap() {
            Kind::External(ext) => ext.as_encoded_bytes()[0] as u32,
            Kind::BuiltIn(n) => n,
        },
        Err(_) => 0,
    };
    let t = before.inner;
    println!("{code} {kind} {} {} {} {}", t.at, t.calls, t.trace, t.seeks);
}
"""

BLOOD = r"""
namespace baport
struct Tape { data: Vec<u8>, at: u64, calls: u64, trace: u64, fault: u8, seeks: u64 }
impl BaTrait_std_io_Read for Tape {
    fn read(mut t: Self, mut out: [u8]) -> std.Result<u64, BaIoError> {
        t.calls += 1
        t.trace = t.trace * 31 + out.len() + out[0].to_u64()
        if t.calls == 1 {
            out[0] = 77
            return .Err(BaIoError { kind: .Interrupted, message: "retry" })
        }
        if t.fault == 1 && t.calls == 3 {
            return .Err(BaIoError { kind: .InvalidData, message: "read" })
        }
        let n = 0u64
        while n < 3 && n < out.len() && t.at < t.data.len() {
            out[n] = t.data[t.at]
            n += 1
            t.at += 1
        }
        .Ok(n)
    }
}
impl BaTrait_std_io_Seek for Tape {
    fn seek_relative(mut t: Self, move offset: i64) -> std.Result<(), BaIoError> {
        t.seeks += 1
        assert offset == -t.at.to_i64()
        if t.fault == 2 { return .Err(BaIoError { kind: .InvalidInput, message: "seek" }) }
        t.at = 0
        .Ok(())
    }
}
"""

TABLE = r"""
service Counts { fn count() -> u64; }
layer Table: LOCK, Counts {
    let count_: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn read() -> Option<(u64, Vec<(Vec<u8>, Vec<u8>, Ext_std__ffi__OsString)>)> {
        let ticket = count_.fetch_add(1, std.sync.Ordering.Relaxed)
        assert ticket % 2 == 0
        let rows: Vec<(Vec<u8>, Vec<u8>, Ext_std__ffi__OsString)> = [
            ([65u8], [], Ext_std__ffi__OsString { encoded: [88u8] }),
            ([79u8, 75u8, 33u8], [223u8, 223u8], Ext_std__ffi__OsString { encoded: [89u8] }),
            ([65u8], [], Ext_std__ffi__OsString { encoded: [90u8] })
        ]
        .Some((ticket, move rows))
    }
    fn release(ticket: u64) {
        assert count_.fetch_add(1, std.sync.Ordering.Relaxed) == ticket + 1
    }
    fn count() -> u64 { count_.load(std.sync.Ordering.Relaxed) }
}
"""

CASES = (
    (b"", 0), (b"A", 0), (b"ok!", 0), (b"OK!", 0), (b"OK?", 0),
    (b"unknown", 0), (b"OK!0123456789abcdef", 0), (b"OK!x", 1), (b"A", 2),
)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BoundedCopy(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, code):
        source = self.root / "input.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["rust"]: f for f in report["functions"]}

    def run_blood(self, tests, count):
        (self.port / "reader_test.blood").write_text("".join(tests))
        run = subprocess.run(["blood", "--db", self.root / "db", "test", "--engine", "native"],
                             cwd=self.port, text=True, capture_output=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0", run.stdout + run.stderr)

    def test_locked_table(self):
        source = LIB[:LIB.index("#[derive(Clone)]")]
        functions = self.translate(source)
        self.assertIsNone(functions["lookup"]["todo"])
        service, = functions["lookup"]["needs"]
        samples = [data for data, fault in CASES if not fault]
        oracle = self.root / "oracle.rs"
        binary = self.root / "oracle"
        calls = "".join(
            f'println!("{{}}", lookup(&{list(data)}).map_or(0, |name| name.as_encoded_bytes()[0]));'
            for data in samples
        )
        oracle.write_text(source + "fn main() {" + SETUP + calls + "}")
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", binary], check=True)
        expected = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(set(expected), {"0", "88", "89"})
        tests = ["namespace baport\n", TABLE.replace("LOCK", service)]
        for idx, (data, value) in enumerate(zip(samples, expected, strict=True)):
            tests.append(f"""
test "lookup {idx}" {{
    provide {{ Table }} {{
        let input: Vec<u8> = {list(data)}
        let code = match lookup(input[..]) {{ .Some(name) => name.encoded[0], .None => 0u8 }}
        assert code == {value}
        assert Counts.count() == 2
    }}
}}
""")
        self.run_blood(tests, len(samples))

    def test_short_reads_and_early_returns(self):
        functions = self.translate(LIB)
        for f in functions.values():
            self.assertIsNone(f["todo"], f)
        service, = functions["lookup"]["needs"]
        peek = functions["State::<R>::peek"]
        classify = functions["State::<R>::classify"]
        self.assertIn("lookup", peek["calls"])
        self.assertIn(peek["name"], classify["calls"])
        self.assertEqual(peek["mut_params"], [0])
        self.assertEqual(classify["needs"], [service])
        oracle = self.root / "oracle.rs"
        binary = self.root / "oracle"
        calls = "".join(f"run(vec!{list(data)}, {fault});" for data, fault in CASES)
        oracle.write_text(LIB + ORACLE + """
fn main() {
""" + SETUP + calls + "}")
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", binary], check=True)
        expected = subprocess.check_output([binary], text=True).splitlines()
        tests = [BLOOD, TABLE.replace("LOCK", service)]
        for idx, ((data, fault), row) in enumerate(zip(CASES, expected, strict=True)):
            code, kind, at, reads, trace, seeks = row.split()
            tests.append(f"""
test "bounded copy {idx}" {{
    provide {{ Table }} {{
        let input: Vec<u8> = {list(data)}
        let tape = Tape {{ data: move input, at: 0, calls: 0, trace: 0, fault: {fault}, seeks: 0 }}
        let state = State<Tape> {{ inner: move tape, kind: .Some(Kind.BuiltIn {{ field0: 12 }}) }}
        let before = state.clone()
        let code: u64 = match (try {peek['name']}<Tape>(mut before)) {{
            .Ok(_) => 0,
            .Err(e) => match e.value.kind {{ .InvalidData => 1, .InvalidInput => 2, _ => {{ assert false }} }}
        }}
        assert code == {code}
        assert before.inner.at == {at}
        assert before.inner.calls == {reads}
        assert before.inner.trace == {trace}
        assert before.inner.seeks == {seeks}
        let kind: u32 = match (try {classify['name']}<Tape>(move state)) {{
            .Ok(s) => match s.kind {{
                .Some(.External {{ field0: value }}) => value.encoded[0].to_u32(),
                .Some(.BuiltIn {{ field0: n }}) => n,
                .None => {{ assert false }}
            }},
            .Err(_) => 0
        }}
        assert kind == {kind}
        assert Counts.count() == {0 if fault else 4}
    }}
}}
""")
        self.run_blood(tests, len(CASES))

    def test_excess_limit_shadow_calls_and_escaping_guard(self):
        negatives = r"""
pub fn too_long<R: Read>(mut reader: R) -> io::Result<u64> {
    let mut dst = [0; 8];
    io::copy(&mut reader.by_ref().take(9), &mut Cursor::new(&mut dst[..]))
}
pub struct View([u8; 8]);
impl std::ops::Deref for View {
    type Target = [u8; 8];
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for View {
    fn deref_mut(&mut self) -> &mut Self::Target { panic!() }
}
pub fn computed_dst<R: Read>(mut reader: R, mut dst: View) -> io::Result<u64> {
    io::copy(&mut reader.by_ref().take(8), &mut Cursor::new(&mut dst[..]))
}
pub fn released() -> Option<OsString> {
    let list = TABLE.read().unwrap();
    for &(_prefix, _mask, ref item) in &*list { return Some(item.clone()); }
    { drop(list); None }
}
pub fn second_read() -> Option<OsString> {
    let list = TABLE.read().unwrap();
    for &(prefix, _mask, ref item) in &*list {
        if prefix.len() == list.len() { return Some(item.clone()); }
    }
    None
}
"""
        report = self.translate(LIB + negatives)
        self.assertIsNone(report["lookup"]["todo"])
        for name in ("too_long", "computed_dst", "released", "second_read"):
            self.assertTrue(report[name]["todo"], name)

    def test_overridden_by_ref(self):
        report = self.translate(LIB + r"""
struct Custom { seen: bool }
impl Read for Custom {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> { Ok(0) }
    fn by_ref(&mut self) -> &mut Self { self.seen = true; self }
}
""")
        self.assertTrue(report["State::<R>::peek"]["todo"])
        self.assertTrue(report["State::<R>::classify"]["todo"])


if __name__ == "__main__":
    unittest.main()
