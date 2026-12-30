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
class NextPowerTwo(unittest.TestCase):
    def test_edges_and_overflow_trap(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "next_power.rs"
            source.write_text("""
pub fn npow64(x: u64) -> u64 { x.next_power_of_two() }
pub fn npow8(x: u8) -> u8 { x.next_power_of_two() }
pub fn npow_len(x: usize) -> usize { x.next_power_of_two() }
pub fn high64() -> u64 { ((1u64 << 63) + 1).next_power_of_two() }
pub fn high8() -> u8 { 129u8.next_power_of_two() }
""")
            oracle = root / "oracle.rs"
            oracle.write_text("""
fn main() {
    for x in [0u64, 1, 2, 3, (1u64 << 63) - 1, 1u64 << 63] {
        println!("u64 {x} {}", x.next_power_of_two());
    }
    for x in [0u8, 1, 2, 3, 127, 128] {
        println!("u8 {x} {}", x.next_power_of_two());
    }
    for x in [0usize, 1, 7, 8, 9] {
        println!("usize {x} {}", x.next_power_of_two());
    }
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-C", "overflow-checks=on", "-o", binary],
                check=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])

            lines = ['test "next power of two edges" {']
            for row in rows:
                kind, x, expected = row.split()
                if kind == "u8":
                    suffix = "u8"
                    function = "npow8"
                else:
                    suffix = "u64"
                    function = "npow64" if kind == "u64" else "npow_len"
                lines.append(f"    assert baport.{function}({x}{suffix}) == {expected}{suffix}")
            lines.append("}")
            test = port / "next_power_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "positive-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            for index, function in enumerate(["high64", "high8"]):
                negative = port / f"negative{index}.blood"
                negative.write_text(f'test "overflow {function}" {{ let ignored = baport.{function}() }}\n')
                result = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / f"negative{index}-db", negative],
                    cwd=port,
                    capture_output=True,
                    text=True,
                    env=env,
                )
                self.assertNotEqual(result.returncode, 0, function + ": Blood unexpectedly accepted")
                self.assertIn("blood trap", result.stdout + result.stderr, function)


if __name__ == "__main__":
    unittest.main()
