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
class AssignmentOrder(unittest.TestCase):
    def test_values_run_before_places_and_as_mut_keeps_results(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "order.rs"
            port = Path(temporary) / "port"
            source.write_text("""
fn bump(i: &mut usize) -> i32 { *i += 1; 9 }

fn weigh(a: &[i32; 4]) -> i32 { a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7 }

pub fn indexed(n: i32) -> i32 {
    let mut a = [1, 2, 3, 4];
    let mut i = (n & 1) as usize;
    a[i] = { i += 2; i as i32 };
    weigh(&a)
}

pub fn checked(n: i32) -> i32 {
    let mut a = [1, 2, 3, 4];
    let mut i = (n & 1) as usize;
    *a.get_mut(i).unwrap() = { i += 2; i as i32 };
    weigh(&a)
}

pub fn called(n: i32) -> i32 {
    let mut a = [1, 2, 3, 4];
    let mut i = (n & 1) as usize;
    a[i] = bump(&mut i);
    weigh(&a)
}

pub fn as_mut_result(n: i32) -> i32 {
    let mut o = if n % 3 == 0 { None } else { Some(n % 50) };
    let v = if let Some(x) = o.as_mut() { *x += 1; *x * 2 } else { 0 };
    v + o.unwrap_or(9)
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "200"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                report["verified_symbols"], ["indexed", "checked", "called", "as_mut_result"]
            )
