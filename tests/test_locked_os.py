"""Static lock operations preserve guard order, raw OS bytes and optional masks."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_custom_partial_eq_chain import CLI, TOOLCHAIN, installed

LIB = r"""
use std::{sync::{RwLock, Arc}, ffi::{OsString,OsStr}, collections::HashMap};
type Node = (&'static [u8], &'static [u8], OsString);
static REG: RwLock<Vec<Node>> = RwLock::new(Vec::new());
static ACTIVE: RwLock<Option<HashMap<OsString, Arc<dyn Fn() + Send + Sync>>>> = RwLock::new(None);
pub fn insert(mut key: OsString, bytes: &'static [u8], flags: Option<&'static [u8]>) {
    key.make_ascii_lowercase();
    REG.write().unwrap().push((bytes, flags.unwrap_or(&[]), key));
}
pub fn exists(value: &OsStr) -> bool {
    let lowercase = value.to_ascii_lowercase();
    ACTIVE.read().unwrap().as_ref().map(|m| m.contains_key(&lowercase)).unwrap_or(false)
}
pub fn owned(mut key: OsString) -> OsString {
    key.make_ascii_lowercase();
    key
}
pub fn borrowed(key: &OsStr) -> OsString { key.to_ascii_lowercase() }
pub fn default_true(value: &OsStr) -> bool {
    let lowercase = value.to_ascii_lowercase();
    ACTIVE.read().unwrap().as_ref().map(|m| m.contains_key(&lowercase)).unwrap_or(true)
}
"""

NEGATIVE = r"""
static CUSTOM: RwLock<Option<HashMap<OsString, u8,
    std::hash::BuildHasherDefault<std::hash::DefaultHasher>>>> = RwLock::new(None);
pub fn other_hasher(value: &OsStr) -> bool {
    let lowercase = value.to_ascii_lowercase();
    CUSTOM.read().unwrap().as_ref().map(|m| m.contains_key(&lowercase)).unwrap_or(false)
}
pub fn altered(value: &OsStr) -> bool {
    let lowercase = value.to_ascii_lowercase();
    ACTIVE.read().unwrap().as_ref().map(|m| !m.contains_key(&lowercase)).unwrap_or(false)
}
pub fn eager(value: &OsStr, seen: &mut bool) -> bool {
    let lowercase = value.to_ascii_lowercase();
    ACTIVE.read().unwrap().as_ref().map(|m| m.contains_key(&lowercase))
        .unwrap_or({ *seen = true; true })
}
pub fn callback(value: &OsStr, seen: &mut bool) -> bool {
    let lowercase = value.to_ascii_lowercase();
    ACTIVE.read().unwrap().as_ref().map(|m| { *seen = true; m.contains_key(&lowercase) }).unwrap_or(false)
}
pub fn nested(value: &OsStr, seen: &mut bool) -> (bool, bool) {
    let lowercase = value.to_ascii_lowercase();
    (ACTIVE.read().unwrap().as_ref().map(|m| m.contains_key(&lowercase)).unwrap_or(false),
        { *seen = true; true })
}
pub fn extra_effect(key: OsString, bytes: &'static [u8], flags: Option<&'static [u8]>, seen: &mut bool) {
    REG.write().unwrap().push((bytes, flags.unwrap_or({ *seen = true; &[] }), key));
}
pub fn nonempty(key: OsString, bytes: &'static [u8], flags: Option<&'static [u8]>) {
    REG.write().unwrap().push((bytes, flags.unwrap_or(&[42]), key));
}
pub struct Proxy(OsString);
impl std::ops::Deref for Proxy {
    type Target = OsStr;
    fn deref(&self) -> &OsStr { panic!() }
}
pub fn indirect(value: &Proxy) -> OsString { value.to_ascii_lowercase() }
"""

ROW_CASES = (
    (b"HeLLo", b"prefix", None), (b"\x00\xffA", b"\x01\x02", b"\xf0"),
    (b"HeLLo", b"p", b""), ("ÄÖZ".encode(), b"", b"\x00\xff"),
)
PROBES = (b"A", b"ab", b"AB", b"aB\x00", b"aB\xff", b"\xff", b"", "ÄÖZ".encode())
KEYS = (b"ax", b"ab", b"ab\xff", b"", "ÄÖz".encode())

ORACLE = r"""
use std::os::unix::ffi::{OsStrExt, OsStringExt};
fn probe(value: &[u8]) {
    let key = OsStr::from_bytes(value);
    println!("[{},{},{:?},{:?}]", exists(key), default_true(key),
        owned(key.into()).as_bytes(), borrowed(key).as_bytes());
}
"""

READ = r"""
service ReadCount { fn reads() -> u64; }
layer KeySource: SERVICE, ReadCount {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn read() -> Option<(u64, Option<Vec<Ext_std__ffi__OsString>>)> {
        let ticket = state.fetch_add(1, std.sync.Ordering.Relaxed)
        assert ticket % 2 == 0
        let keys: Option<Vec<Ext_std__ffi__OsString>> = if ticket < BOUND {
            .None
        } else if ticket < SECOND {
            .Some(Vec<Ext_std__ffi__OsString>.new())
        } else {
            .Some([KEYS])
        }
        .Some((ticket, move keys))
    }
    fn release(ticket: u64) {
        assert state.fetch_add(1, std.sync.Ordering.Relaxed) == ticket + 1
    }
    fn reads() -> u64 { state.load(std.sync.Ordering.Relaxed) }
}
"""

WRITE = r"""
service WriteCount { fn writes() -> u64; }
layer RowSink: SERVICE, WriteCount {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn write() -> Option<u64> {
        let ticket = state.fetch_add(1, std.sync.Ordering.Relaxed)
        assert ticket % 3 == 0
        .Some(ticket)
    }
    fn push(ticket: u64, move row: (Vec<u8>, Vec<u8>, Ext_std__ffi__OsString)) {
        assert state.fetch_add(1, std.sync.Ordering.Relaxed) == ticket + 1
        match ticket { ARMS, _ => { assert false } }
    }
    fn release(ticket: u64) {
        assert state.fetch_add(1, std.sync.Ordering.Relaxed) == ticket + 2
    }
    fn writes() -> u64 { state.load(std.sync.Ordering.Relaxed) }
}
"""


def vector(data):
    return "[" + ", ".join(f"{n}u8" for n in data) + "]"


def check(path, data):
    if not data:
        return f"assert {path}.len() == 0"
    return f"assert {path} == {vector(data)}"


@unittest.skipUnless(installed() and os.name == "posix", "requires Unix, Blood and pinned rustc")
class LockedOs(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, code):
        source = self.root / "source.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["rust"]: f for f in report["functions"]}

    def oracle(self):
        calls = ["fn main() {"]
        for name, prefix, flags in ROW_CASES:
            mask = "None" if flags is None else f"Some(&{list(flags)})"
            calls.append(f"insert(OsString::from_vec(vec!{list(name)}), &{list(prefix)}, {mask});")
        calls.append(r"""
    for (a, b, name) in REG.read().unwrap().iter() {
        println!("[{:?},{:?},{:?}]", a, b, name.as_bytes());
    }
