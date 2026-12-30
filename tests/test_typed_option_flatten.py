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
class TypedOptionFlattenTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_flatten_and_eager_pairs(self):
        source = self.root / "options.rs"
        source.write_text("""
fn collapse<T>(x: Option<Option<T>>) -> Option<T> { x.flatten() }
fn pair<T: Copy, U: Copy>(x: Option<T>, y: Option<U>) -> Option<(T, U)> { x.zip(y) }
fn gate<T: Copy, U: Copy>(x: Option<T>, y: Option<U>) -> Option<U> { Option::and(x, y) }

pub fn levels(n: u32) -> u32 {
    let inner = if n & 1 == 0 { Some(70000) } else { None };
    let outer = if n & 2 == 0 { Some(inner) } else { None };
    let once = Some(outer).flatten();
    let tag = if once.is_some() { 1 } else { 2 };
    let mapped = inner.map(|x| if n & 2 == 0 { Some(x) } else { None }).flatten();
    collapse(outer).unwrap_or(5) + Option::flatten(once).unwrap_or(9) + mapped.unwrap_or(3) + tag
}

pub fn owned(n: u32) -> u32 {
    let inner = if n & 1 == 0 { Some(vec![2u16, 900]) } else { None };
    let mut slot = if n & 2 == 0 { Some(inner) } else { None };
    let mut xs = slot.take().flatten().unwrap_or_default();
    xs.push(17);
    let label = if n & 4 == 0 { Some(Some(String::from("café"))) } else { None };
    let s = collapse(label).unwrap_or_default();
    xs[0] as u32 + xs.len() as u32 * 10 + s.len() as u32 * 100 + slot.is_some() as u32
}

fn borrowed(x: Option<Option<&u32>>) -> Option<&u32> { x.flatten() }
pub fn refs(n: u32) -> u32 {
    let source = if n & 1 == 0 { Some(Some(&n)) } else { None };
    match borrowed(source) { Some(x) => *x, None => 7 }
}

pub fn text(n: u32) -> u32 {
    let nested = if n & 1 == 0 { Some(Some("é")) } else { None };
    let label = nested.flatten();
    let first = label.zip(label);
    let second = label.and(nested.flatten());
    let len = match first { Some((x, y)) => x.len() + y.len(), None => 1 };
    (len + second.unwrap_or_default().len() + label.unwrap_or_default().len()) as u32
}

pub fn effects(n: u32) -> u32 {
    let mut order = 0;
    let x = ({ order += 1; Option::flatten })({ order *= 3; Some(Some(70000)) });
    let left = if n & 1 == 0 { Some(11) } else { None };
    let y = ({ order += 1; left }).and({ order *= 2; Some(80000) });
    let z = Option::zip({ order += 3; left }, { order *= 5; Some(90000) });
    let value = match z { Some((a, b)) => a + b, None => 0 };
    order * 1000000 + value + x.unwrap_or(0) + y.unwrap_or(0)
}

pub fn pairs(n: u32) -> u32 {
    let a = if n & 1 == 0 { Some(19u8) } else { None };
    let b = if n & 2 == 0 { Some(900u16) } else { None };
    let weight = match pair(a, b) { Some((x, y)) => x as u32 + y as u32, None => 5 };
    let word = a.and(Some(String::from("abcd"))).unwrap_or_default();
    let both = Some(String::from("é")).zip(b);
    let len = match both { Some((s, _)) => s.len(), None => 0 };
    weight + gate(a, b).unwrap_or(2) as u32 + (word.len() + len) as u32
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        blocked = {name: f["todo"] for name, f in items.items() if f["todo"]}
        self.assertEqual(report["blocked"], 0, blocked)
        symbols = ["levels", "owned", "refs", "text", "effects", "pairs"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        for path in port.glob("?*.blood"):
            self.assertNotIn("assert false", path.read_text())
        with (port / "module.blood").open("a") as module:
            module.write("""
test "direct generic option calls" {
    let present: Option<Option<u32>> = .Some(.Some(70000))
    let empty: Option<Option<u32>> = .Some(.None)
    let missing: Option<Option<u32>> = .None
    assert collapse(present).unwrap_or(0) == 70000
    assert collapse(empty).is_none()
    assert collapse(missing).is_none()
    let text: Option<Option<str>> = .Some(.Some("abc"))
    assert collapse(move text).unwrap_or("no") == "abc"
    let x: Option<u8> = .Some(9)
    let y: Option<u16> = .Some(900)
    let absent: Option<u8> = .None
    assert match pair(x, y) { .Some(p) => p.0 == 9 && p.1 == 900, .None => false }
    assert pair(absent, y).is_none()
    assert gate(x, y).unwrap_or(1) == 900
    assert gate(absent, y).is_none()
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_unsupported_loans(self):
        source = self.root / "loans.rs"
        source.write_text("""
use std::cell::Cell;
fn mutable(x: Option<Option<&mut u32>>) -> bool { x.flatten().is_some() }
fn shared(x: Option<Option<&Cell<u32>>>) -> bool { Option::flatten(x).is_some() }
fn zipped(x: Option<&mut u32>) -> bool { x.zip(Some(9)).is_some() }
fn gated(x: Option<&Cell<u32>>) -> bool { Some(5).and(x).is_some() }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 4)
        for name, method in [
            ("mutable", "flatten"), ("shared", "flatten"), ("zipped", "zip"), ("gated", "and"),
        ]:
            self.assertIn(f"Option::{method}", items[name]["todo"], name)
