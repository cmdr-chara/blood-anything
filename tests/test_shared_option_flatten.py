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
pub fn total_len(items: &[&Option<String>]) -> usize {
    let mut n = 0;
    for s in items.iter().copied().flatten() {
        n += s.len();
    }
    n
}
pub fn total_scalar(items: &[&Option<u32>]) -> u32 {
    let mut n = 0;
    for s in items.iter().copied().flatten() {
        n += *s;
    }
    n
}
'''

NEGATIVE = r'''
use std::cell::Cell;
pub fn flatten_cell<'a>(items: &[&'a Option<Cell<u32>>]) -> u32 {
    let mut n = 0;
    for s in items.iter().copied().flatten() {
        n += s.get();
    }
    n
}
pub fn flatten_mut<'a>(x: &'a mut Option<u32>, y: &'a mut Option<u32>) -> u32 {
    let mut n = 0;
    for s in [x, y].into_iter().flatten() {
        n += *s;
    }
    n
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let a = Some("ab".to_string());
    let b: Option<String> = None;
    let c = Some("é".to_string());
    assert_eq!(total_len(&[&a, &b, &c]), 4);
    let x = Some(3);
    let y: Option<u32> = None;
    let z = Some(4);
    assert_eq!(total_scalar(&[&x, &y, &z]), 7);
}
'''

TEST = '''namespace baport
test "shared option flatten" {
    assert total_len([Option<str>.Some("ab"), Option<str>.None, Option<str>.Some("é")]) == 4u64
    assert total_scalar([Option<u32>.Some(3u32), Option<u32>.None, Option<u32>.Some(4u32)]) == 7u32
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedOptionFlatten(unittest.TestCase):
    def test_shared_option_items_and_negative_interior_mutation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["total_len"]["todo"])
            self.assertIsNone(items["total_scalar"]["todo"])

            negative = root / "negative.rs"
            negative.write_text(NEGATIVE)
            negative_port = root / "negative-port"
            subprocess.run([*CLI, negative, negative_port], check=True)
            negative_report = json.loads((negative_port / "translation.json").read_text())
            negative_items = {item["name"]: item for item in negative_report["functions"]}
            self.assertEqual(negative_items["flatten_cell"]["todo"], "flatten item")
            self.assertIsNotNone(negative_items["flatten_mut"]["todo"])

            (port / "shared_option_flatten_test.blood").write_text(TEST)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "shared_option_flatten_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
