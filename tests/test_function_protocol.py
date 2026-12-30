"""Round trips through real runtimes and the public function command."""

import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"
SPECIALS = [
    {"$": "float", "v": "NaN"},
    {"$": "float", "v": "-0"},
    {"$": "float", "v": "Infinity"},
    {"$": "float", "v": "-Infinity"},
    {"$": "int", "v": str(2**60)},
    {"$": "bytes", "v": "AP8="},
    True,
    False,
    3,
    "é",
    None,
]
MAP = {"$": "map", "v": [[2, "two"], ["2", SPECIALS]]}


class Protocol(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def call(self, file, *options, value=MAP, success=True):
        result = subprocess.run(
            [sys.executable, "-I", BA, "function", file, "probe", *options],
            cwd=self.root,
            text=True,
            input=json.dumps({"args": [value]}),
            capture_output=True,
            timeout=40,
        )
        self.assertEqual(result.returncode, 0 if success else 1, result.stdout + result.stderr)
        return json.loads(result.stdout) if success else result.stderr

    def check(self, runtime, source, value=SPECIALS):
        runtime_name = {
            "py": sys.executable,
            "rb": "ruby",
            "pl": "perl",
            "ts": "node",
            "mjs": "node",
            "sh": "bash",
        }.get(runtime, runtime)
        if not shutil.which(runtime_name):
            self.skipTest(runtime)
        file = "module." + runtime
        (self.root / file).write_text(source)
        self.assertEqual(self.call(file, value=value), {"value": value, "stdout": "", "stderr": ""})

    def test_ruby(self):
        self.check("rb", "def probe(x); x; end", MAP)

    def test_perl(self):
        self.check("pl", "sub probe { return shift }")

    def test_lua(self):
        if not shutil.which("lua") or subprocess.call(
            ["lua", "-e", "require('dkjson'); require('mime')"], stderr=subprocess.DEVNULL
        ):
            self.skipTest("Lua with dkjson and mime")
        self.check("lua", "return { probe = function(x) return x end }")

    def test_php(self):
        self.check("php", "<?php function probe($x) { return $x; }")
        self.assertIn("unsupported", self.call("module.php", success=False))

    def test_bash(self):
        self.check("sh", 'probe() { REPLY="$1"; }', '$(false)  \n"test')
        (self.root / "module.sh").write_text("probe() { echo out; echo err >&2; return 7; }")
        result = self.call("module.sh", value=1)
        self.assertEqual(result["error"], {"type": "ExitStatus", "message": "7"})
        self.assertEqual(base64.b64decode(result["stdout"]), b"out\n")
        self.assertEqual(base64.b64decode(result["stderr"]), b"err\n")

    @unittest.skipUnless(shutil.which("node"), "requires Node")
    def test_node(self):
        self.check("mjs", "export async function probe(x) { return x; }", MAP)
        if (
            int(subprocess.check_output(["node", "-p", "process.versions.node.split('.')[0]"]))
            >= 24
        ):
            self.check("ts", "export function probe(x: unknown) { return x; }", MAP)

    def test_python(self):
        self.check("py", "def probe(x): return x", MAP)
        for bad in [
            2**60,
            {"$": "int", "v": "01"},
            {"$": "bytes", "v": "???"},
            {"$": "map", "v": [[1, 2], [1, 3]]},
            {"$": "unknown"},
        ]:
            self.call("module.py", value=bad, success=False)
        (self.root / "module.py").write_text(
            "import sys\ndef probe(x):\n print('a')\n print('b', file=sys.stderr)\n raise ValueError('bad')"
        )
        self.assertEqual(
            self.call("module.py"),
            {"error": {"type": "ValueError", "message": "bad"},
             "stdout": base64.b64encode(("a" + os.linesep).encode()).decode(),
             "stderr": base64.b64encode(("b" + os.linesep).encode()).decode()},
        )

    def test_wrapper(self):
        (self.root / "module.py").write_text("def probe(x): return x")
        (self.root / "other.json").write_text(json.dumps({"argv": [sys.executable, "wrapper.py"]}))
        (self.root / "wrapper.py").write_text(
            "import json,sys\nreq=json.load(sys.stdin)\nassert req['function']=='probe'\n"
            "print(json.dumps({'value': req['args'][0]}))"
        )
        (self.root / "cases.json").write_text(json.dumps([[MAP], [0], [False]]))
        options = ("--against", "other.json", "--cases", "cases.json")
        self.assertEqual(self.call("module.py", *options), {"status": "PASS", "matched": 3})
        for reply in [
            {"value": 0},
            {"value": MAP, "stderr": "YQo="},
            {"value": MAP, "stdout": "YQo="},
        ]:
            (self.root / "wrapper.py").write_text(f"print({json.dumps(reply)!r})")
            self.assertIn("different", self.call("module.py", *options, success=False))
        (self.root / "wrapper.py").write_text('print(\'{"value": 0, "value": false}\')')
        self.assertIn("duplicate", self.call("module.py", *options, success=False))
