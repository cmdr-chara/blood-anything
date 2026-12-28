import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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
class HigherRankedCallbacks(unittest.TestCase):
    def verify(self, source_text):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "hr.rs"
        source.write_text(source_text)
        port = root / "port"
        subprocess.run(
            [*CLI, source, port, "--verify"],
            check=True,
            capture_output=True,
            text=True,
        )
        report = json.loads((port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_shared_ref_output_is_owned_snapshot(self):
        # A higher-ranked callback returning a shared reference tied to its
        # input: non-capturing implementations can only name input data or
        # statics, so the owned snapshot copy preserves every observable read.
        todos = self.verify("""
fn ident<'f>(x: &'f u32) -> &'f u32 { x }

pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> &'f u32,
{
    *f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(ident, &(x % 10)) + apply(|v: &u32| v, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_shared_ref_input_scalar_output(self):
        todos = self.verify("""
fn count(x: &u32) -> u32 { *x + 1 }

pub fn apply<F: FnOnce(&u32) -> u32>(f: F, x: &u32) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(count, &(x % 10)) + apply(|v: &u32| *v + 2, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_slice_roundtrip(self):
        # The parse_str shape in miniature: a byte slice in, a subslice view
        # out, copied through owned snapshots on both sides.
        todos = self.verify("""
fn first<'f>(x: &'f [u8]) -> &'f [u8] { &x[..1.min(x.len())] }

pub fn apply<F>(f: F, x: &[u8]) -> u32
where
    F: for<'f> FnOnce(&'f [u8]) -> &'f [u8],
{
    f(x).len() as u32
}

pub fn probe(x: u32) -> u32 {
    let data = [x as u8, 2, 3];
    apply(first, &data) * 100 + apply(|v: &[u8]| v, &data)
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])


if __name__ == "__main__":
    unittest.main()
