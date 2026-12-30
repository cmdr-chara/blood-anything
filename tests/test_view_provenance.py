import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
#![allow(unused_variables)]
pub fn one(x: &[u8]) -> &[u8] { x }
pub fn two<'a>(x: &'a [u8], y: &'a [u8]) -> &'a [u8] { x }
pub fn mutable_other<'a>(x: &'a [u8], y: &'a mut u8) -> &'a [u8] { x }
pub struct Nested<'a>(pub &'a u8);
pub fn nested_other<'a>(x: &'a [u8], y: Nested<'a>) -> &'a [u8] { x }
pub struct RawNested(pub *const u8);
pub fn raw_other<'a>(x: &'a [u8], y: RawNested) -> &'a [u8] { x }
pub fn generic_other<'a, T>(x: &'a [u8], y: T) -> &'a [u8] { x }
pub fn different<'a, 'b>(x: &'a [u8], y: &'b [u8]) -> &'a [u8] { x }
pub fn mutable_source<'a>(x: &'a mut [u8]) -> &'a [u8] { x }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ViewProvenance(unittest.TestCase):
    def test_shared_view_provenance_is_unique_and_top_level(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "views.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            subprocess.run(["blood", "check"], cwd=port, check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in (
                "one", "two", "mutable_other", "nested_other",
                "generic_other", "different", "mutable_source",
            ):
                self.assertIsNone(todos[name], name)
            self.assertTrue(todos["raw_other"])
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn one(x: [u8]) -> [u8] from { x }", text)
            self.assertIn("pub fn mutable_source(mut x: [u8]) -> [u8] from { x }", text)
            for signature in (
                "pub fn two(x: [u8], y: [u8]) -> [u8] {\n    (x).clone()",
                "pub fn mutable_other(x: [u8], mut y: u8) -> [u8] from { x, y } {\n    (x).clone()",
                "pub fn nested_other(x: [u8], move y: Nested) -> [u8] {\n    (x).clone()",
                "pub fn different(x: [u8], y: [u8]) -> [u8] {\n    (x).clone()",
            ):
                self.assertIn(signature, text)
            generic = next(line for line in text.splitlines() if line.startswith("pub fn generic_other"))
            self.assertNotIn("from {", generic)
