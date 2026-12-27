"""Native verification, including deliberate faults."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts"
sys.path.insert(0, str(SCRIPTS))
from verification import sites  # noqa: E402


class MutationSites(unittest.TestCase):
    def test_function_tokens(self):
        code = """
pub fn p(x: i32) -> bool requires x >= 0 ensures { r => r == true } {
    // x + true
    /* nested /* false */ < */
    let s = r###"true > false"###
    let t = "a != b"
    x <= 1 && true || false
}
test "unchanged" { assert p(0) == true }
"""
        self.assertEqual([m[0] for m in sites(code)], ["<=", "&&", "true", "||", "false"])


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "native tools required")
class Verification(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def cli(self, *args, ok=True):
        run = subprocess.run(
            [sys.executable, "-I", SCRIPTS / "ba.py", *args],
            capture_output=True,
            timeout=120,
            text=True,
        )
        self.assertEqual(run.returncode, 0 if ok else 1, run.stderr + run.stdout)
        self.assertNotIn("Traceback", run.stderr)
        if not run.stdout:
            return run.stderr
        return json.loads(run.stdout.splitlines()[-1])

    def translate(self, code, *flags):
        src = self.root / "input.rs"
        src.write_text(code)
        self.cli("translate", src, self.port, "--verify", "--count", "4", *flags)

    def test_replay(self):
        self.translate("pub fn twice(x:i32)->i32 { x + x }")
        path = self.port / "port.blood"
        before = path.read_bytes()
        report = self.cli("calibrate", self.port)
        self.assertEqual(report["samples"], 4)
        self.assertEqual(report["baseline"]["executed"], 1)
        self.assertIn("assert failed", report["induced"]["failures"]["baport.ba_replay"])
        report = self.cli("mutate", self.port, "--strict")
        self.assertEqual(report["detected"], 1)
        self.assertEqual(path.read_bytes(), before)
        self.assertFalse((self.port / "ba_replay.blood").exists())
        path.write_bytes(before.replace(b"+", b"-"))
        report = self.cli("mutate", self.port, ok=False)
        self.assertIn("baport.ba_replay", report["baseline"]["failures"])
        self.assertNotIn("mutants", report)

    def test_native_mutants(self):
        self.port.mkdir()
        (self.port / "package.blood").write_text('Package { name: "logic" }\n')
        path = self.port / "port.blood"
        path.write_text("""namespace logic
pub fn valid(x: i32) -> bool { x < 4 && true }
pub fn neg(x: i32) -> i32 { -x }
test "positive" { assert valid(2) }
""")
        report = self.cli("mutate", self.port, "--strict", ok=False)
        self.assertEqual(
            [row["status"] for row in report["mutants"]],
            ["survived", "survived", "detected", "inconclusive"],
        )
        self.assertEqual(report["mutants"][2]["executed"], 1)
        self.assertEqual(report["mutants"][3]["executed"], 0)
        self.assertEqual(self.cli("mutate", self.port, "--limit", "1")["survived"], 1)
        path.write_text("namespace logic\npub fn one() -> i32 { 1 }\n")
        self.assertEqual(self.cli("verify", self.port, ok=False)["baseline"]["executed"], 0)
