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


SOURCE = r'''
pub struct Acc(u32);

pub struct Up { at: u32, end: u32 }
impl Up { pub fn new(end: u32) -> Up { Up { at: 0, end } } }
impl Iterator for Up {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.at < self.end { let x = self.at; self.at += 1; Some(x) } else { None }
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u32) -> B {
        let mut acc = init;
        let mut me = self;
        while let Some(x) = me.next() { acc = f(acc, x); }
        acc
    }
    fn min(self) -> Option<u32> { let mut me = self; me.next() }
    fn max(self) -> Option<u32> { if self.at < self.end { Some(self.end - 1) } else { None } }
}

pub fn tailfold<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.fold(0, |a, b| a + b)
}
pub fn tailfold2<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.fold(0, |a, b| a + b * 2)
}
pub fn tailcap<I: Iterator<Item=u32>>(mut xs: I, k: u32) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.fold(0, |a, b| a + b + k)
}
pub fn tailmut<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    let mut count = 0u32;
    let rest = xs.fold(0, |a, b| { count += 1; a + b });
    first + rest + count * 100
}
pub fn tailacc<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    let out = xs.fold(Acc(0), |a, b| Acc(a.0 + b));
    first + out.0
}
pub fn tailmin<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.min().unwrap_or(0)
}
pub fn tailmax<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.max().unwrap_or(0)
}
pub fn edge_max() -> u32 { tailmax(0..u32::MAX) }
pub fn range_values() -> u32 {
    tailfold(1..5) + 10 * tailcap(1..5, 10) + 100 * tailmut(1..5)
        + 1000 * tailmin(1..5) + 10000 * tailmax(1..5)
}
pub fn up_values() -> u32 {
    tailfold(Up::new(5)) + 10 * tailcap(Up::new(5), 10) + 100 * tailmut(Up::new(5))
        + 1000 * tailmin(Up::new(5)) + 10000 * tailmax(Up::new(5))
}
pub fn empty_values() -> u32 {
    tailfold(5..5) + tailmin(5..5) + tailmax(5..5) + tailmut(5..5)
        + tailcap(5..5, 10) + tailacc(5..5)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(range_values(), 84410);
    assert_eq!(up_values(), 82510);
    assert_eq!(empty_values(), 0);
    assert_eq!(edge_max(), u32::MAX - 1);
    assert_eq!(tailacc(1..5), 10);
    assert_eq!(tailfold2(1..5), 19);
    assert_eq!(tailfold2(Up::new(5)), 20);
}
'''

RANGE_NEGATIVE = r'''
pub fn tailcount<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.count() as u32
}
pub fn tailcount_range() -> u32 { tailcount(1..5) }
'''

CUSTOM_NEGATIVE = r'''
pub struct OnlyNext { at: u32 }
impl Iterator for OnlyNext {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.at == 0 { self.at = 1; Some(7) } else { None }
    }
}
pub fn tailhint<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.size_hint().0 as u32
}
pub fn hint_custom() -> u32 { tailhint(OnlyNext { at: 0 }) }
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedIteratorExtrema(unittest.TestCase):
    def test_range_fold_min_max_and_explicit_overrides(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "iterators.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "tailfold", "tailfold2", "tailcap", "tailmut", "tailacc", "tailmin", "tailmax",
                "edge_max", "range_values", "up_values", "empty_values",
                "Up_fold", "Up_min", "Up_max",
            ]:
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "range and explicit override fold min max" {
    assert range_values() == 84410
    assert up_values() == 82510
    assert empty_values() == 0
    assert edge_max() == 4294967294
    assert tailfold<(u32, u32)>(move (1, 5)) == 10
    assert tailfold2<(u32, u32)>(move (1, 5)) == 19
    assert tailcap<(u32, u32)>(move (1, 5), 10) == 40
    assert tailmut<(u32, u32)>(move (1, 5)) == 310
    assert tailacc<(u32, u32)>(move (1, 5)) == 10
    assert tailmin<(u32, u32)>(move (1, 5)) == 3
    assert tailmax<(u32, u32)>(move (1, 5)) == 5
    assert tailfold<Up>(move Up_new(5)) == 10
    assert tailfold2<Up>(move Up_new(5)) == 20
    assert tailcap<Up>(move Up_new(5), 10) == 50
    assert tailmut<Up>(move Up_new(5)) == 410
    assert tailacc<Up>(move Up_new(5)) == 10
    assert tailmin<Up>(move Up_new(5)) == 1
    assert tailmax<Up>(move Up_new(5)) == 4
    assert tailfold<(u32, u32)>(move (5, 5)) == 0
    assert tailmin<(u32, u32)>(move (5, 1)) == 0
    assert tailmax<(u32, u32)>(move (5, 1)) == 0
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

    def test_incomplete_witnesses_are_rejected_without_invalid_ports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cases = [
                (RANGE_NEGATIVE, "tailcount_range", "range Iterator operation witness"),
                (CUSTOM_NEGATIVE, "hint_custom", "concrete trait witness"),
            ]
            for index, (text, caller, reason) in enumerate(cases):
                source = root / f"negative{index}.rs"
                source.write_text(text)
                port = root / f"negative{index}"
                subprocess.run([*CLI, source, port], check=True)
                report = json.loads((port / "translation.json").read_text())
                items = {item["name"]: item for item in report["functions"]}
                self.assertIsNone(items["tailcount" if index == 0 else "tailhint"]["todo"])
                self.assertEqual(items[caller]["todo"], reason)
                checked = subprocess.run(
                    ["blood", "check", "--json", "--all-errors"],
                    cwd=port,
                    check=True,
                    capture_output=True,
                    text=True,
                )
                self.assertTrue(json.loads(checked.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
