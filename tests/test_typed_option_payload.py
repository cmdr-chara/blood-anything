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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedOptionPayload(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_shared_unwrap(self):
        source = self.root / "unwrap.rs"
        source.write_text("""
struct Event { code: u32, label: String }

fn selected<T: Copy>(item: Option<&T>) -> T {
    *item.unwrap()
}

pub fn lookup(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("café") };
    let option = Some(&row);
    let a = option.unwrap();
    let b = option.expect("present");
    let c = Option::unwrap(option);
    a.code + b.code + c.label.len() as u32 + row.label.len() as u32
}

pub fn mixed(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some((70000, &row));
    let first = item.unwrap();
    first.0 + first.1.code + item.unwrap().1.label.len() as u32 + row.code
}

pub fn nested(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some(Some(&row));
    item.unwrap().unwrap().code + item.unwrap().is_some() as u32 + row.code
}

pub fn text(n: u32) -> u32 {
    let s = if n & 1 == 0 { "café" } else { "abc" };
    let option = Some(s);
    let x = option.unwrap();
    let y = Option::unwrap(option);
    (x.len() + y.len() + s.len()) as u32
}

pub fn effect(n: u32) -> u32 {
    let mut count = 0;
    let row = Event { code: n & 31, label: String::from("abc") };
    let x = ({ count += 1; Some(&row) }).unwrap();
    count * 100000 + x.code + selected(Some(&row.code))
}

pub fn owned(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("xyz") };
    let item = Some((String::from("ok"), &row));
    let pair = item.unwrap();
    pair.0.len() as u32 + pair.1.code + row.label.len() as u32
}

pub fn projected(n: u32) -> u32 {
    let x = Some(Event { code: n & 63, label: String::from("café") });
    let y = x.as_ref().unwrap();
    let z = x.as_ref().expect("present");
    y.code + z.label.len() as u32 + x.unwrap().code
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["lookup", "mixed", "nested", "text", "effect", "owned", "projected"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic shared unwrap" {
    let item: Option<u16> = .Some(900u16)
    assert selected(item) == 900
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_unsafe_unwrap(self):
        source = self.root / "invalid.rs"
        source.write_text("""
use std::cell::{Cell, RefCell};

fn cell(o: Option<&Cell<u32>>) -> u32 { o.unwrap().get() }
fn mutable(o: Option<&mut u32>) { *o.expect("present") = 1; }
fn nested(o: Option<Option<&mut u32>>) -> bool { o.unwrap().is_some() }
fn interior(o: Option<(u32, &RefCell<u32>)>) -> u32 { o.unwrap().0 }
fn slice(o: Option<(u32, &[u8])>) -> u32 { Option::unwrap(o).0 }
fn identity(o: Option<&u32>, p: &u32) -> bool { std::ptr::eq(o.unwrap(), p) }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["cell", "mutable", "nested", "interior", "slice"]:
            self.assertEqual(items[name]["todo"], "non-Copy or borrowed Option payload", name)
        self.assertIsNotNone(items["identity"]["todo"])

    def test_io_errors(self):
        source = self.root / "io.rs"
        source.write_text("""
use std::io;
enum Failure { Io(io::Error), Missing(String), Invalid(&'static str) }
fn eof() -> io::Error { io::Error::new(io::ErrorKind::UnexpectedEof, "end") }
fn checked(n: u32) -> Result<u32, Failure> {
    let source = if n & 1 == 0 { Some(n & 31) } else { None };
    source.ok_or_else(|| Failure::Missing(String::from("missing")))
}
fn data(n: u32) -> io::Result<u32> {
    let bytes = [11u8, 23u8];
    let value = *bytes.get((n & 3) as usize).ok_or_else(eof)?;
    Ok(value as u32)
}
pub fn eager(n: u32) -> u32 {
    let mut log = 1u32;
    let option = if n & 1 == 0 { Some(n & 31) } else { None };
    let result = ({ log += 1; option }).ok_or({ log *= 3; Failure::Invalid("bad") });
    let value = match result { Ok(v) => v, Err(e) => match e { Failure::Invalid(m) => m.len() as u32, _ => 99 } };
    log * 100 + value
}
pub fn lazy(n: u32) -> u32 {
    let mut log = 1u32;
    let option = if n & 1 == 0 { Some(17) } else { None };
    let result = ({ log += 1; option }).ok_or_else(|| {
        log *= 3;
        Failure::Missing(String::from("four"))
    });
    let value = match result { Ok(v) => v, Err(e) => match e { Failure::Missing(m) => m.len() as u32, _ => 99 } };
    log * 100 + value
}
pub fn wrapped(n: u32) -> u32 {
    match checked(n) { Ok(v) => v, Err(e) => match e { Failure::Missing(s) => s.len() as u32, _ => 99 } }
}
pub fn bytes(n: u32) -> u32 {
    match data(n) { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::UnexpectedEof { 70 } else { 80 } }
}
pub fn kind(n: u32) -> u32 {
    let o = if n & 1 == 0 { Some(2) } else { None };
    let r = o.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad"));
    match r { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::InvalidData { 70 } else { 80 } }
}
pub fn eager_kind(n: u32) -> u32 {
    let o = if n & 1 == 0 { Some(72) } else { None };
    match o.ok_or(io::Error::other("bad")) { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::Other { 70 } else { 80 } }
}
fn required<T: Copy>(item: Option<T>) -> io::Result<T> {
    item.ok_or_else(eof)
}
pub fn generic(n: u32) -> u32 {
    let option = if n & 1 == 0 { Some(n & 15) } else { None };
    match required(option) { Ok(v) => v, Err(_) => 70000 }
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["eager", "lazy", "wrapped", "bytes", "kind", "eager_kind", "generic"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        for path in port.glob("*.blood"):
            if path.is_file():
                self.assertNotIn("assert false", path.read_text())
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic ok_or_else" {
    let good: Option<u16> = .Some(900u16)
    let bad: Option<u16> = .None
    assert required(good)? == 900
    let missing = match (try required(bad)) {
        .Ok(_) => false,
        .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof
    }
    assert missing
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_opaque_errors_and_mutable_payloads(self):
        source = self.root / "invalid_io.rs"
        source.write_text("""
use std::io;
enum Failure { Io(io::Error), Invalid(&'static str) }
fn eager_input(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or(e) }
fn eager_enum(o: Option<u32>, e: io::Error) -> Result<u32, Failure> { o.ok_or(Failure::Io(e)) }
fn eager_unknown(o: Option<u32>, e: Failure) -> Result<u32, Failure> { o.ok_or(e) }
fn moved(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or_else(move || e) }
fn borrowed(o: Option<&mut u32>) -> io::Result<&mut u32> { o.ok_or_else(|| io::Error::other("bad")) }
fn custom(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or(io::Error::other(e)) }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["eager_input", "eager_enum", "eager_unknown", "moved", "borrowed"]:
            self.assertEqual(items[name]["todo"], "non-cloneable or borrowed ok_or", name)
        self.assertEqual(items["custom"]["todo"], "non-text io error payload")

    def test_take_slot(self):
        source = self.root / "slot.rs"
        source.write_text("""
struct Arena { slots: Vec<Option<Event>>, free: Vec<usize> }
struct Event { number: u32, name: String }
impl Arena {
    fn remove(&mut self, id: usize) -> Option<Event> {
        let c = self.slots.get_mut(id).and_then(|s| s.take());
        if c.is_some() { self.free.push(id); }
        c
    }
}
pub fn remove(n: u32) -> u32 {
    let mut a = Arena { slots: Vec::new(), free: Vec::new() };
    a.slots.push(Some(Event { number: n & 31, name: String::from("café") }));
    a.slots.push(None);
    let i = (n & 3) as usize;
    let v = match a.remove(i) { Some(x) => x.number + x.name.len() as u32, None => 99 };
    let twice = a.remove(i).is_some();
    v + 100 * a.free.len() as u32 + 1000 * a.slots[0].is_some() as u32 + 10000 * twice as u32
}
pub fn indexed(n: u32) -> u32 {
    let mut a = [Some(75000u32), None, Some(n & 31)];
    let mut count = 0u32;
    let hit = a.get_mut({ count += 1; (n & 3) as usize }).and_then(Option::take);
    count * 100000 + hit.unwrap_or(99) + 100 * a[0].is_some() as u32 + 1000 * a[2].is_some() as u32
}
fn pop<T: Copy>(a: &mut [Option<T>], i: usize) -> Option<T> {
    a.get_mut(i).and_then(|slot| slot.take())
}
pub fn borrowed(n: u32) -> u32 {
    let mut a = [Some(41), None];
    let i = (n & 3) as usize;
    pop(&mut a, i).unwrap_or(15) + 100 * a[0].is_some() as u32
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["remove", "indexed", "borrowed"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        module = port / "module.blood"
        self.assertNotIn("assert false", module.read_text())
        with module.open("a") as out:
            out.write("""
test "take mutates only the selected slot" {
    let slots: [Option<u16>; 2] = [Option<u16>.Some(900u16), Option<u16>.Some(27u16)]
    assert !pop(mut slots, 2).is_some()
    assert pop(mut slots, 1) == Option<u16>.Some(27u16)
    assert !pop(mut slots, 1).is_some()
    assert slots[0] == Option<u16>.Some(900u16)
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_other_mutable_callbacks(self):
        source = self.root / "invalid_slot.rs"
        source.write_text("""
struct Slot(Option<u32>);
impl Slot {
    fn take(&mut self) -> Option<u32> { self.0 }
}
fn custom(a: &mut [Slot]) -> Option<u32> { a.get_mut(0).and_then(|s| s.take()) }
fn other(a: &mut [Option<u32>], b: &mut Option<u32>) -> Option<u32> {
    a.get_mut(0).and_then(|_| b.take())
}
fn effect(a: &mut [Option<u32>], log: &mut u32) -> Option<u32> {
    a.get_mut(0).and_then(|s| { *log += 1; s.take() })
}
fn escaped<'a>(a: &mut [Option<&'a mut u32>]) -> Option<&'a mut u32> {
    a.get_mut(0).and_then(Option::take)
}
fn nested(a: &mut [Option<u32>]) -> Option<u32> {
    a.get_mut(0..1).and_then(|s| s[0].take())
}
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 5)
        for name in ["custom", "other", "effect", "nested"]:
            self.assertEqual(items[name]["todo"], "borrowed Option callback", name)
        self.assertIsNotNone(items["escaped"]["todo"])

    def test_optional_ranges(self):
        source = self.root / "ranges.rs"
        source.write_text("""
use std::io;
fn part(b: &[u8], first: usize, end: usize) -> io::Result<u32> {
    let bytes = b.get(first..end).ok_or_else(|| io::Error::other("bad"))?;
    Ok(bytes.len() as u32)
}
pub fn read(n: u32) -> u32 {
    let a = [1u8, 3, 5];
    match part(&a, (n & 3) as usize, (n & 7) as usize) { Ok(x) => x, Err(_) => 20 }
}
fn tail<T: Copy>(a: &[T], start: usize) -> usize {
    a.get(start..).unwrap_or(&[]).len()
}
pub fn rest(n: u32) -> u32 {
    let a = [1u8, 3, 5];
    tail(&a, (n & 7) as usize) as u32
}
pub fn prefix(n: u32) -> u32 {
    let a = [1u8, 3, 5];
    a.get(..(n & 7) as usize).map_or(12, |b| b.len() as u32)
}
pub fn effects(n: u32) -> u32 {
    let a = [1u8, 3, 5];
    let mut count = 0u32;
    let range = a.get({count += 1; (n & 3) as usize}..{count *= 3; ((n >> 2) & 7) as usize});
    count * 100 + range.map_or(12, |b| b.len() as u32)
}
pub fn reuse(n: u32) -> u32 {
    let mut bytes = Vec::new();
    bytes.push(100u32);
    bytes.push(200u32);
    bytes.push(300u32);
    let mut log = 1u32;
    let r = bytes.get((n & 7) as usize..3).ok_or_else(|| {
        log *= 3;
        io::Error::other("empty")
    });
    let value = match r {
        Ok(s) => if s.is_empty() { 23 } else { s[0] },
        Err(_) => 17
    };
    bytes[1] += 3;
    log * 1000 + value + bytes[1]
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["read", "rest", "prefix", "effects", "reuse"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        module = port / "module.blood"
        self.assertNotIn("assert false", module.read_text())
        with module.open("a") as out:
            out.write("""
test "generic slice fallback" {
    let a: [u16; 3] = [1u16, 2u16, 3u16]
    assert tail(a, 1) == 2
    assert tail(a, 3) == 0
    assert tail(a, 18446744073709551615u64) == 0
    assert effects(2u32) == 312
    assert effects(10u32) == 300
    assert reuse(4u32) == 3220
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_unsupported_ranges(self):
        source = self.root / "invalid_ranges.rs"
        source.write_text("""
use std::cell::Cell;
fn cells(a: &[Cell<u32>]) -> bool { a.get(0..1).is_some() }
fn inclusive(a: &[u32]) -> bool { a.get(0..=usize::MAX).is_some() }
fn escape(a: &[u32]) -> &[u32] { a.get(3..).unwrap_or(&[]) }
fn mutate(a: &mut [u32]) -> bool { a.get_mut(1..).is_some() }
fn stored(a: &[u32], r: std::ops::Range<usize>) -> bool { a.get(r).is_some() }
struct Container(Vec<u32>);
impl std::ops::Deref for Container {
    type Target = [u32];
    fn deref(&self) -> &[u32] { &self.0 }
}
fn custom(a: &Container) -> bool { a.get(1..).is_some() }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["cells", "inclusive", "escape", "mutate", "stored", "custom"]:
            self.assertIsNotNone(items[name]["todo"], name)
