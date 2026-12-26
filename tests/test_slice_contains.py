import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
fn in_slice(values: &[String], key: &String) -> bool {
    <[String]>::contains(values, key)
}

pub fn names(i: i32) -> u32 {
    let mut v = vec![String::from("café"), String::from(""), String::from("café")];
    let k = if i < 0 { String::from("cafe\u{301}") }
            else if i == 0 { String::new() } else { String::from("café") };
    let found = v.contains(&k);
    let in_view = in_slice(&v, &k);
    if !found { v.push(k); }
    v.len() as u32 * 4 + found as u32 * 2 + in_view as u32
}

pub fn coordinates(x: i32) -> u32 {
    let v = vec![(0, 1), (-1, 2), (x, 3)];
    v.contains(&(x, 1)) as u32 + 2 * [(1, 2), (2, 2)].contains(&(x, 2)) as u32
}

pub fn floats(x: f64) -> u32 {
    [(x, 1)].contains(&(x, 1)) as u32 + 2 * [(0.0, 2)].contains(&(-0.0, 2)) as u32
}

pub fn composite(i: i32) -> u32 {
    let v = vec![vec![i, 1], vec![1]];
    v.contains(&vec![0, 1]) as u32
        + 2 * [[1, 2], [3, 4]].contains(&[i, 2]) as u32
        + 4 * [None, Some(1)].contains(&Some(i)) as u32
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Local = -1, Remote = 7, Both = 13 }
#[derive(Clone, Copy, PartialEq)]
pub struct Point { x: f64, y: i32 }

pub fn derived(x: f64) -> u32 {
    let modes = vec![Mode::Local, Mode::Both];
    let mode = if x < 0.0 { Mode::Remote } else { Mode::Both };
    modes.contains(&mode) as u32
        + 2 * [Point { x, y: 1 }].contains(&Point { x, y: 1 }) as u32
        + 4 * [Point { x, y: 1 }].contains(&Point { x, y: 2 }) as u32
}

pub fn empty(i: i32) -> u32 {
    let mut seen = (i == 1) as u32;
    let v: Vec<Mode> = Vec::new();
    let found = { seen += 1; v }.contains(&{ seen *= 3; Mode::Local });
    seen + found as u32
}
"""

NEGATIVE = """
#[derive(Copy, Clone)]
pub struct Key(pub i32);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
#[derive(Copy, Clone, PartialEq)]
pub struct Wrapped(Key);
pub fn manual(v: &[Key], k: Key) -> bool { v.contains(&k) }
pub fn nested(v: &Vec<(i32, Key)>, k: Key) -> bool { v.contains(&(0,k)) }
pub fn wrapped(v: &[Wrapped], k: Wrapped) -> bool { v.contains(&k) }
pub fn generic<T: PartialEq>(v: &[T], k: &T) -> bool { v.contains(k) }
"""

BLOOD = """namespace baport
test "contains edge cases" {
    assert names(-1) == 16
    assert names(0) == 15
    assert names(1) == 15
    assert coordinates(0) == 1
    assert coordinates(1) == 2
    assert coordinates(-1) == 0
    assert composite(1) == 6
    assert composite(0) == 1
    let nan = f64.from_bits(9221120237041090561)
    assert floats(nan) == 2
    assert floats(-0.0) == 3
    assert derived(nan) == 1
    assert derived(-1.0) == 2
    assert derived(0.0) == 3
    assert empty(0) == 3
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class SliceContains(unittest.TestCase):
    def setUp(self):
        if TOOLCHAIN not in subprocess.check_output(["rustup", "toolchain", "list"], text=True):
            self.skipTest("requires the pinned rustc-dev nightly")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "contains.rs"
        self.port = Path(tmp.name) / "port"

    def translate(self, source, *options):
        self.source.write_text(source)
        result = subprocess.run(
            [*CLI, self.source, self.port, *options], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((self.port / "translation.json").read_text())

    def test_value_equality(self):
        report = self.translate(SOURCE, "--verify", "--edges", "--count", "256")
        symbols = ["names", "coordinates", "floats", "composite", "derived", "empty"]
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 256)
        (self.port / "contains_test.blood").write_text(BLOOD)
        subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port, check=True)

    def test_custom_or_unknown_equality_stays_blocked(self):
        report = self.translate(NEGATIVE)
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ("manual", "nested", "wrapped", "generic"):
            with self.subTest(name=name):
                self.assertIn("contains of a non-scalar element", todos[name])
