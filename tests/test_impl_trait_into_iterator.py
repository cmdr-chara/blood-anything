"""Opaque impl-trait IntoIterator inputs keep one symbolic witness row."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub fn pack_impl(v: impl IntoIterator<Item = bool>) -> u64 {
    let mut out = 0u64;
    for bit in v {
        out = (out << 1) | u64::from(bit);
    }
    out
}

pub fn sum_impl(v: impl IntoIterator<Item = u8>) -> u64 {
    let mut out = 0u64;
    for byte in v {
        out = out * 13 + u64::from(byte);
    }
    out
}

pub fn pack_generic<I: IntoIterator<Item = bool>>(v: I) -> u64 {
    let mut out = 0u64;
    for bit in v {
        out = (out << 1) | u64::from(bit);
    }
    out
}

pub fn count_mutable<'a>(v: impl IntoIterator<Item = &'a mut bool>) -> usize {
    let mut n = 0;
    for bit in v {
        if *bit { n += 1; }
    }
    n
}

// The blanket IntoIterator identity must preserve this slice loan.
pub struct BorrowedBytes<'a> {
    pub data: &'a [u8],
    pub at: usize,
}
impl Iterator for BorrowedBytes<'_> {
    type Item = u8;
    fn next(&mut self) -> Option<u8> {
        if self.at >= self.data.len() { return None; }
        let byte = self.data[self.at];
        self.at += 1;
        Some(byte)
    }
}

pub struct BoolSource { start: u64, end: u64 }
pub struct BoolCursor { current: u64, end: u64 }
impl IntoIterator for BoolSource {
    type Item = bool;
    type IntoIter = BoolCursor;
    fn into_iter(self) -> BoolCursor {
        BoolCursor { current: self.start, end: self.end }
    }
}
impl Iterator for BoolCursor {
    type Item = bool;
    fn next(&mut self) -> Option<bool> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(n % 3 != 0)
    }
}
pub struct ByteSource { start: u64, end: u64 }
pub struct ByteCursor { current: u64, end: u64 }
impl IntoIterator for ByteSource {
    type Item = u8;
    type IntoIter = ByteCursor;
    fn into_iter(self) -> ByteCursor {
        ByteCursor { current: self.start, end: self.end }
    }
}
impl Iterator for ByteCursor {
    type Item = u8;
    fn next(&mut self) -> Option<u8> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(((n * 7 + 1) % 11) as u8)
    }
}
pub fn call_bool(v: BoolSource) -> u64 { pack_impl(v) }
pub fn call_byte(v: ByteSource) -> u64 { sum_impl(v) }
pub fn call_generic(v: BoolSource) -> u64 { pack_generic(v) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}impl trait opaque iterators\u{22} {{");
    for (start, end) in [(0u64, 6u64), (1, 9), (5, 5)] {
        let value = pack_impl(BoolSource { start, end });
        assert_eq!(call_bool(BoolSource { start, end }), value);
        println!("    assert call_bool(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
        println!("    assert pack_impl<BoolCursor, BoolSource>(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
        let generic = pack_generic(BoolSource { start, end });
        assert_eq!(call_generic(BoolSource { start, end }), generic);
        println!("    assert call_generic(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {generic}u64");
        println!("    assert pack_generic<BoolCursor, BoolSource>(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {generic}u64");
    }
    let bytes = [3u8, 8, 5, 1];
    println!("    let bytes: Vec<u8> = [3, 8, 5, 1]");
    for at in [0, 2, 4] {
        let it = BorrowedBytes { data: &bytes, at }.into_iter();
        println!("    {{");
        println!("        let source = BorrowedBytes {{ data: bytes.view_of_mut(), at: {at}u64 }}");
        println!("        let it: BorrowedBytes = BaTrait_std_iter_IntoIterator.into_iter(move source)");
        println!("        assert it.at == {}u64", it.at);
        println!("        assert it.data.len() == {}u64", it.data.len());
        for (i, byte) in it.data.iter().enumerate() {
            println!("        assert it.data[{i}u64] == {byte}u8");
        }
        println!("    }}");
    }
    for (start, end) in [(0u64, 5u64), (2, 9), (7, 7)] {
        let value = sum_impl(ByteSource { start, end });
        assert_eq!(call_byte(ByteSource { start, end }), value);
        println!("    assert call_byte(ByteSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
        println!("    assert sum_impl<ByteCursor, ByteSource>(ByteSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
    }
    println!("}}");
}
'''


TEMPORARY = r'''
pub trait Read {
    fn sample(&mut self, scale: u64) -> u64;
}
pub struct Source {
    start: u64,
}
pub struct Cursor {
    at: u64,
}
impl Iterator for Cursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        let n = self.at;
        self.at += 1;
        Some(n)
    }
}
impl IntoIterator for Source {
    type Item = u64;
    type IntoIter = Cursor;
    fn into_iter(self) -> Cursor {
        Cursor { at: self.start + 3 }
    }
}
impl Read for Cursor {
    fn sample(&mut self, scale: u64) -> u64 {
        self.at += scale;
        self.at
    }
}
pub fn consume<I: IntoIterator<Item = u64>>(s: I, n: u64) -> u64
where
    I::IntoIter: Read,
{
    s.into_iter().sample(n)
}
pub fn direct(s: Source, n: u64) -> u64 {
    consume(s, n)
}
pub fn indirect(s: Source, n: u64) -> u64 {
    direct(s, n)
}
#[derive(Copy, Clone)]
pub struct CopySource {
    start: u64,
}
impl IntoIterator for CopySource {
    type Item = u64;
    type IntoIter = Cursor;
    fn into_iter(self) -> Cursor {
        Cursor { at: self.start + 6 }
    }
}
pub fn concrete(s: CopySource, n: u64) -> u64 {
    consume(s, n)
}
pub fn outer(s: CopySource, n: u64) -> u64 {
    concrete(s, n)
}
pub trait Probe {
    fn peek(&mut self) -> &'static u64;
}
pub fn borrowed<I: IntoIterator<Item = u64>>(s: I) -> &'static u64
where
    I::IntoIter: Probe,
{
    s.into_iter().peek()
}
pub fn indexed<I: Iterator<Item = u64> + Read>(s: &mut [I], n: u64) -> u64 {
    s[0].sample(n)
}
'''

TEMPORARY_ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \"borrow fresh projected cursor\" {{");
    for (start, n) in [(0u64, 0u64), (11, 42), (u64::MAX - 10, 4)] {
        let owned = indirect(Source { start }, n);
        let copied = outer(CopySource { start }, n);
        for call in ["consume<Cursor, Source>", "direct", "indirect"] {
            println!("    assert {call}(move Source {{ start: {start}u64 }}, {n}u64) == {owned}u64");
        }
        for call in ["consume<Cursor, CopySource>", "consume__CopySource", "concrete", "outer"] {
            println!("    assert {call}(CopySource {{ start: {start}u64 }}, {n}u64) == {copied}u64");
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ImplTraitIntoIterator(unittest.TestCase):
    def test_mixed_opaque_items_share_symbolic_witness(self):
        generated, todos = self.run_oracle(SOURCE, ORACLE)
        for name in ("pack_impl", "sum_impl", "pack_generic", "call_bool", "call_byte", "call_generic"):
            self.assertIsNone(todos[name], name)
        self.assertEqual(todos["count_mutable"], "borrowed trait operation result")
        self.assertIn("fn into_iter(move arg0: Self) -> Self_IntoIter from { arg0 }", generated)
        self.assertIn("fn into_iter_next(mut arg0: Self_IntoIter) -> Option<Self_Item>", generated)

    def test_mutable_call_on_owned_projected_cursor(self):
        generated, todos = self.run_oracle(TEMPORARY, TEMPORARY_ORACLE)
        body = generated.split("pub fn consume<", 1)[1].split("\n}", 1)[0]
        self.assertEqual(body.count(".into_iter(move s)"), 1)
        self.assertIn(".into_iter_sample<I>(mut ", body)
        for name in ("borrowed", "indexed"):
            self.assertEqual(todos[name], "trait operation receiver")

    def run_oracle(self, rust, main):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust + main)
            oracle_binary = root / "oracle"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition=2024", oracle_source, "-o", oracle_binary],
                check=True,
                capture_output=True,
            )
            oracle = subprocess.run([oracle_binary], check=True, capture_output=True, text=True)

            source = root / "input.rs"
            source.write_text(rust)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            generated = (port / "port.blood").read_text()
            with (port / "impl_trait_test.blood").open("w") as output:
                output.write("namespace baport\n")
                output.write(oracle.stdout.split("namespace baport\n", 1)[1])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "impl_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )
            return generated, todos


if __name__ == "__main__":
    unittest.main()
