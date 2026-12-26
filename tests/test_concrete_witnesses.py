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


if __name__ == "__main__":
    unittest.main()
