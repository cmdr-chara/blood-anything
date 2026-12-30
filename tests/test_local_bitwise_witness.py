import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
pub trait Distance {
    fn distance(&self, other: &Self) -> u32;
}

#[derive(Clone, Copy)]
pub struct Word { pub bits: u128 }
impl Distance for Word {
    fn distance(&self, other: &Self) -> u32 {
        (&self.bits ^ &other.bits).count_ones()
    }
}
pub fn compare<D: Distance + Copy>(a: D, b: D) -> u32 { a.distance(&b) }
pub fn run(x: u128, y: u128) -> u32 {
    compare(Word { bits: x }, Word { bits: y })
}
pub fn signed(x: i128, y: i128) -> u32 {
    (x & &y).count_ones() + (&x | y).count_ones()
}
pub fn ordered(x: u128, y: u128) -> u32 {
    let mut state = 0;
    let count = ({ state += 3; &x } ^ { state *= 2; &y }).count_ones();
    state * 1000 + count
}
pub fn zipped(x: &[u128], y: &[u128]) -> u32 {
    assert_eq!(x.len(), y.len());
    x.iter().zip(y.iter()).map(|(a, b)| (a ^ b).count_ones()).sum()
}
impl std::ops::BitXor for &Word {
    type Output = u128;
    fn bitxor(self, _: Self) -> u128 { panic!() }
}
pub fn custom(a: &Word, b: &Word) -> u32 { (a ^ b).count_ones() }
"""

ORACLE = r"""
fn main() {
    for x in [0u128, 1, u128::MAX, 1 << 63, 1 << 64, 1 << 127, 0x121337ffabcc000001] {
        let y = x.rotate_left(37) ^ (1u128 << 65);
        println!("{} {} {} {} {} {}", x, y, run(x, y), signed(x as i128, y as i128),
                 ordered(x, y), zipped(&[x, y, x], &[y, x, x]));
    }
    assert!(std::panic::catch_unwind(|| zipped(&[1], &[])).is_err());
}
"""


def pair(value):
    return f"({value & ((1 << 64) - 1)}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalBitwiseWitness(unittest.TestCase):
    def test_referenced_wide_integers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("Word_distance", "compare", "compare__Word", "run", "signed",
                         "ordered", "zipped"):
                self.assertIsNone(todos[name], (name, todos))
            self.assertTrue(todos["custom"])

            (root / "oracle.rs").write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rust = subprocess.run([root / "oracle"], check=True, capture_output=True, text=True)
            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 7)
            with (port / "distance_test.blood").open("w") as out:
                out.write('namespace baport\ntest "distance" {\n')
                for sample in samples:
                    x, y, count, signed, ordered, zipped = map(int, sample.split())
                    a, b = pair(x), pair(y)
                    words = f"Word {{ bits: {a} }}, Word {{ bits: {b} }}"
                    for method in ("Word_distance", "compare<Word>", "compare__Word"):
                        out.write(f"    assert {method}({words}) == {count}u32\n")
                    out.write(f"    assert run({a}, {b}) == {count}u32\n")
                    out.write(f"    assert signed({a}, {b}) == {signed}u32\n")
                    out.write(f"    assert ordered({a}, {b}) == {ordered}u32\n")
                    out.write(f"    assert zipped([{a}, {b}, {a}], [{b}, {a}, {a}]) == {zipped}u32\n")
                out.write('}\ntest "mismatch" {\n    let result = zipped([(1u64, 0u64)], [])\n}\n')

            for case in ("distance", "mismatch"):
                result = subprocess.run(
                    ["blood", "test", case, "--engine", "native", "--db", root / "db"], cwd=port,
                    env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                if case == "distance":
                    self.assertEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=1 failed=0", output, output)
                else:
                    self.assertNotEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=0 failed=1", output, output)
                    self.assertIn("blood trap: assertion_failed in baport:baport.zipped", output)
