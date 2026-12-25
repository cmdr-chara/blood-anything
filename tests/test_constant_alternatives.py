import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ConstantAlternatives(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "alternatives.rs"
        path.write_text(source)
        self.port = path.parent / "port"
        subprocess.run([*CLI, path, self.port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_scalar_patterns(self):
        report = self.translate("""
const START: i32 = -2;
const END: i32 = START + 4;
struct Token;
impl Token { const STOP: i32 = 3; }

pub fn guarded(x: i32, enabled: u32) -> u32 {
    let mut reads = 0;
    let code = match { reads += 1; x % 5 } {
        START | END | Token::STOP if enabled & 1 == 0 => 1,
        START | 0 => 2,
        _ => 3,
    };
    10 * reads + code
}
pub fn boundary(x: i64) -> u32 {
    match x { i64::MIN | i64::MAX => 1, _ => 0 }
}
pub fn wide(x: u64) -> u32 {
    const TOP: u128 = 1 << 100;
    const LAST: u128 = u64::MAX as u128;
    match x as u128 { TOP | LAST => 1, _ => 0 }
}
pub fn letters(x: u32) -> u32 {
    const A: char = 'é';
    const B: char = '界';
    let ch = match x % 3 { 0 => A, 1 => B, _ => 'a' };
    matches!(ch, A | B) as u32
}
pub fn flags(x: u32) -> u32 {
    const ON: bool = true;
    const OFF: bool = false;
    match (x & 1 == 0, x & 2 == 0) {
        (ON, OFF) | (OFF, ON) => 1,
        _ => 0,
    }
}
pub fn select<T: Copy>(v: T, x: u8) -> (T, u32) {
    const LOW: u8 = 0;
    const HIGH: u8 = u8::MAX;
    let code = if let LOW | HIGH = x { 9 } else { 4 };
    (v, code)
}
pub fn call(x: u32) -> u32 {
    let mut calls = 0;
    let a = select({ calls += 1; x }, { calls = calls * 10 + 2; x as u8 });
    let b = select(7, 255);
    a.0 ^ (a.1 + b.0 + b.1 + calls * 100)
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            ["guarded", "boundary", "wide", "letters", "flags", "call"],
        )
        self.assertEqual(report["verified_samples"], 6 * 128)
        (self.port / "alternatives_test.blood").write_text("""namespace baport
test "constant alternatives in generic select" {
    let calls = 0u32
    let a = select<u16>({ calls += 1; 5 }, { calls = calls * 10 + 2; 0 })
    assert calls == 12 && a.0 == 5 && a.1 == 9
    let b = select<u16>(7, 1)
    assert b.0 == 7 && b.1 == 4
    assert guarded(-2, 0) == 11 && guarded(-2, 1) == 12
    assert guarded(3, 0) == 11 && guarded(3, 1) == 13
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_nonliteral_alternatives_stay_blocked(self):
        report = self.translate("""
#[derive(PartialEq, Copy, Clone)]
struct Pair(i32, i32);
const A: Pair = Pair(1, 2);
const B: Pair = Pair(2, 1);
pub fn aggregate(x: i32) -> u32 {
    match Pair(x, 1) { A | B => 1, _ => 0 }
}
const HALF: f32 = 0.5;
const ONE: f32 = 1.0;
pub fn float(x: f32) -> u32 { match x { HALF | ONE => 1, _ => 0 } }
pub fn valid() -> u32 { 42 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["aggregate"], "constant alternative pattern")
        self.assertEqual(todos["float"], "constant alternative pattern")
        self.assertEqual(report["symbols"], ["valid"])
