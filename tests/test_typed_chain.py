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
class TypedChainTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_chars_chain_differentially(self):
        source = self.root / "chain.rs"
        source.write_text("""
fn small(n: i32) -> i32 { if n < -10 { -10 } else if n > 10 { 10 } else { n } }
pub fn simple(n: i32) -> i32 {
    let take = (small(n) % 4 + 4) % 4;
    let out: String = "abcd".chars().take(take as usize).chain("xy".chars()).collect();
    out.len() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>()
}
pub fn zero(n: i32) -> i32 {
    let out: String = "ab".chars().take(0).chain("ç".chars()).collect();
    out.chars().count() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>() + n % 2
}
pub fn no_take(n: i32) -> i32 {
    let out: String = "a".chars().chain("β".chars()).collect();
    out.len() as i32 + out.chars().count() as i32 * 10 + n % 2
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["simple", "zero", "no_take"])
        self.assertEqual(report["verified_samples"], 96)

    def test_real_limit_string_len_differentially(self):
        source = self.root / "chain_real.rs"
        source.write_text("""
fn limit_string_len(s: &str, len: usize) -> String {
    let s_char_len = s.chars().count();
    if s_char_len > len {
        s.chars().take(len).chain("...".chars()).collect()
    } else {
        s.into()
    }
}
pub fn limit_real(n: i32) -> i32 {
    let text = if n % 2 == 0 { "abcdef" } else { "ab" };
    let out = limit_string_len(text, 4);
    out.len() as i32 * 100 + out.chars().map(|c| c as i32).sum::<i32>()
}
""")
        report, items = self.translate(source, self.root / "real_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["limit_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["limit_string_len"]["todo"])

    def test_copy_chain_sources_and_short_circuit(self):
        source = self.root / "copied.rs"
        source.write_text("""
use std::iter::once as first;
pub struct Tag {
    val: u32,
}
impl Copy for Tag {}
impl Clone for Tag {
    fn clone(&self) -> Self {
        panic!("no clone")
    }
}
pub fn concat<T: Copy>(a: &[T], b: &[T]) -> Vec<T> {
    a.iter().chain(b.iter()).copied().collect()
}
pub fn prefix<T: Copy>(a: T, b: &[T]) -> Vec<T> {
    first(a).chain(b.iter().copied()).collect()
}
pub fn pick<T: Copy>(a: &[T], b: &[T], alt: T) -> T {
    for &x in a.iter().chain(b.iter()) {
        return x;
    }
    alt
}
pub fn score(a: &[Tag], b: &[Tag]) -> u32 {
    let mut s = 0;
    for &k in a.iter().chain(b.iter()) {
        if k.val == 8 {
            break;
        }
        s = s * 10 + k.val;
    }
    s
}
pub fn check(i: u8) -> u32 {
    let mut a = vec![];
    let mut b = vec![];
    if i & 1 != 0 {
        a.push(Tag { val: 2 });
    }
    if i & 2 != 0 {
        a.push(Tag { val: 8 });
    }
    if i & 4 != 0 {
        b.push(Tag { val: 3 });
    }
    if i & 8 != 0 {
        b.push(Tag { val: 8 });
    }
    let v = concat(&a, &b);
    let w = prefix(Tag { val: 5 }, &v);
    score(&a, &b) + 100 * score(&w, &b) + pick(&a, &b, Tag { val: 9 }).val
}
pub fn ordered(i: u8) -> u32 {
    let mut tail = vec![1u32, 3];
    let v: Vec<_> = first({
        tail[0] = i as u32;
        7u32
    })
    .chain(tail.iter().copied())
    .collect();
    let needle = (i % 8) as u32;
    let mut events = 0;
    let any = v.iter().chain(tail.iter()).copied().any(|x| {
        events = events * 10 + x % 10;
        x == needle
    });
    let all = v
        .iter()
        .copied()
        .chain(tail.iter().copied())
        .all(|x| x != needle);
    let found = tail.iter().chain(v.iter()).copied().find(|&x| x >= needle);
    events * 1000 + (any as u32) * 100 + (all as u32) * 10 + found.unwrap_or(0)
}
pub struct Mimic;
impl Mimic {
    fn chain(self, _: std::slice::Iter<'_, u32>) -> std::iter::Once<u32> {
        panic!("custom chain")
    }
}
pub fn custom(b: &[u32]) -> Vec<u32> {
    Mimic.chain(b.iter()).collect()
}
pub fn once(_a: u32) -> std::iter::Once<u32> {
    panic!("observable")
}
pub fn effectful(a: u32, b: &[u32]) -> Vec<u32> {
    once(a).chain(b.iter().copied()).collect()
}
pub fn refs<'a>(a: &'a [u32], b: &'a [u32]) -> Vec<&'a u32> {
    a.iter().chain(b.iter()).collect()
}
impl FromIterator<Tag> for Vec<u32> {
    fn from_iter<I: IntoIterator<Item = Tag>>(_: I) -> Self {
        panic!("user conversion")
    }
}
pub fn converted(a: &[Tag], b: &[Tag]) -> Vec<u32> {
    a.iter().chain(b.iter()).copied().collect()
}
""")
        port = self.root / "copied_port"
        report, items = self.translate(source, port, "--verify", "--edges", "--count", "256")
        self.assertEqual(report["verified_symbols"], ["check", "ordered"])
        self.assertEqual(report["verified_samples"], 512)
        self.assertTrue(items["custom"]["todo"])
        self.assertEqual(items["effectful"]["todo"], "chain source")
        self.assertEqual(items["refs"]["todo"], "chain source")
        self.assertEqual(items["converted"]["todo"], "chain collection")
        for name in ("concat", "prefix", "pick", "score"):
            self.assertIsNone(items[name]["todo"])
        self.assertEqual(
            {item["name"] for item in report["instances"] if not item["todo"]},
            {"concat__Tag", "prefix__Tag", "pick__Tag"},
        )
        (port / "chain_test.blood").write_text("""
namespace baport

test "direct generic copy chain" {
    let a: Vec<u32> = [1, 2]
    let b: Vec<u32> = [4]
    let empty: Vec<u32> = []
    let alt = 42u32
    assert pick<u32>(empty[..], b[..], move alt) == 4
    let head = 8u32
    let merged = concat<u32>(a[..], b[..])
    let output = prefix<u32>(move head, merged[..])
    a[0] = 99
    merged[1] = 78
    assert output.len() == 4
    assert output[0] == 8 && output[1] == 1 && output[2] == 2 && output[3] == 4
}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "db"],
            cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_chain_limits_are_todos(self):
        source = self.root / "chain_limits.rs"
        source.write_text("""
pub fn arrays(n: i32) -> i32 {
    [n].iter().chain([2].iter()).sum()
}
pub fn mapped(n: i32) -> i32 {
    "a".chars().map(|c| c).chain("b".chars()).count() as i32
}
""")
        report, items = self.translate(source, self.root / "limit_port")
        self.assertEqual(report["translated"], 0)
        self.assertEqual(report["blocked"], 2)
        self.assertIn("chain source", items["arrays"]["todo"])
        self.assertIn("chain source", items["mapped"]["todo"])


if __name__ == "__main__":
    unittest.main()
