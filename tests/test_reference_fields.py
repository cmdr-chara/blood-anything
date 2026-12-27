import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r"""
use std::ops::{Deref, DerefMut};
pub struct Frame<I> { inner: Core<I> }
pub struct Core<I> { data: I, pub tag: u32 }
pub struct Buffer { pub data: Vec<u8> }
pub trait Read { fn first(&self) -> u8; }
pub trait Write: Read { fn set(&mut self, value: u8); }
impl Read for Buffer { fn first(&self) -> u8 { self.data[0] } }
impl Write for Buffer { fn set(&mut self, value: u8) { self.data[0] = value; } }
impl<I: Deref> Frame<I> where I::Target: Read {
    pub fn storage(&self) -> &I::Target { &self.inner.data }
    pub fn guarded(&self) -> &I::Target {
        assert!(self.inner.tag != 0);
        &self.inner.data
    }
}
impl<I: DerefMut> Frame<I> where I::Target: Write {
    pub fn storage_mut(&mut self) -> &mut I::Target { &mut self.inner.data }
}
pub fn update(frame: &mut Frame<&mut Buffer>, x: u8) -> u8 {
    frame.storage_mut().set(x);
    frame.storage().first()
}
pub fn inspect(frame: &Frame<&Buffer>) -> u8 { frame.storage().data[0] }
pub struct Proxy { buf: Buffer, valid: bool }
impl Deref for Proxy {
    type Target = Buffer;
    fn deref(&self) -> &Buffer { assert!(self.valid); &self.buf }
}
pub fn custom(frame: &Frame<Proxy>) -> u8 { frame.storage().first() }
pub fn replace<'a>(frame: &mut Frame<&'a mut Buffer>, other: &'a mut Buffer) -> u8 {
    frame.inner.data = other;
    frame.storage().first()
}
"""

ORACLE = r"""
fn main() {
    let mut buffer = Buffer { data: vec![5, 17] };
    assert_eq!(inspect(&Frame { inner: Core { data: &buffer, tag: 42 } }), 5);
    let mut frame = Frame { inner: Core { data: &mut buffer, tag: 42 } };
    assert_eq!(update(&mut frame, 23), 23);
    frame.storage_mut().data[0] = 27;
    assert_eq!(frame.storage().data[0], 27);
    frame.storage_mut().data[0] = 41;
    assert_eq!(frame.storage().data[0], 41);
    assert_eq!(buffer.data, [41, 17]);
}
"""

NATIVE = r"""namespace baport
priv fn lend<T>(mut source: Vec<T>) -> Frame<[T]> from { source } {
    Frame<[T]> { inner: Core<[T]> { data: source[..1], tag: 42 } }
}
test "reference field reborrows the same storage" {
    let store: Vec<Buffer> = [Buffer { data: [5u8, 17u8] }]
    let frame = lend<Buffer>(mut store)
    assert inspect(frame) == 5
    assert update(mut frame, 23) == 23
    let one = Frame_I__storage_mut<Buffer>(mut frame)
    one[0].data[0] = 27
    assert Frame_I__storage<Buffer>(frame)[0].data[0] == 27
    let two = Frame_I__storage_mut___mut_Buffer(mut frame)
    two[0].data[0] = 41
    assert Frame_I__storage___mut_Buffer(frame)[0].data[0] == 41
    assert Frame_I__storage___Buffer(frame)[0].data[0] == 41
    assert store[0].data[0] == 41
    assert store[0].data[1] == 17
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class ReferenceFields(unittest.TestCase):
    def test_deref_field_and_callers(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertTrue({"Frame_I__guarded", "custom", "replace"} <= blocked, blocked)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])

            source.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", source, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True)
            test = port / "reference_test.blood"
            test.write_text(NATIVE)
            command = ["blood", "test", "--engine", "native", test.name]
            result = subprocess.run(command, cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

            source.write_text(SOURCE + ORACLE.replace("frame.storage_mut().data[0] = 27;", """
                let one = frame.storage_mut();
                let two = frame.storage_mut();
                one.data[0] = two.data[0];
            """))
            rust = subprocess.run(["rustc", source, "-o", root / "bad"], text=True, capture_output=True)
            self.assertNotEqual(rust.returncode, 0)
            self.assertIn("E0499", rust.stderr)
            test.write_text(NATIVE.replace("one[0].data[0] = 27", """
                let conflict = Frame_I__storage_mut<Buffer>(mut frame)
                one[0].data[0] = conflict[0].data[0]
            """))
            conflict = subprocess.run(command, cwd=port, env=env, text=True, capture_output=True)
            self.assertNotEqual(conflict.returncode, 0)
            self.assertIn("live_view", conflict.stdout + conflict.stderr)
