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
class IoErrorDisplay(unittest.TestCase):
    def test_display_forward_and_debug_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""use std::fmt;
use std::io;

pub enum Wrap {
    Io(io::Error),
}

impl fmt::Display for Wrap {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Wrap::Io(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl fmt::Debug for Wrap {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Wrap::Io(err) => fmt::Debug::fmt(err, f),
        }
    }
}

pub fn render_custom() -> String {
    Wrap::Io(io::Error::new(io::ErrorKind::InvalidData, "bad payload")).to_string()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            derived = {item["name"]: item for item in report.get("derived", [])}
            fmt_items = {**derived, **items}
            self.assertIsNone(items["render_custom"]["todo"])
            self.assertIsNone(fmt_items["Wrap_fmt"]["todo"])
            self.assertEqual(fmt_items["Wrap_fmt_debug"]["todo"], "fmt forward")

            (port / "direct_test.blood").write_text("""namespace baport

test "io display forward" {
    assert render_custom() == "bad payload"
    assert Wrap_fmt(Wrap.Io { field0: BaIoError { kind: BaIoErrorKind.NotFound, message: baIoErrorKindMessage(BaIoErrorKind.NotFound) } }) == "entity not found"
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
    println!("{}", render_custom());
    println!("{}", io::Error::from(io::ErrorKind::NotFound));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(output, "bad payload\nentity not found\n")
