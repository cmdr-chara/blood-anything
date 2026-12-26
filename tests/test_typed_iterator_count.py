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
pub struct NoCopy(u32);

pub struct Effects { at: u32, end: u32 }
impl Effects { pub fn new(end: u32) -> Effects { Effects { at: 0, end } } }
impl Iterator for Effects {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.at < self.end {
            let x = self.at;
            self.at += 2;
            Some(x)
        } else {
            None
        }
    }
}

pub struct NonCopyItems { at: u32 }
impl Iterator for NonCopyItems {
    type Item = NoCopy;
    fn next(&mut self) -> Option<NoCopy> {
        if self.at < 2 {
            self.at += 1;
            Some(NoCopy(self.at))
        } else {
            None
        }
    }
}

pub fn tailcount<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.count() as u32
}
pub fn countall<I: Iterator<Item=NoCopy>>(xs: I) -> u32 {
    xs.count() as u32
}
pub fn effect_count() -> u32 { tailcount(Effects::new(6)) }
pub fn empty_count() -> u32 { tailcount(Effects::new(0)) }
pub fn noncopy_count() -> u32 { countall(NonCopyItems { at: 0 }) }
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(effect_count(), 2);
    assert_eq!(empty_count(), 0);
    assert_eq!(noncopy_count(), 2);
    assert_eq!(tailcount(Effects::new(1)), 0);
    assert_eq!(tailcount(Effects::new(2)), 0);
}
'''

FOLD_OVERRIDE_NEGATIVE = r'''
pub struct FoldOverride { at: u32 }
impl Iterator for FoldOverride {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.at == 0 { self.at = 1; Some(7) } else { None }
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where F: FnMut(B, u32) -> B {
        let once = f(init, 99);
        f(once, 99)
    }
}
pub fn tailcount<I: Iterator<Item=u32>>(mut xs: I) -> u32 {
    let first = xs.next().unwrap_or(0);
    first + xs.count() as u32
}
pub fn count_custom() -> u32 { tailcount(FoldOverride { at: 0 }) }
'''

FOLD_OVERRIDE_ORACLE = FOLD_OVERRIDE_NEGATIVE + r'''
fn main() { assert_eq!(tailcount(FoldOverride { at: 0 }), 9); }
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedIteratorCount(unittest.TestCase):
    def test_default_count_consumes_the_residual_iterator(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "count.rs"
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
                "Effects_next", "NonCopyItems_next", "tailcount", "countall",
                "effect_count", "empty_count", "noncopy_count",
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

test "iterator count default" {
    assert effect_count() == 2
    assert empty_count() == 0
    assert noncopy_count() == 2
    assert tailcount<Effects>(move Effects_new(1)) == 0
    assert tailcount<Effects>(move Effects_new(2)) == 0
    assert tailcount<Effects>(move Effects_new(6)) == 2
    assert countall<NonCopyItems>(move NonCopyItems { at: 0 }) == 2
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

    def test_fold_override_is_not_replaced_by_the_default_next_loop(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "override.rs"
            source.write_text(FOLD_OVERRIDE_NEGATIVE)
            oracle = root / "oracle.rs"
            oracle.write_text(FOLD_OVERRIDE_ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)
            port = root / "negative"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["tailcount"]["todo"])
            self.assertEqual(items["count_custom"]["todo"], "concrete trait witness")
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
