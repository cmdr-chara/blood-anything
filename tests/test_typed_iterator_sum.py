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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SUM_SOURCE = r'''
pub fn generic_first<T: Iterator<Item = u32>>(mut it: T) -> Option<u32> {
    it.next()
}
pub fn twice(mut xs: impl Iterator<Item = u32>) -> u32 {
    let a = xs.next().unwrap();
    a + xs.sum::<u32>()
}
pub fn direct() -> Option<u32> {
    generic_first(1..4)
}
pub fn concrete() -> u32 {
    twice(1..4)
}
pub fn one_rest() -> u32 {
    twice(1..2)
}
pub fn empty_first() -> u32 {
    twice(1..1)
}
pub fn overflow_u32() -> u32 {
    twice((u32::MAX - 3)..u32::MAX)
}
'''

SUM_ORACLE = r'''
fn main() {
    assert_eq!(direct(), Some(1));
    assert_eq!(concrete(), 6);
    assert_eq!(one_rest(), 1);
    assert!(std::panic::catch_unwind(|| empty_first()).is_err());
    assert!(std::panic::catch_unwind(|| overflow_u32()).is_err());
}
'''

MIN_SOURCE = r'''
pub fn use_min(mut xs: impl Iterator<Item = u32>) -> u32 {
    let a = xs.next().unwrap();
    a + xs.min().unwrap_or(0)
}
pub fn concrete() -> u32 {
    use_min(1..4)
}
'''

WIDE_SOURCE = r'''
pub fn twice_wide(mut xs: impl Iterator<Item = u128>) -> u128 {
    let a = xs.next().unwrap();
    a + xs.sum::<u128>()
}
pub fn concrete_wide() -> u128 {
    twice_wide(1..4)
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedIteratorSum(unittest.TestCase):
    def test_range_sum_after_partial_next_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "sum.rs"
            source.write_text(SUM_SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SUM_SOURCE + SUM_ORACLE)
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
            for name in (
                "generic_first",
                "twice",
                "direct",
                "concrete",
                "one_rest",
                "empty_first",
                "overflow_u32",
            ):
                self.assertIsNone(items[name]["todo"], name)
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            blood = (port / "port.blood").read_text()
            self.assertIn("fn sum_u32(move arg0: Self) -> u32", blood)
            self.assertIn("impl BaTrait_std_iter_Iterator<u32> for (u32, u32)", blood)

            (port / "behavior.blood").write_text('''namespace baport

test "range sum consumes only the remaining state" {
    assert direct() == Option<u32>.Some(1)
    assert concrete() == 6
    assert one_rest() == 1
    assert twice<(u32, u32)>(move (1, 2)) == 1
    assert twice<(u32, u32)>(move (1, 4)) == 6
    assert generic_first<(u32, u32)>(move (4, 1)) == Option<u32>.None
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

            (port / "traps.blood").write_text('''namespace baport

test "empty sum input unwrap traps" {
    let _ = empty_first()
}

test "range sum overflow traps" {
    let _ = overflow_u32()
}
''')
            trap_db = root / "trap-native" / "trap.db"
            trap_db.parent.mkdir()
            for trap_test in ("empty sum input unwrap traps", "range sum overflow traps"):
                trapped = subprocess.run(
                    [
                        "blood",
                        "test",
                        trap_test,
                        "--engine",
                        "native",
                        "--db",
                        str(trap_db),
                    ],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(trapped.returncode, 0, trapped.stdout + trapped.stderr)
                self.assertIn("blood trap:", trapped.stdout + trapped.stderr, trap_test)

    def test_unsupported_range_operation_is_rejected_without_invalid_witness(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "min.rs"
            source.write_text(MIN_SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["use_min"]["todo"])
            self.assertEqual(items["concrete"]["todo"], "range Iterator operation witness")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])

    def test_wide_range_sum_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "wide.rs"
            source.write_text(WIDE_SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["twice_wide"]["todo"])
            self.assertIsNotNone(items["concrete_wide"]["todo"])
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
