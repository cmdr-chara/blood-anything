import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
use std::ops::Range;

pub fn next_probe(r: &mut Range<usize>) -> Option<usize> { r.next() }
pub fn next_back_probe(r: &mut Range<usize>) -> Option<usize> { r.next_back() }
pub fn size_hint_probe(r: &Range<usize>) -> (usize, Option<usize>) { r.size_hint() }
pub fn nth_probe(r: &mut Range<usize>, n: usize) -> Option<usize> { r.nth(n) }
pub fn nth_back_probe(r: &mut Range<usize>, n: usize) -> Option<usize> { r.nth_back(n) }
pub fn nth_effect(r: &mut Range<usize>, calls: &mut usize) -> Option<usize> { r.nth({ *calls += 1; 1 }) }
pub fn small_nth(r: &mut Range<u32>, n: usize) -> Option<u32> { r.nth(n) }
pub fn small_nth_back(r: &mut Range<u32>, n: usize) -> Option<u32> { r.nth_back(n) }
pub fn small_size_hint(r: &Range<u32>) -> (usize, Option<usize>) { r.size_hint() }
pub fn tiny_nth(r: &mut Range<u8>, n: usize) -> Option<u8> { r.nth(n) }
pub fn signed_next(r: &mut Range<i32>) -> Option<i32> { r.next() }
pub fn literal_next() -> Option<usize> { (2..5).next() }
pub fn receiver_effect(calls: &mut usize) -> Option<usize> { ({ *calls += 1; 2..5 }).next() }
pub fn advance_probe(mut r: Range<usize>) -> usize { r.nth(1); r.start }

