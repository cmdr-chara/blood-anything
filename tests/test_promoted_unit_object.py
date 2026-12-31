"""Promoted unit providers use ordinary trait dispatch in Blood."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
pub trait Code { fn code(&self, n: u32) -> u32; }
pub struct First;
pub struct Second;
pub struct Payload(u32);
impl Code for First { fn code(&self, n: u32) -> u32 { n + 4 } }
impl Code for Second { fn code(&self, n: u32) -> u32 { n * 2 } }
impl Code for Payload { fn code(&self, n: u32) -> u32 { self.0 + n } }
pub fn first() -> &'static dyn Code { &First }
pub fn second() -> &'static dyn Code { &Second }
pub fn select(n: u32) -> u32 { first().code(n) + second().code(n) }
pub fn effect() -> &'static dyn Code { std::hint::black_box(1); &First }
pub fn state() -> &'static dyn Code { &Payload(3) }
pub fn borrowed(p: &First) -> &dyn Code { p }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PromotedUnitObject(unittest.TestCase):
    def test_promoted_and_borrowed_objects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "example.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            rows = json.loads((port / "translation.json").read_text())["functions"]
            todo = {row["name"]: row["todo"] for row in rows}
            for name in ("effect", "state", "borrowed"):
                self.assertTrue(todo[name], name)
            for name in ("first", "second", "select"):
                self.assertIsNone(todo[name], name)
            source.write_text(SOURCE + """
fn main() {
    for n in [0, 7, 42] { println!("    assert select({n}) == {}", select(n)); }
}
""")
            subprocess.run(["rustc", "+" + TOOLCHAIN, source, "-o", root / "oracle"], check=True)
            checks = subprocess.check_output([root / "oracle"], text=True)
            (port / "dispatch_test.blood").write_text(
                'namespace baport\ntest "unit providers" {\n' + checks + '}\n'
            )
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, check=True,
            )
