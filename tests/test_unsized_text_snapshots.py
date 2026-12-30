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
class UnsizedTextSnapshots(unittest.TestCase):
    def test_str_type_parameter_snapshots(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub enum Reference<'b, 'c, T>
where
    T: ?Sized + 'static,
{
    Borrowed(&'b T),
    Copied(&'c T),
}

pub fn copied_text<'a>(input: &'a str) -> Reference<'a, 'a, str> {
    Reference::Copied(input)
}

pub fn borrowed_text<'a>(input: &'a str) -> Reference<'a, 'a, str> {
    Reference::Borrowed(input)
}

pub fn copied_bytes<'a>(input: &'a [u8]) -> Reference<'a, 'a, [u8]> {
    Reference::Copied(input)
}

pub fn choose<'b, 'c, T: ?Sized + 'static>(value: Reference<'b, 'c, T>) -> Reference<'b, 'c, T> {
    value
}

pub fn text_len(value: Reference<'_, '_, str>) -> u32 {
    match value {
        Reference::Borrowed(text) => text.len() as u32,
        Reference::Copied(text) => text.len() as u32 + 100,
    }
}

pub fn bytes_len(value: Reference<'_, '_, [u8]>) -> u32 {
    match value {
        Reference::Borrowed(bytes) => bytes.len() as u32,
        Reference::Copied(bytes) => bytes.len() as u32 + 100,
    }
}

pub fn root(n: u32) -> u32 {
    let text = if n == 0 { "a" } else { "abcd" };
    text_len(choose(copied_text(text))) + n
}

pub fn bad_cells<'a>(input: &'a [std::cell::Cell<u32>]) -> Reference<'a, 'a, [std::cell::Cell<u32>]> {
    Reference::Copied(input)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["copied_text", "borrowed_text", "choose", "text_len", "root"]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["copied_bytes", "bytes_len"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(
                items["bad_cells"]["todo"],
                "borrowed generic argument [std::cell::Cell<u32>]",
            )

            (port / "unsized_test.blood").write_text("""namespace baport
test "unsized text generic snapshots" {
    assert root(0) == 101
    assert root(4) == 108
    assert bytes_len(choose<Vec<u8>>(copied_bytes([0, 128, 255]))) == 103
    assert text_len(choose<str>(copied_text("xy"))) == 102
    assert text_len(choose<str>(borrowed_text("xy"))) == 2
    assert text_len(choose<str>(choose<str>(copied_text("abcd")))) == 104
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "unsized_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
