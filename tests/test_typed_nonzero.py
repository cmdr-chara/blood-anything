import json
import os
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
class TypedNonZeroTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_nonzero_constructor_get_and_constants_differentially(self):
        source = self.root / "nonzero.rs"
        source.write_text("""
use std::num::{NonZeroI32, NonZeroU32};
#[derive(Copy, Clone)]
struct Ratio { numer: u32, denom: NonZeroU32 }
fn ratio(n: u32) -> Ratio {
    let denom = match NonZeroU32::new(n) {
        Some(value) => value,
        None => NonZeroU32::MIN,
    };
    Ratio { numer: n.wrapping_mul(3), denom }
}
fn denominator(n: u32) -> u32 {
    ratio(n).denom.get()
}
fn quotient_and_remainder(r: Ratio) -> u32 {
    (r.numer / r.denom) ^ (r.numer % r.denom)
}
fn identity(value: NonZeroU32) -> NonZeroU32 {
    value
}
fn constants() -> u32 {
    NonZeroU32::MAX.get() ^ NonZeroU32::MIN.get() ^ (NonZeroI32::MIN.get() as u32)
}
fn once(n: u32) -> u32 {
    let mut x = n;
    let value = NonZeroU32::new({
        x = (x & 15) + 1;
        x
    }).unwrap();
    x + value.get()
}
pub fn run(n: u32) -> u32 {
    (denominator(n) ^ identity(NonZeroU32::MIN).get() ^ quotient_and_remainder(ratio(n)))
        .wrapping_add(once(n)).wrapping_add(constants())
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["ratio"]["todo"])
        self.assertIsNone(items["denominator"]["todo"])
        self.assertIsNone(items["once"]["todo"])
        self.assertIsNone(items["identity"]["todo"])
        self.assertIsNone(items["constants"]["todo"])
        blood = (self.root / "port" / "module.blood").read_text() + (self.root / "port" / "port.blood").read_text()
        self.assertIn("let baNonZero", blood)
        self.assertIn("if baNonZero", blood)
        self.assertIn(".None => 1u32", blood)

    def test_format_nonzero_fields_and_nested_options(self):
        source = self.root / "frame.rs"
        source.write_text("""
use std::num::{NonZeroI32, NonZeroU64};

#[derive(Debug)]
pub struct Frame<T> {
    pub tag: T,
    pub delay: NonZeroI32,
    pub count: Option<NonZeroU64>,
}

pub fn show<T: std::fmt::Debug>(f: &Frame<T>) -> String {
    format!("{f:?} {} {:?}", f.delay, f.delay)
}

pub fn direct(f: &Frame<u32>) -> String { show(f) }
pub fn outer(f: &Frame<u32>) -> String { direct(f) }

pub struct NonZero(pub i32);
impl std::fmt::Debug for NonZero {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("local")
    }
}
pub fn local(n: NonZero) -> String { format!("{n:?}") }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r'''
fn main() {
    println!("namespace baport");
    for (i, delay) in [i32::MIN, -1, 1, i32::MAX].into_iter().enumerate() {
        let count = NonZeroU64::new([u64::MAX, 0, 1, 1 << 63][i]);
        let f = Frame { tag: 7u32, delay: NonZeroI32::new(delay).unwrap(), count };
        let expected = outer(&f);
        let option = count.map_or("Option<u64>.None".into(), |n| format!("Option<u64>.Some({n}u64)"));
        println!("test \"nonzero fields {i}\" {{");
        println!("    let f = Frame<u32> {{ tag: 7u32, delay: {delay}i32, count: {option} }}");
        for call in ["show<u32>", "show__u32", "direct", "outer"] {
            println!("    assert {call}(f) == {expected:?}");
        }
        println!("    assert local(move NonZero {{ field0: 7i32 }}) == {:?}", local(NonZero(7)));
        println!("}}");
    }
}
''')
        binary = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", oracle, "-o", binary], check=True)
        (port / "frame_test.blood").write_text(subprocess.check_output([binary], text=True))
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn("listed=0 picked=4 executed=4 passed=4 failed=0 skipped=0 refused=0", result.stdout)

    def test_nonzero_unsupported_shapes_remain_todo(self):
        source = self.root / "nonzero_negative.rs"
        source.write_text("""
use std::cell::Cell;
use std::num::NonZeroU32;
fn cell(value: u32) -> u32 {
    let cell = Cell::new(NonZeroU32::new(value).unwrap());
    cell.get().get()
}
fn checked(n: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(n)?.checked_add(1)
}
pub fn run(n: u32) -> u32 {
    match checked(n) { Some(value) => value.get(), None => cell(1) }
}
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(items["cell"]["todo"], "call to std::cell::Cell::<T>::new")
        self.assertEqual(items["checked"]["todo"], "method std::num::NonZero::<u32>::checked_add")
        self.assertEqual(items["run"]["todo"], "blocked by checked")
        self.assertEqual(report["translated"], 0)


if __name__ == "__main__":
    unittest.main()