""")
        probes = "".join(f"probe(&{list(data)});" for data in PROBES)
        calls += [probes, "*ACTIVE.write().unwrap() = Some(HashMap::new());", probes]
        for name in KEYS:
            calls.append(f"ACTIVE.write().unwrap().as_mut().unwrap().insert(OsString::from_vec(vec!{list(name)}), Arc::new(|| {{}}));")
        calls += [probes, "}"]
        oracle, binary = self.root / "oracle.rs", self.root / "oracle"
        oracle.write_text(LIB + ORACLE + "\n".join(calls))
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", binary], check=True)
        return [json.loads(row) for row in subprocess.check_output([binary], text=True).splitlines()]

    def test_bytes_and_locks(self):
        report = self.translate(LIB)
        for f in report.values():
            self.assertIsNone(f["todo"], f)
        read, = report["exists"]["needs"]
        write, = report["insert"]["needs"]
        self.assertEqual(report["default_true"]["needs"], [read])
        self.assertNotEqual(read, write)
        expected = self.oracle()
        keys = ", ".join(f"Ext_std__ffi__OsString {{ encoded: {vector(k)} }}" for k in KEYS)
        steps = ["namespace baport", READ.replace("SERVICE", read).replace("KEYS", keys)
                 .replace("BOUND", str(4 * len(PROBES))).replace("SECOND", str(8 * len(PROBES)))]
        arms = []
        calls = []
        for i, ((key, prefix, flags), (a, b, name)) in enumerate(zip(ROW_CASES, expected[:len(ROW_CASES)], strict=True)):
            arms.append(f"{i * 3} => {{ {check('row.0', a)}\n{check('row.1', b)}\n{check('row.2.encoded', name)} }}")
            calls.append(f"let bytes{i}: Vec<u8> = {vector(prefix)}")
            mask = ".None"
            if flags is not None:
                calls.append(f"let bits{i}: Vec<u8> = {vector(flags)}")
                mask = f".Some(bits{i}[..])"
            calls.append(f"insert(Ext_std__ffi__OsString {{ encoded: {vector(key)} }}, bytes{i}[..], {mask})")
        steps += [WRITE.replace("SERVICE", write).replace("ARMS", ", ".join(arms)),
                  'test "row order" { provide { RowSink } {', *calls,
                  f"assert WriteCount.writes() == {3 * len(ROW_CASES)}", "} }",
                  'test "key snapshots" { provide { KeySource } {']
        for i, (data, (present, default, owned, borrowed)) in enumerate(zip(PROBES * 3, expected[len(ROW_CASES):], strict=True)):
            steps += [
                f"let key{i} = Ext_std__ffi__OsStr {{ encoded: {vector(data)} }}",
                f"assert exists(key{i}) == {str(present).lower()}",
                f"assert default_true(key{i}) == {str(default).lower()}",
                check(f"borrowed(key{i}).encoded", borrowed),
                check(f"owned(Ext_std__ffi__OsString {{ encoded: {vector(data)} }}).encoded", owned),
                check(f"key{i}.encoded", data),
            ]
        steps += [f"assert ReadCount.reads() == {12 * len(PROBES)}", "} }"]
        (self.port / "locked_test.blood").write_text("\n".join(steps))
        run = subprocess.run(["blood", "--db", self.root / "db", "test", "--engine", "native"],
                             cwd=self.port, text=True, capture_output=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("executed=2 passed=2 failed=0", run.stdout + run.stderr)

    def test_refused_shapes(self):
        report = self.translate(LIB + NEGATIVE)
        for name in ("extra_effect", "nonempty", "callback", "altered", "eager", "nested", "other_hasher", "indirect"):
            self.assertTrue(report[name]["todo"], report[name])
        subprocess.run(["blood", "--db", self.root / "db", "check", "--all-errors"],
                       cwd=self.port, check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    unittest.main()
