import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
import re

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
class ConcreteWitnesses(unittest.TestCase):
    def test_iterator_bound_needs_all_emitted_methods(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''#![feature(try_trait_v2)]
pub struct Cursor(usize);
impl Iterator for Cursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn size_hint(&self) -> (usize, Option<usize>) { (0, Some(self.0)) }
}
pub fn measure<I: Iterator>(x: &I) -> (usize, Option<usize>) { x.size_hint() }
pub fn consume<I: Iterator>(x: I) -> usize { x.count() }
pub fn direct(x: &Cursor) -> (usize, Option<usize>) { measure(x) }
pub fn indirect(x: &Cursor) -> (usize, Option<usize>) { direct(x) }
pub struct Odd(usize);
impl Iterator for Odd {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn try_fold<B, F, R>(&mut self, init: B, _: F) -> R
    where F: FnMut(B, u64) -> R, R: std::ops::Try<Output = B> { R::from_output(init) }
}
pub fn odd(x: &Odd) -> (usize, Option<usize>) { measure(x) }
''')
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["measure"])
            self.assertIsNone(todos["consume"])
            self.assertIsNone(todos["direct"])
            self.assertIsNone(todos["indirect"])
            self.assertEqual(todos["odd"], "concrete trait witness")
            (port / "witness_test.blood").write_text('''namespace baport
test "synthesized rows keep the overridden hint" {
    let (low, high) = indirect(Cursor { field0: 4 })
    assert low == 0
    assert high == Option<u64>.Some(4)
    assert consume<u64, Cursor>(move Cursor { field0: 4 }) == 0
}
''')
            native = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"], cwd=port, text=True,
            )
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native)
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port, text=True,
            )
            self.assertEqual(json.loads(checked)["diagnostics"], [])

    def test_shared_reference_selects_distinct_impl(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''
trait Read { fn read(&self) -> u32; }
impl Read for u32 { fn read(&self) -> u32 { *self } }
impl<T: Read> Read for &T {
    fn read(&self) -> u32 { (**self).read() ^ 7 }
}
fn invoke<T: Read>(x: T) -> u32 { x.read() }
pub fn distinct(x: u32) -> u32 { invoke(x) ^ invoke(&x) }
''')
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edges"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["distinct"])
            (port / "dispatch_test.blood").write_text('''namespace baport
test "direct dispatch" {
    assert invoke<u32>(3u32) == 3u32
    assert distinct(3u32) == 7u32
}
''')
            subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native"],
                           cwd=port, check=True)

    def test_incomplete_local_impl_blocks_concrete_instantiation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''
trait Reader {
    fn next(&mut self) -> u32;
    fn fallback(&mut self) -> u32;
}
struct Good(u32);
impl Reader for Good {
    fn next(&mut self) -> u32 { let out = self.0; self.0 += 1; out }
    fn fallback(&mut self) -> u32 { 9 }
}
struct Panic(u32);
impl Reader for Panic {
    fn next(&mut self) -> u32 { let out = self.0; self.0 += 1; out }
    fn fallback(&mut self) -> u32 { std::process::exit(0) }
}
fn generic<R: Reader>(mut reader: R) -> u32 { reader.next() }
fn use_fallback<R: Reader>(mut reader: R) -> u32 { reader.fallback() }

pub fn good(n: u32) -> u32 { generic(Good(n)) }
pub fn bad(n: u32) -> u32 { generic(Panic(n)) }
''')
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["good"]["todo"])
            self.assertEqual(items["bad"]["todo"], "concrete trait witness")
            self.assertEqual(report["verified_symbols"], ["good"])
            self.assertEqual(report["verified_samples"], 32)
            with (port / "port.blood").open("a") as out:
                out.write('''
test "complete local witness" {
    assert generic<Good>(Good { field0: 12u32 }) == 12u32
    assert use_fallback<Good>(Good { field0: 12u32 }) == 9u32
}
''')
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native"],
                           cwd=port, check=True)


if __name__ == "__main__":
    unittest.main()
