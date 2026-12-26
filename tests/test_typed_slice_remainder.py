import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SliceRemainder(unittest.TestCase):
    def translate(self, code, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        source = Path(tmp.name) / "decoder.rs"
        source.write_text(code)
        self.port = source.parent / "port"
        subprocess.run([*CLI, source, self.port, *flags], check=True, stdout=subprocess.PIPE)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_decoders_move_owned_fields_and_lend_the_remainder(self):
        report = self.translate("""
struct Packet { words: Vec<u32>, tag: u32 }

fn decode(mut data: &[u8]) -> (Packet, &[u8]) {
    let count = data[0] as usize;
    data = &data[1..];
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        words.push(u32::from_le_bytes(data[..4].try_into().unwrap()));
        data = &data[4..];
    }
    let tag = data[0] as u32;
    data = &data[1..];
    (Packet { words, tag }, data)
}

fn next(data: &[u8]) -> (Packet, &[u8]) {
    let (mut packet, mut rest) = decode(data);
    packet.tag += rest[0] as u32;
    rest = &rest[1..];
    (packet, &rest[1..])
}

fn skip<T: Copy>(mut s: &[T]) -> (usize, &[T]) {
    let len = s.len();
    if len > 0 { s = &s[1..]; }
    (len, s)
}

pub fn read(n: u32) -> u32 {
    let a = [(n % 3) as u8, 9, 1, 0, 0, 13, 2, 0, 0, 15, 23, 42, 78];
    let mut calls = 0u32;
    let (p, rest) = next({ calls += 1; &a });
    let x = if p.words.is_empty() { 7 } else { p.words[p.words.len() - 1] };
    calls * 1000000 + x + p.tag * 1000 + rest.len() as u32 * 100 + rest[0] as u32 + a[0] as u32
}

pub fn generic(n: u32) -> u32 {
    let a = [80000u32, 34, 18];
    let (len, rest) = skip(&a[..(n & 3) as usize]);
    len as u32 + if rest.is_empty() { 100 } else { rest[0] }
}
""", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertCountEqual(report["verified_symbols"], ["read", "generic"])
        self.assertEqual(report["verified_samples"], 64)
        module = self.port / "module.blood"
        code = module.read_text()
        self.assertIn("-> (Packet, [u8])", code)
        self.assertNotIn(".to_vec()", code)
        self.assertNotIn("]).clone()", code)
        self.assertNotIn(")).clone()", code)
        with module.open("a") as out:
            out.write("""
test "decoded payload and suffix" {
    let a: [u8; 9] = [1, 1, 2, 3, 4, 5, 6, 7, 8]
    let (p, tail) = next(a)
    assert p.words[0] == 0x04030201u32
    assert p.tag == 11
    assert tail.len() == 1
    assert tail[0] == a[8]
    let (empty, end) = decode(a[..6])
    assert end.len() == 0
    assert empty.tag == 5
    let values: [u16; 2] = [19, 720]
    let (n, rest) = skip(values)
    assert n == 2
    assert rest[0] == 720
    let (zero, none) = skip(values[2..])
    assert zero == 0
    assert none.is_empty()
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)
        with module.open("a") as out:
            out.write("""
test "the original buffer is still borrowed" {
    let a: [u8; 5] = [0, 8, 9, 10, 11]
    let (p, tail) = next(a)
    a[4] = 0
    assert tail[0] == 11
}
""")
        check = subprocess.run(["blood", "check"], cwd=self.port, capture_output=True, text=True)
        self.assertNotEqual(check.returncode, 0)
        self.assertIn("live_view", check.stdout + check.stderr)

    def test_reject_unproven_remainders(self):
        report = self.translate("""
use std::{cell::Cell, rc::Rc, sync::Arc};
struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { println!("drop"); } }
fn cells(a: &[Cell<u32>]) -> (u32, &[Cell<u32>]) { (1, a) }
fn drops(a: &[Guard]) -> (u32, &[Guard]) { (1, a) }
fn owner(a: &[u32]) -> (Guard, &[u32]) { (Guard(99), a) }
fn rc(a: &[Rc<u32>]) -> (u32, &[Rc<u32>]) { (1, a) }
fn arc(a: &[Arc<u32>]) -> (u32, &[Arc<u32>]) { (1, a) }
fn mutable(a: &mut [u32]) -> (u32, &mut [u32]) { (55, a) }
fn reborrow(a: &mut [u32]) -> (u32, &[u32]) { (55, a) }
fn promoted(mut a: &[u8]) -> (u32, &[u8]) { if a.is_empty() { a = &[42, 7]; } (1, a) }
fn choose<'a>(a: &'a [u8], b: &'a [u8]) -> (u32, &'a [u8]) { (1, if a.is_empty() { b } else { a }) }
fn early(a: &[u8]) -> (u32, &[u8]) { if a.is_empty() { return (1, &[]); } (2, a) }
fn alias(mut a: &[u8]) -> (u32, &[u8]) { let slot = &mut a; *slot = &[]; (1, a) }
fn inspect_tail(a: &[u8]) -> (u32, &[u8]) { (1, &a[1..]) }
fn identity(a: &[u8]) -> bool { let (_, tail) = inspect_tail(a); std::ptr::eq(tail, &a[1..]) }
fn constant() -> (u32, &'static [u8]) { (1, &[1, 2]) }
""")
        items = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(items["inspect_tail"])
        self.assertIsNone(items["constant"])
        for name in ("cells", "drops", "owner", "rc", "arc", "mutable", "reborrow",
                     "promoted", "choose", "early", "alias", "identity"):
            self.assertIsNotNone(items[name], name)
