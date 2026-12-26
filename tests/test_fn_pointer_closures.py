import json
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
class FnPointerClosures(unittest.TestCase):
    def test_noncapturing_branch_closures_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fnptr.rs"
            source.write_text(r"""
pub fn choose(flag: bool, x: i32, y: i32) -> i32 {
    let f: fn(i32, i32) -> i32 = if flag { |a, b| a + b } else { |a, b| a - b };
    f(x, y)
}
pub fn choose_generic<T: Ord>(flag: bool, x: &T, y: &T) -> bool {
    let cmp: fn(&T, &T) -> std::cmp::Ordering = if flag {
        |a, b| a.cmp(b)
    } else {
        |a, b| b.cmp(a)
    };
    cmp(x, y) == std::cmp::Ordering::Greater
}
pub fn probe(n: i32) -> i32 {
    choose(n % 2 == 0, n, 3) + if choose_generic(false, &2, &1) { 100 } else { 0 }
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
                capture_output=True,
                text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "direct generic function pointer comparator" {
    assert choose_generic<i32>(true, 3, 2)
    assert choose_generic<i32>(false, 2, 3)
    assert !choose_generic<i32>(true, 2, 3)
}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "direct-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={"PATH": "/home/ubuntu/.local/ba-tools-023:/usr/bin:/bin", "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)

    def test_shared_mutable_state_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "cell_fnptr.rs"
            source.write_text(r"""
use std::cell::Cell;
fn bump(x: &Cell<i32>) { x.set(x.get() + 1) }
pub fn call_cell() -> i32 {
    let f: fn(&Cell<i32>) = bump;
    let x = Cell::new(1);
    f(&x);
    x.get()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["name"] == "call_cell")
            self.assertIsNotNone(item["todo"])
