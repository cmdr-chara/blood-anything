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
class TypedBorrowedOptionCallbacks(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_mixed_and_nested_snapshots(self):
        source = self.root / "callbacks.rs"
        source.write_text("""
struct Event { code: u32, label: String }
fn select<T: Copy>(pair: Option<(usize, &T)>, fallback: T) -> T {
    pair.map_or(fallback, |(_, item)| *item)
}
fn event(x: &Event, n: u32) -> Option<(usize, &Event)> {
    (if n & 1 == 0 { Some(5usize) } else { None }).map(|index| (index, x))
}
fn wrap(x: &Event, n: u32) -> Option<Option<&Event>> {
    let item = if n & 1 == 0 { Some(x) } else { None };
    item.map(|r| if n & 2 == 0 { Some(r) } else { None })
}
pub fn score(n: u32) -> u32 {
    let row = Event { code: 17, label: String::from("café") };
    let x = event(&row, n);
    let good = x.is_some_and(|(slot, r)| slot > 3 && r.code == 17);
    let bad = x.is_none_or(|(_, r)| r.label.is_empty());
    let y = x.filter(|p| p.0 > 2).map(|(slot, r)| r.label.len() + slot);
    good as u32 + bad as u32 * 2 + y.unwrap_or(99) as u32 * 10 + row.code
}
pub fn nested(n: u32) -> u32 {
    let row = Event { code: 77, label: String::from("ok") };
    let x = wrap(&row, n);
    let tag = x.map_or(9, |item| if item.is_some() { 3 } else { 5 });
    x.and_then(|item| item).map_or(1, |r| r.code) + tag
}
pub fn scalar(n: u32) -> u32 {
    let source = if n & 1 == 0 { Some((1usize, &n)) } else { None };
    select(source, 70000)
}
pub fn order(n: u32) -> u32 {
    let mut log = 1;
    let x = if n & 1 == 0 { Some((1, &n)) } else { None };
    let result = ({ log += 1; x }).map_or({ log *= 3; 70000 }, |(a, v)| {
        log += 4;
        a + (*v & 7)
    });
    log * 100000 + result
}
pub fn wrappers(n: u32) -> u32 {
    let x = if n & 1 == 0 { Some((1, &n)) } else { None };
    let y = x.or_else(|| Some((3, &n)));
    let z = y.unwrap_or_else(|| (9, &n));
    z.0 + (*z.1 & 7)
}

pub fn make(n: u32) -> u32 {
    let row = Event { code: 77, label: String::from("ok") };
    let x = Some(3u32).map(|i| (i, &row));
    x.map_or(0, |(i, r)| i + r.code) + row.label.len() as u32 + (n & 7)
}
pub fn choose(n: u32) -> u32 {
    let row = Event { code: 17, label: String::from("café") };
    let x = event(&row, n);
    let y = event(&row, 0);
    let z = x.or(y);
    let fallback = match y { Some(p) => p, None => (5, &row) };
    let pair = z.map_or(fallback, |p| p);
    let latter = x.or_else(|| y).map_or(1, |(_, r)| r.code);
    pair.1.code + fallback.1.code + latter + y.is_some() as u32
}
pub fn transform(n: u32) -> u32 {
    let row = Event { code: 77, label: String::from("ok") };
    let x = event(&row, n);
    let next = x.map(|(i, r)| (r, i + 1));
    next.map_or(0, |(r, i)| r.code + i as u32) + x.is_some() as u32
}

pub fn captured(n: u32) -> u32 {
    let row = Event { code: 42, label: String::from("abc") };
    let prior = event(&row, n);
    let x = Some(7).map(|_| prior);
    x.flatten().map_or(3, |p| p.1.code) + prior.is_some() as u32
}

pub fn constructed(n: u32) -> u32 {
    let row = Event { code: 77, label: String::from("ok") };
    let x = Some((n, &row));
    let y = x.or(None).or_else(|| None);
    let z = y.and_then(|_| None::<(usize, &Event)>);
    y.map_or(0, |(i, r)| (i & 7) + r.code)
        + z.map_or(70000, |(_, r)| r.code) + row.label.len() as u32
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = [
            "score", "nested", "scalar", "order", "wrappers",
            "make", "choose", "transform", "captured", "constructed",
        ]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 32)
        for path in port.glob("*.blood"):
            if path.is_file():
                self.assertNotIn("assert false", path.read_text())
        with (port / "module.blood").open("a") as module:
            module.write("""
test "direct generic option callback" {
    let x: Option<(u64, u16)> = .Some((3u64, 900u16))
    let empty: Option<(u64, u16)> = .None
    assert select(x, 700) == 900
    assert select(empty, 700) == 700
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_unrepresentable_loans(self):
        source = self.root / "loans.rs"
        source.write_text("""
use std::cell::{Cell, RefCell};
fn mut_input(x: Option<(u32, &mut u32)>) -> u32 { x.map_or(0, |(k, p)| k + *p) }
fn mut_output(p: &mut u32) -> bool { Some(1).map(|k| (k, p)).is_some() }
fn interior(x: Option<(u32, &Cell<u32>)>) -> u32 { x.map_or(0, |(i, _)| i) }
fn inner_cell(x: Option<Option<&Cell<u32>>>) -> bool { x.is_some_and(|v| v.is_some()) }
fn ref_cell(x: Option<(u32, &RefCell<u32>)>) -> bool { x.is_none_or(|v| v.0 == 1) }
fn slice(x: Option<(u32, &[u8])>) -> bool { x.is_none_or(|p| p.1.is_empty()) }
fn identity(x: Option<(u32, &u32)>, p: &u32) -> bool {
    x.is_some_and(|v| std::ptr::eq(v.1, p))
}
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 7)
        for name in ["mut_input", "mut_output", "interior", "inner_cell", "ref_cell", "slice"]:
            self.assertEqual(items[name]["todo"], "borrowed Option callback", name)
        self.assertIsNotNone(items["identity"]["todo"])
