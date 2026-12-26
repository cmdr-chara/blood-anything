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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LifetimeInstanceClosure(unittest.TestCase):
    def test_lifetime_only_reader_instance_capture(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""pub struct SliceRead<'a> { slice: &'a [u8], index: usize }
impl<'a> SliceRead<'a> {
    pub fn new(slice: &'a [u8]) -> Self { SliceRead { slice, index: 0 } }
}
pub struct Deserializer<R> { read: R, scratch: Vec<u8> }
impl<R> Deserializer<R> {
    pub fn new(read: R) -> Self { Deserializer { read, scratch: Vec::new() } }
}
pub trait Byte {
    fn byte(&self) -> u64;
}
impl Byte for SliceRead<'_> {
    fn byte(&self) -> u64 { self.slice[self.index] as u64 }
}
impl<R: Byte> Deserializer<R> {
    fn error(&self, code: u64) -> u64 { self.read.byte() + code + self.scratch.len() as u64 }
}
pub fn apply<F: FnOnce(u64) -> u64>(err: u64, f: F) -> u64 { f(err) }
impl<R: Byte> Deserializer<R> {
    pub fn fix_position(&self, err: u64) -> u64 { apply(err, move |code| self.error(code)) }
}
pub fn convert(input: &[u8]) -> u64 {
    let de = Deserializer::new(SliceRead::new(input));
    de.fix_position(5)
}

pub struct Marked<'a> { slice: &'a [u8], mark: std::cell::Cell<u64> }
impl Byte for Marked<'_> {
    fn byte(&self) -> u64 { self.slice[0] as u64 }
}
pub fn convert_marked(input: &[u8]) -> u64 {
    let de = Deserializer::new(Marked { slice: input, mark: std::cell::Cell::new(0) });
    de.fix_position(5)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["Deserializer_R__fix_position__SliceRead____"]["todo"])
            self.assertIsNone(instances["Deserializer_R__error__SliceRead____"]["todo"])
            self.assertIsNone({item["name"]: item for item in report["functions"]}["convert"]["todo"])
            self.assertIsNotNone({item["name"]: item for item in report["functions"]}["convert_marked"]["todo"])

            (port / "direct_test.blood").write_text("""namespace baport

test "specialized closure capture" {
    assert convert([7u8]) == 12
    assert convert([9u8, 2u8]) == 14
    let read = SliceRead__a__new([4u8])
    let de = Deserializer_R__new__SliceRead____(move read)
    assert Deserializer_R__fix_position__SliceRead____(de, 8) == 12
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    println!("{} {}", convert(&[7]), convert(&[9, 2]));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "12 14\n")
