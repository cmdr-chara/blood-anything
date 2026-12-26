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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedFmtEmptyPartial(unittest.TestCase):
    def test_only_empty_format_arguments_are_representationally_empty(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fmt_state.rs"
            source.write_text(r'''
use core::fmt::Arguments;
pub struct FormatState<'a> {
    visible: u32,
    hidden: Arguments<'a>,
}
pub fn empty() -> FormatState<'static> {
    FormatState { visible: 1, hidden: format_args!("") }
}
pub fn nonempty() -> FormatState<'static> {
    FormatState { visible: 2, hidden: format_args!("x") }
}
pub fn hole() -> FormatState<'static> {
    FormatState { visible: 3, hidden: format_args!("{}", 1) }
}
pub fn read(state: &FormatState<'_>) -> u32 { state.visible }
pub fn read_empty() -> u32 { read(&empty()) }
''')
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["empty"]["todo"])
            self.assertIsNone(functions["read_empty"]["todo"])
            self.assertEqual(
                functions["nonempty"]["todo"], "construction of omitted partial field"
            )
            self.assertEqual(
                functions["hole"]["todo"], "construction of omitted partial field"
            )
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "empty format args constructor" {
    assert read_empty() == 1u32
    assert read(empty()) == 1u32
}
''')
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-store"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
