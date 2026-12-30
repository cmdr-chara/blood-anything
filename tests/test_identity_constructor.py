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
class IdentityConstructor(unittest.TestCase):
    def test_identity_cast_and_constructor_callback(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub enum Out { Empty, Wrapped(Num) }
pub struct Num(u64);

pub fn identity_bool_cast(n: u32) -> u32 {
    let other = n == 0;
    if (*&other as _) { 1 } else { 0 }
}

pub fn identity_bool_argument(n: u32) -> u32 {
    let other = n == 0;
    if (*(&other) as _) { 2 } else { 0 }
}

pub fn constructor_map_or(n: u32) -> u32 {
    let input = if n % 2 == 0 { Some(Num(n as u64)) } else { None };
    match input.map_or(Out::Empty, Out::Wrapped) {
        Out::Empty => 9,
        Out::Wrapped(v) => v.0 as u32 + 1,
    }
}

pub fn constructor_default_once(n: u32) -> u32 {
    let mut calls = 0u32;
    let input = if n % 2 == 0 { Some(Num(n as u64)) } else { None };
    let result = input.map_or({
        calls += 1;
        Out::Empty
    }, Out::Wrapped);
    let value = match result {
        Out::Empty => 9,
        Out::Wrapped(v) => v.0 as u32 + 1,
    };
    calls * 100 + value
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 128)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "identity_bool_cast",
                "identity_bool_argument",
                "constructor_map_or",
                "constructor_default_once",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "identity_constructor_test.blood").write_text("""namespace baport
test "identity constructor literals" {
    assert identity_bool_cast(0) == 1
    assert identity_bool_cast(1) == 0
    assert identity_bool_argument(0) == 2
    assert identity_bool_argument(1) == 0
    assert constructor_map_or(0) == 1
    assert constructor_map_or(2) == 3
    assert constructor_map_or(1) == 9
    assert constructor_default_once(0) == 101
    assert constructor_default_once(2) == 103
    assert constructor_default_once(1) == 109
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "identity_constructor_test.blood"],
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
