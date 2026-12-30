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


def blood_string(text: str) -> str:
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'


SOURCE = r'''
use std::panic::Location;

pub fn file(location: &Location<'_>) -> String { location.file().to_string() }
pub fn line(location: &Location<'_>) -> u32 { location.line() }
pub fn column(location: &Location<'_>) -> u32 { location.column() }
pub fn caller() -> &'static Location<'static> { Location::caller() }
pub fn indirect() -> &'static Location<'static> {
    let read: fn() -> &'static Location<'static> = Location::caller;
    read()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let location = caller();
    println!("file={}", file(location));
    println!("line={}", line(location));
    println!("column={}", column(location));
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedLocation(unittest.TestCase):
    def test_location_fields_and_caller_counterexample(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            oracle_src = root / "oracle.rs"
            oracle_src.write_text(ORACLE)
            oracle_bin = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle_src, "-o", oracle_bin],
                check=True,
            )
            oracle = subprocess.run([oracle_bin], check=True, capture_output=True, text=True).stdout
            values = dict(line.split("=", 1) for line in oracle.strip().splitlines())
            self.assertIn("oracle.rs", values["file"])
            self.assertTrue(values["line"].isdigit())
            self.assertTrue(values["column"].isdigit())

            # Compile and translate the caller at the same source path.
            oracle_src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, oracle_src, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["file", "line", "column", "caller"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["indirect"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            file_literal = blood_string(values["file"])
            (port / "behavior.blood").write_text(f'''namespace baport

test "location fields match Rust" {{
    let location = caller()
    assert file(location) == {file_literal}
    assert line(location) == {values["line"]}u32
    assert column(location) == {values["column"]}u32
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
