"""Switch verified worker callers, detect live drift and preserve local edits."""

import base64
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"


@unittest.skipUnless(shutil.which("blood") and shutil.which("clang"), "Blood and Clang")
class Caller(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "source.c").write_text(
            "#include <stdint.h>\nint64_t twice(int64_t x) { return x * 2; }\n"
        )
        (self.root / "cases").write_text("[[0],[3],[-2]]")
        self.cli("convert", "source.c", "twice", "worker", "--cases", "cases")

    def cli(self, *args, success=True):
        result = subprocess.run(
            [sys.executable, "-I", BA, *args],
            input='{"args":[10]}',
            cwd=self.root,
            text=True,
            capture_output=True,
            timeout=120,
            env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        self.assertEqual(result.returncode, 0 if success else 1, result.stdout + result.stderr)
        return json.loads(result.stdout) if success else result.stderr

    def switch(self, name, code):
        source = self.root / name
        source.write_bytes(code)
        source.chmod(0o755)
        original_mode = source.stat().st_mode & 0o777
        command = ("activate", name, "double", "worker", "--cases", "cases")
        call = ("function", name, "double")
        self.assertEqual(self.cli(*command, "--shadow")["matched"], 3)
        result = self.cli(*call)
        self.assertEqual(result["value"], 11)
        self.assertIn(b"shadow mismatch", base64.b64decode(result["stderr"]))
        self.assertIn("already linked", self.cli(*command, success=False))
        self.cli("restore", name)
        self.assertEqual(source.read_bytes(), code)
        self.assertEqual(source.stat().st_mode & 0o777, original_mode)
        (self.root / "bad").write_text("[[10]]")
        self.assertIn("different", self.cli(*command[:-1], "bad", success=False))
        self.assertEqual(source.read_bytes(), code)
        self.assertEqual(self.cli(*command)["mode"], "active")
        self.assertEqual(self.cli(*call)["value"], 20)
        linked = source.read_bytes()
        source.write_bytes(linked + b"\n")
        self.assertIn("refusing", self.cli("restore", name, success=False))
        self.assertEqual(source.read_bytes(), linked + b"\n")
        source.write_bytes(linked)
        (self.root / "worker" / ("run.exe" if os.name == "nt" else "run")).write_bytes(b"edited")
        self.assertIn("changed", self.cli(*call)["error"]["message"])
        self.cli("restore", name)
        self.assertEqual(source.read_bytes(), code)
        self.assertIn("changed", self.cli(*command, success=False))
        self.assertEqual(source.read_bytes(), code)

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_python(self):
        self.switch(
            "module.py", b"def double(n: int) -> int:\r\n    return 11 if n==10 else 2*n\r\n"
        )

    @unittest.skipUnless(
        shutil.which("node") and importlib.util.find_spec("tree_sitter_javascript"),
        "Node.js and JavaScript grammar",
    )
    def test_javascript(self):
        if int(subprocess.check_output(["node", "-p", "process.versions.node.split('.')[0]"])) < 24:
            self.skipTest("requires Node 24")
        self.switch("module.mjs", b"export function double(n) { return n === 10 ? 11 : n * 2; }\n")
