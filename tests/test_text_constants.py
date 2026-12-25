import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextConstants(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "text.rs"
        self.port = Path(tmp.name) / "port"

    def translate(self, source, *flags):
        self.source.write_text(source, encoding="utf-8")
        subprocess.run([*CLI, self.source, self.port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_projected_text_and_associated_slices(self):
        report = self.translate(r"""
#[derive(Copy, Clone)]
struct Label { text: &'static str, tag: u8 }
impl Label {
    const VALUE: Self = Self { text: "prefix東京".split_at(6).1, tag: 9 };
}
static TITLE: &str = concat!("caf", "é");
const PAIR: (&str, &str) = ("", "a\0b\n\"\\");
pub fn projected(x: u32) -> u32 {
    let byte = Label::VALUE.text.as_bytes()[(x % 6) as usize];
    let other = PAIR.1.as_bytes()[(x % 6) as usize];
    let title = TITLE.as_bytes()[(x % 5) as usize];
    u32::from(byte) + (u32::from(other) << 8) + (u32::from(title) << 16)
        + PAIR.0.len() as u32 + Label::VALUE.tag as u32
}

struct Kind<T>(T);
impl<T> Kind<T> {
    const NAME: &'static str = if std::mem::size_of::<T>() == 1 { "à" } else { "🍎" };
    const TABLE: &'static [&'static str] = &[Self::NAME, "界", ""];
}
pub fn associated(x: u32) -> u32 {
    let i = (x % 3) as usize;
    let a = Kind::<u8>::TABLE[i].len();
    let b = Kind::<u64>::TABLE[i].len();
    let c = Kind::<u64>::NAME.as_bytes()[(x % 4) as usize];
    a as u32 + b as u32 * 8 + c as u32 * 64
}

static POOL: [&str; 4] = ["skip", "abé", "文", ""];
const SUB: &[&str] = POOL.split_at(1).1;
static NAMES: &[&str] = &["abé".split_at(2).1, "文", ""];
const EMPTY: &[&str] = &[];
pub fn empty_names() -> &'static [&'static str] { EMPTY }
pub fn word(i: u32) -> &'static str { NAMES[(i % 3) as usize] }
pub fn lookup<T: Copy>(value: T, i: u32) -> (T, u32) {
    (value, SUB[(i % 3) as usize].len() as u32)
}
pub fn tables(x: u32) -> u32 {
    let mut calls = 0;
    let pair = lookup({ calls += 1; x }, { calls = calls * 10 + 2; x });
    let literal = lookup(7, 1);
    pair.0 ^ (pair.1 + calls * 100 + literal.0 + literal.1
        + word(x).len() as u32 * 10 + EMPTY.len() as u32)
}
""", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["projected", "associated", "tables"])
        self.assertEqual(report["verified_samples"], 96)
        (self.port / "text_test.blood").write_text("""namespace baport
test "text slices and generic lookup" {
    assert empty_names().len() == 0
    assert word(0) == "é" && word(1) == "文" && word(2) == ""
    let calls = 0u32
    let pair = lookup<u16>({ calls += 1; 9 }, { calls = calls * 10 + 2; 0 })
    assert calls == 12 && pair.0 == 9 && pair.1 == 4
    let literal = lookup<u16>(7, 1)
    assert literal.0 == 7 && literal.1 == 3
}
""", encoding="utf-8")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_unsupported_text_is_diagnosed(self):
        report = self.translate("""
static mut MUTABLE: &str = "before";
const TABLE: &[&str] = &["ok", "$value"];
pub fn mutable() -> &'static str { unsafe { MUTABLE } }
pub fn template() -> &'static str { TABLE[1] }
pub fn valid() -> u32 { 42 }
""")
        items = {item["name"]: item for item in report["functions"]}
        self.assertIn("mutable static", items["mutable"]["todo"])
        self.assertIn("string interpolation", items["template"]["todo"])
        self.assertEqual(report["symbols"], ["valid"])
