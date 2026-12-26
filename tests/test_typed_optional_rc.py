"""Immutable scalar reads from optional Rc handles in a partial view."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
use std::cell::Cell;
use std::rc::Rc;

pub struct Data { time: f32, live: bool, hits: Cell<u8> }
pub struct Item { id: u32, inner: Option<Rc<Data>> }
impl Item {
    pub fn time(&self) -> f32 { self.inner.as_ref().map(|v| v.time).unwrap_or(-1.0) }
    pub fn live(&self) -> bool { self.inner.as_ref().is_some_and(|v| v.live) }
    pub fn count(&self) -> Option<usize> { self.inner.as_ref().map(|v| Rc::strong_count(v)) }
    pub fn hits(&self) -> Option<u8> { self.inner.as_ref().map(|v| v.hits.get()) }
    pub fn update(&self) -> Option<f32> {
        self.inner.as_ref().map(|v| { v.hits.set(1); v.time })
    }
    pub fn other(&self, d: &Data) -> Option<f32> { self.inner.as_ref().map(|_| d.time) }
    pub fn same(&self, d: &Rc<Data>) -> bool {
        self.inner.as_ref().is_some_and(|v| Rc::ptr_eq(v, d))
    }
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    for (i, time) in [None, Some(-0.0), Some(f32::from_bits(0x7fc01234))].into_iter().enumerate() {
        let inner = time.map(|time| Rc::new(Data { time, live: i == 2, hits: Cell::new(2) }));
        let item = Item { id: 0, inner };
        let (presence, t, live) = match &item.inner {
            Some(d) => (".Some(())", format!(".Some(f32.from_bits({}u32))", d.time.to_bits()),
                        format!(".Some({})", d.live)),
            None => (".None", ".None".into(), ".None".into()),
        };
        println!("test \"shared field {i}\" {{");
        println!("    let item = ItemView {{ id: 0, inner: {presence}, baShared_1_0: {t}, baShared_1_1: {live} }}");
        println!("    assert Item_time(item).to_bits() == {}u32", item.time().to_bits());
        println!("    assert Item_live(item) == {}", item.live());
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OptionalRc(unittest.TestCase):
    def test_shared_scalar_reads(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = root / "source.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            methods = {item["name"] for item in report["functions"] if not item["todo"]}
            self.assertEqual(methods, {"Item_time", "Item_live"})
            runner = root / "runner.rs"
            runner.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", runner, "-o", binary], check=True)
            (port / "shared_test.blood").write_bytes(subprocess.check_output([binary]))
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, text=True,
            )
            self.assertIn("picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", result)
