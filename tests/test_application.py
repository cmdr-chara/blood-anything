from pathlib import Path
import importlib.util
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
