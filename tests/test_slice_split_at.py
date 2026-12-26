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
class SliceSplitAt(unittest.TestCase):
    def test_shared_split_at_local_views(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub fn split_at_direct<T>(data: &[T], mid: usize) -> usize {
    let (left, right) = data.split_at(mid);
    left.len() * 10 + right.len()
}

pub fn split_first_after(data: &[u8], mid: usize) -> u32 {
    let (_, right) = data.split_at(mid);
    let (&first, rest) = right.split_first().unwrap();
    first as u32 + rest.len() as u32
}

pub fn escaping<'a>(data: &'a [u8], mid: usize) -> (&'a [u8], &'a [u8]) {
    data.split_at(mid)
}

pub fn mutable(data: &mut [u8]) -> usize {
    data.split_at(1).0.len()
}

pub fn effectful(data: &[u8], calls: &mut usize) -> usize {
    let (left, right) = data.split_at({ *calls += 1; *calls });
    left.len() * 10 + right.len()
}

pub fn reassigned(data: &[u8]) -> u32 {
    let mut cursor = data;
    let (_, right) = cursor.split_at(1);
    cursor = right;
    cursor.len() as u32
}

pub fn root(n: u32) -> u32 {
    let data = [3u8, 5, 7, 11, 13];
    let mid = (n % 5) as usize;
    split_at_direct(&data, mid) as u32 + split_first_after(&data, mid) + n
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["split_at_direct"]["todo"])
            self.assertIsNone(items["split_first_after"]["todo"])
            self.assertIsNone(items["root"]["todo"])
            self.assertIn(items["escaping"]["todo"], ["escaping split_at view", "non-immutable slice access"])
            self.assertEqual(items["mutable"]["todo"], "mutable split_at receiver")
            self.assertIsNone(items["reassigned"]["todo"])

            (port / "split_at_test.blood").write_text("""namespace baport
test "slice split at" {
    assert root(0) == 12
    assert root(1) == 23
    assert root(2) == 34
    assert split_at_direct<u32>([1, 2, 3, 4], 0) == 4
    assert split_at_direct<u32>([1, 2, 3, 4], 2) == 22
    assert split_at_direct<u32>([1, 2, 3, 4], 4) == 40
    assert split_first_after([3, 5, 7], 1) == 6
    let calls: u64 = 0
    assert effectful([3, 5, 7], mut calls) == 12
    assert calls == 1
    assert reassigned([3, 5, 7]) == 2
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "split_at_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            (port / "bounds_test.blood").write_text(
                'namespace baport\ntest "split beyond end" { let ignored = split_at_direct<u32>([1, 2], 3) }\n'
            )
            trapped = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "bounds-db", "bounds_test.blood"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertNotEqual(trapped.returncode, 0)
            self.assertIn("blood trap: bounds_check in baport:baport.split_at_direct", trapped.stdout + trapped.stderr)


if __name__ == "__main__":
    unittest.main()
