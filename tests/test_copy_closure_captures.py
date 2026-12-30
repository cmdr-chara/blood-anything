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
class CopyClosureCaptures(unittest.TestCase):
    def test_move_copy_and_shared_reference_captures(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''
pub struct D { x: u32 }
impl D {
    fn error(&self, c: u32) -> u32 { self.x + c }
    fn fix(&self) -> u32 {
        apply(move |code| self.error(code))
    }
}
fn apply<F: FnOnce(u32) -> u32>(f: F) -> u32 { f(2) }

pub fn root(n: u32) -> u32 { D { x: n }.fix() }

pub fn shared_text(n: u32) -> u32 {
    let owned = if n == 0 { "a".to_string() } else { "abcd".to_string() };
    let shared = &owned;
    apply(move |_| shared.len() as u32) + n
}

pub fn moves_owned(n: u32) -> u32 {
    let owned = if n == 0 { "a".to_string() } else { "abcd".to_string() };
    apply(move |_| owned.len() as u32) + n
}

pub struct CellD { value: std::cell::Cell<u32> }
impl CellD {
    fn read(&self, c: u32) -> u32 { self.value.get() + c }
    fn fix(&self) -> u32 {
        apply(move |code| self.read(code))
    }
}
pub fn cell_capture(n: u32) -> u32 { CellD { value: std::cell::Cell::new(n) }.fix() }
''')
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root", "shared_text"])
            self.assertEqual(report["verified_samples"], 64)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["root"]["todo"])
            self.assertIsNone(items["shared_text"]["todo"])
            self.assertEqual(items["moves_owned"]["todo"], "unsupported closure capture")
            self.assertEqual(items["cell_capture"]["todo"], "blocked by CellD_fix")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "copy_capture_test.blood").write_text("""namespace baport
test "copy closure capture literals" {
    assert root(0) == 2
    assert root(5) == 7
    assert shared_text(0) == 1
    assert shared_text(4) == 8
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "copy_capture_test.blood"],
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