pub struct Filtered {
    pub it: Range<usize>,
    pub flags: Vec<bool>,
}
impl Filtered {
    pub fn step(&mut self) -> Option<usize> {
        loop {
            let id = self.it.next()?;
            if self.flags[id] {
                return Some(id);
            }
        }
    }
}
'''

ORACLE_MAIN = r'''
fn main() {
    let mut r = 1..5usize;
    assert_eq!(r.next(), Some(1));
    assert_eq!(r, 2..5);
    assert_eq!(r.next(), Some(2));
    assert_eq!(r.next_back(), Some(4));
    assert_eq!(r, 3..4);
    assert_eq!(r.size_hint(), (1, Some(1)));
    assert_eq!(r.next(), Some(3));
    assert_eq!(r.next(), None);
    assert_eq!(r, 4..4);

    let mut r = 2..8usize;
    let mut calls = 0usize;
    assert_eq!(r.nth({ calls += 1; 2 }), Some(4));
    assert_eq!(calls, 1);
    assert_eq!(r, 5..8);
    assert_eq!(r.nth(3), None);
    assert_eq!(r, 8..8);

    let mut back = 2..8usize;
    assert_eq!(back.nth_back(0), Some(7));
    assert_eq!(back, 2..7);
    assert_eq!(back.nth_back(1), Some(5));
    assert_eq!(back, 2..5);
    assert_eq!(back.nth_back(3), None);
    assert_eq!(back, 2..2);

    let mut reversed = 5..2usize;
    assert_eq!(reversed.nth(0), None);
    assert_eq!(reversed, 2..2);
    let mut reversed_back = 5..2usize;
    assert_eq!(reversed_back.nth_back(0), None);
    assert_eq!(reversed_back, 5..5);

    let mut small = 2..8u32;
    assert_eq!(small.nth(2), Some(4));
    assert_eq!(small, 5..8);
    assert_eq!(small.size_hint(), (3, Some(3)));
    assert_eq!(small.nth_back(0), Some(7));
    assert_eq!(small, 5..7);
    assert_eq!(small.nth_back(4), None);
    assert_eq!(small, 5..5);
    let mut huge = 2..8u32;
    assert_eq!(huge.nth(usize::MAX), None);
    assert_eq!(huge, 8..8);
    let mut tiny = 250..255u8;
    assert_eq!(tiny.nth(3), Some(253));
    assert_eq!(tiny, 254..255);

    let mut full = 0..usize::MAX;
    assert_eq!(full.nth(usize::MAX - 1), Some(usize::MAX - 1));
    assert_eq!(full, usize::MAX..usize::MAX);
    let mut one = 0..1usize;
    assert_eq!(one.next_back(), Some(0));
    assert_eq!(one, 0..0);

    assert_eq!((2..5usize).next(), Some(2));
    let mut calls = 0usize;
    assert_eq!(({ calls += 1; 2..5usize }).next(), Some(2));
    assert_eq!(calls, 1);
    let mut advanced = 2..8usize;
    advanced.nth(1);
    assert_eq!(advanced.start, 4);
    let mut reversed = 5..2usize;
    reversed.nth(1);
    assert_eq!(reversed.start, 2);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedRangeState(unittest.TestCase):
    def test_unsigned_range_iterator_state_and_signed_negative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "ranges.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2021", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            positive = {
                "next_probe",
                "next_back_probe",
                "size_hint_probe",
                "nth_probe",
                "nth_back_probe",
                "nth_effect",
                "small_nth",
                "small_nth_back",
                "small_size_hint",
                "tiny_nth",
                "literal_next",
                "receiver_effect",
                "advance_probe",
                "Filtered_step",
            }
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(
                items["signed_next"]["todo"],
                "iterator source std::ops::Range<i32>",
            )
            blood = (port / "port.blood").read_text()
            self.assertIn("r.0 += 1", blood)
            self.assertIn("r.1 = r.0", blood)
            self.assertRegex(blood, r"\(baRangeWideValue\d+ \+ 1\)\.to_u32\(\)")
            self.assertIn("let baRangeTemporary", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "usize range state matches rust" {
    let r = (1u64, 5u64)
    assert next_probe(mut r) == .Some(1u64)
    assert r == (2u64, 5u64)
    assert next_probe(mut r) == .Some(2u64)
    assert next_back_probe(mut r) == .Some(4u64)
    assert r == (3u64, 4u64)
    assert size_hint_probe(r) == (1u64, .Some(1u64))
    assert next_probe(mut r) == .Some(3u64)
    assert next_probe(mut r) == .None
    assert r == (4u64, 4u64)

    let n = (2u64, 8u64)
    let calls = 0u64
    assert nth_probe(mut n, { calls += 1; 2u64 }) == .Some(4u64)
    assert calls == 1u64
    assert n == (5u64, 8u64)
    assert nth_probe(mut n, 3u64) == .None
    assert n == (8u64, 8u64)

    let back = (2u64, 8u64)
    assert nth_back_probe(mut back, 0u64) == .Some(7u64)
    assert back == (2u64, 7u64)
    assert nth_back_probe(mut back, 1u64) == .Some(5u64)
    assert back == (2u64, 5u64)
    assert nth_back_probe(mut back, 3u64) == .None
    assert back == (2u64, 2u64)
}

test "unsigned width and reversed range state match rust" {
    let reversed = (5u64, 2u64)
    assert nth_probe(mut reversed, 0u64) == .None
    assert reversed == (2u64, 2u64)
    let reversed_back = (5u64, 2u64)
    assert nth_back_probe(mut reversed_back, 0u64) == .None
    assert reversed_back == (5u64, 5u64)

    let small = (2u32, 8u32)
    assert small_nth(mut small, 2u64) == .Some(4u32)
    assert small == (5u32, 8u32)
    assert small_size_hint(small) == (3u64, .Some(3u64))
    assert small_nth_back(mut small, 0u64) == .Some(7u32)
    assert small == (5u32, 7u32)
    assert small_nth_back(mut small, 4u64) == .None
    assert small == (5u32, 5u32)
    let huge = (2u32, 8u32)
    assert small_nth(mut huge, 18446744073709551615u64) == .None
    assert huge == (8u32, 8u32)
    let tiny = (250u8, 255u8)
    assert tiny_nth(mut tiny, 3u64) == .Some(253u8)
    assert tiny == (254u8, 255u8)
}

test "range edges literals effects and filtered state match rust" {
    let full = (0u64, 18446744073709551615u64)
    assert nth_probe(mut full, 18446744073709551614u64) == .Some(18446744073709551614u64)
    assert full == (18446744073709551615u64, 18446744073709551615u64)
    let one = (0u64, 1u64)
    assert next_back_probe(mut one) == .Some(0u64)
    assert one == (0u64, 0u64)

    assert literal_next() == .Some(2u64)
    let calls = 0u64
    assert receiver_effect(mut calls) == .Some(2u64)
    assert calls == 1u64
    assert advance_probe((2u64, 8u64)) == 4u64
    assert advance_probe((5u64, 2u64)) == 2u64

    let r = (2u64, 8u64)
    let effect_calls = 0u64
    assert nth_effect(mut r, mut effect_calls) == .Some(3u64)
    assert effect_calls == 1u64
    assert r == (4u64, 8u64)
    assert Filtered_step(mut Filtered { it: (0u64, 5u64), flags: [false, false, true, false, true] }) == .Some(2u64)
}
''')
            db = root / "native" / "native.db"
            db.parent.mkdir()
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=3 passed=3", result.stdout + result.stderr)
