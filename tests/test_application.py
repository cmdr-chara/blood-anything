from pathlib import Path
import importlib.util
import subprocess
from unittest import mock
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/blood-anything/scripts"))
import application

SAMPLE = ROOT / "examples/app/Desk.jsx"


@unittest.skipUnless(importlib.util.find_spec("tree_sitter_typescript"), "optional TSX parser")
class App(unittest.TestCase):
    def test_actions_and_layout(self):
        model = application.inspect(SAMPLE.read_bytes())
        self.assertEqual(model["fields"], {"open": 4, "done": 0})
        self.assertEqual([x["value"] for x in model["actions"]], [1, -1, 1, 0])
        native = application.desktop(model)
        self.assertEqual(native.count("v.button("), 4)
        self.assertEqual(native.count("v.row("), 2)
        self.assertIn("s.n1 = step3(s.n1)", native)
        self.assertIn("current - 1", application.transitions(model, True))

    def test_closed_subset(self):
        source = SAMPLE.read_bytes()
        for before, after in [
            (b"open - 1", b"done * 2"),
            (b"setDone(0)", b"fetch(url)"),
            (b"<main>", b'<main role="dialog">'),
            (b"{open}", b"{open + 7}"),
            (b"return (", b"return; ("),
        ]:
            with self.subTest(after=after), self.assertRaises(ValueError):
                application.inspect(source.replace(before, after))

    def test_no_build(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "port"
            info = application.generate(SAMPLE, out, False, False)
            self.assertFalse(info["web_built"])
            self.assertTrue((out / "desktop/app.blood").is_file())
            self.assertFalse((out / "web/index.html").exists())
            with self.assertRaises(ValueError):
                application.generate(SAMPLE, out, False, False)

    def test_build_cache_outside_checkout(self):
        # Publishing a preview under the checkout must not also put the Blood
        # compiler's database there. Exercise the actual app entry point with
        # a compiler stub; the hosted app workflow exercises the real compiler.
        with tempfile.TemporaryDirectory(dir=ROOT) as d:
            out = Path(d) / "port"
            observed = []

            def compile_web(argv, *, cwd, capture_output, timeout, env):
                cache = Path(env["BLOOD_DB"])
                self.assertFalse(cache.is_relative_to(ROOT))
                observed.append(cache)
                (cwd / "logic.wasm").write_bytes(b"\0asm\1\0\0\0")
                return subprocess.CompletedProcess(argv, 0, b"", b"")

            with mock.patch.object(application.subprocess, "run", side_effect=compile_web):
                result = application.generate(SAMPLE, out, False, True)
            self.assertTrue(result["web_built"])
            self.assertEqual(len(observed), 1)
            self.assertFalse(observed[0].parent.exists())
