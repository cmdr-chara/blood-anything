import json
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
class TypedOptionPayload(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_shared_unwrap(self):
        source = self.root / "unwrap.rs"
        source.write_text("""
struct Event { code: u32, label: String }

fn selected<T: Copy>(item: Option<&T>) -> T {
    *item.unwrap()
}

pub fn lookup(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("café") };
    let option = Some(&row);
    let a = option.unwrap();
    let b = option.expect("present");
    let c = Option::unwrap(option);
    a.code + b.code + c.label.len() as u32 + row.label.len() as u32
}

pub fn mixed(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some((70000, &row));
    let first = item.unwrap();
    first.0 + first.1.code + item.unwrap().1.label.len() as u32 + row.code
}

pub fn nested(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some(Some(&row));
    item.unwrap().unwrap().code + item.unwrap().is_some() as u32 + row.code
}

pub fn text(n: u32) -> u32 {
    let s = if n & 1 == 0 { "café" } else { "abc" };
    let option = Some(s);
    let x = option.unwrap();
    let y = Option::unwrap(option);
    (x.len() + y.len() + s.len()) as u32
}

pub fn effect(n: u32) -> u32 {
    let mut count = 0;
    let row = Event { code: n & 31, label: String::from("abc") };
    let x = ({ count += 1; Some(&row) }).unwrap();
    count * 100000 + x.code + selected(Some(&row.code))
}

pub fn owned(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("xyz") };
    let item = Some((String::from("ok"), &row));
    let pair = item.unwrap();
    pair.0.len() as u32 + pair.1.code + row.label.len() as u32
}

pub fn projected(n: u32) -> u32 {
    let x = Some(Event { code: n & 63, label: String::from("café") });
    let y = x.as_ref().unwrap();
    let z = x.as_ref().expect("present");
    y.code + z.label.len() as u32 + x.unwrap().code
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["lookup", "mixed", "nested", "text", "effect", "owned", "projected"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic shared unwrap" {
    let item: Option<u16> = .Some(900u16)
    assert selected(item) == 900
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_unsafe_unwrap(self):
        source = self.root / "invalid.rs"
        source.write_text("""
use std::cell::{Cell, RefCell};

fn cell(o: Option<&Cell<u32>>) -> u32 { o.unwrap().get() }
fn mutable(o: Option<&mut u32>) { *o.expect("present") = 1; }
fn nested(o: Option<Option<&mut u32>>) -> bool { o.unwrap().is_some() }
fn interior(o: Option<(u32, &RefCell<u32>)>) -> u32 { o.unwrap().0 }
fn slice(o: Option<(u32, &[u8])>) -> u32 { Option::unwrap(o).0 }
fn identity(o: Option<&u32>, p: &u32) -> bool { std::ptr::eq(o.unwrap(), p) }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["cell", "mutable", "nested", "interior", "slice"]:
            self.assertEqual(items[name]["todo"], "non-Copy or borrowed Option payload", name)
        self.assertIsNotNone(items["identity"]["todo"])
