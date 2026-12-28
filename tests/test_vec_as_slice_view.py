import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

LIB_RS = r"""
fn total(slice: &[u8]) -> u32 {
    slice.iter().map(|x| u32::from(*x)).sum()
}

pub fn sum_and_len(values: Vec<u8>) -> u32 {
    let slice = values.as_slice();
    total(slice) + slice.len() as u32 + values.len() as u32
}

pub fn sum_then_push(mut values: Vec<u8>) -> u32 {
    let total = total(values.as_slice());
    values.push(9);
    total + values.len() as u32
}
"""

ORACLE = r"""
fn main() {
    assert_eq!(vecsliceprobe::sum_and_len(vec![1, 2, 3]), 12);
    assert_eq!(vecsliceprobe::sum_then_push(vec![1, 2, 3]), 10);
    assert_eq!(vecsliceprobe::sum_and_len(Vec::new()), 0);
}
"""

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecAsSliceView(unittest.TestCase):
    def test_vec_as_slice_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text('''[package]
name = "vecsliceprobe"
version = "0.1.0"
edition = "2021"
''')
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["sum_and_len", "sum_then_push"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            (port / "vec_slice_test.blood").write_text('''namespace baport

test "Vec as_slice view" {
    assert sum_and_len([1u8, 2u8, 3u8]) == 12u32
    assert sum_then_push([1u8, 2u8, 3u8]) == 10u32
    assert sum_and_len([]) == 0u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "vec_slice_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
