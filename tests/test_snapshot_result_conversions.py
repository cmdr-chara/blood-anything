import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r'''
use std::cell::Cell;

pub trait Position { fn position(&self) -> u32; }
#[derive(Clone, Copy)]
pub struct CopyReader { pos: u32 }
impl Position for CopyReader { fn position(&self) -> u32 { self.pos } }
pub struct SliceReader<'a> { bytes: &'a [u8], index: usize }
impl<'a> Position for SliceReader<'a> { fn position(&self) -> u32 { self.bytes.len() as u32 + self.index as u32 } }
pub struct CellReader<'a> { bytes: &'a [u8], index: Cell<u32> }
impl<'a> Position for CellReader<'a> { fn position(&self) -> u32 { self.bytes.len() as u32 + self.index.get() } }
pub struct IndirectReader<'a> { index: &'a Cell<u32> }
impl Position for IndirectReader<'_> { fn position(&self) -> u32 { self.index.get() } }

pub struct Parser<R> { read: R, scratch: Vec<u8> }
fn apply(f: impl FnOnce(u32) -> u32) -> u32 { f(2) }
impl<R: Position> Parser<R> {
    fn error(&self, code: u32) -> u32 { self.read.position() + code + self.scratch.len() as u32 }
    pub fn fix(&self) -> u32 { apply(move |code| self.error(code)) }
}

pub struct A(pub u32);
pub struct B(pub u32);
impl From<A> for B { fn from(value: A) -> Self { B(value.0 + 1) } }
pub struct Manual(pub u32);
impl Into<Manual> for A { fn into(self) -> Manual { Manual(self.0 + 2) } }
pub struct Reader { pos: u32 }
impl Reader {
    fn parse(&mut self, x: u32) -> Result<A, (u32, String)> {
        self.pos += 1;
        if x % 5 == 0 { Err((x, "bad".to_string())) } else { Ok(A(x + self.pos)) }
    }
}
fn converted(x: u32) -> Result<B, (u32, String)> {
    Reader { pos: x % 3 }.parse(x).map(Into::into)
}
fn custom_convert(x: u32) -> Result<Manual, (u32, String)> {
    Reader { pos: x % 3 }.parse(x).map(Into::into)
}
pub fn temporary_conversion(x: u32) -> u32 {
    match converted(x) {
        Ok(value) => value.0,
        Err(_) => 900,
    }
}
pub fn copy_case(n: u32) -> u32 {
    let parser = Parser { read: CopyReader { pos: n % 7 }, scratch: vec![n as u8] };
    parser.fix()
}
pub fn slice_case(n: u32) -> u32 {
    let data = [n as u8, 2, 3];
    let parser = Parser { read: SliceReader { bytes: &data[..((n % 3 + 1) as usize)], index: (n % 2) as usize }, scratch: vec![4] };
    parser.fix()
}
pub fn cell_case(n: u32) -> u32 {
    let data = [n as u8, 2];
    let parser = Parser { read: CellReader { bytes: &data, index: Cell::new(n % 2) }, scratch: vec![4] };
    parser.fix()
}
pub fn indirect_case(n: u32) -> u32 {
    let index = Cell::new(n);
    let parser = Parser { read: IndirectReader { index: &index }, scratch: vec![4] };
    parser.fix()
}
'''

TEST = '''namespace baport

fn copy_parser() -> Parser<CopyReader> {
    let scratch: Vec<u8> = Vec.new()
    scratch.push(7u8)
    Parser<CopyReader> { read: CopyReader { pos: 5u32 }, scratch: move scratch }
}

fn slice_parser() -> Parser<SliceReader> {
    let scratch: Vec<u8> = Vec.new()
    scratch.push(8u8)
    scratch.push(9u8)
    Parser<SliceReader> { read: SliceReader { bytes: [1u8, 2u8], index: 1u64 }, scratch: move scratch }
}

test "snapshot specialization and captured conversion" {
    assert Parser_R__fix<CopyReader>(copy_parser()) == 8u32
    assert Parser_R__fix__CopyReader(copy_parser()) == 8u32
    assert Parser_R__fix__SliceReader____(slice_parser()) == 7u32
    assert copy_case(11u32) == 7u32
    assert slice_case(5u32) == 7u32
    assert temporary_conversion(3u32) == 5u32
    assert temporary_conversion(5u32) == 900u32
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SnapshotResultConversions(unittest.TestCase):
    def test_specialized_capture_receiver_and_into_callback(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["diagnostics"], ["IndirectReader: borrowed field IndirectReader.index"])
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["temporary_conversion"]["todo"])
            self.assertIsNone(items["copy_case"]["todo"])
            self.assertIsNone(items["slice_case"]["todo"])
            self.assertEqual(items["cell_case"]["todo"], "borrowed generic argument CellReader<'_>")
            self.assertIsNotNone(items["indirect_case"]["todo"])
            self.assertIsNotNone(items["custom_convert"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["Parser_R__fix__CopyReader"]["todo"])
            self.assertIsNone(instances["Parser_R__fix__SliceReader____"]["todo"])
            self.assertCountEqual(
                report["verified_symbols"],
                ["temporary_conversion", "copy_case", "slice_case"],
            )
            self.assertEqual(report["verified_samples"], 96)

            (port / "snapshot_result_test.blood").write_text(TEST)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "snapshot_result_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "snapshot_result_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
