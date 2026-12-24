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
class WideBitCounts(unittest.TestCase):
    def test_wide_trailing_zeros(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "counts.rs"
            source.write_text("""
pub fn trailing_u128(x: u128) -> u32 { x.trailing_zeros() }
pub fn trailing_i128(x: i128) -> u32 { x.trailing_zeros() }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])

            oracle = root / "oracle.rs"
            oracle.write_text("""
fn main() {
    let mut values = vec![0u128, 1, u128::MAX, 1 << 63, 1 << 64, 1 << 127];
    let mut state = 0x8123456789abcdefedcba98765432110u128;
    for _ in 0..128 {
        state = state.wrapping_mul(0x5851f42d4c957f2d14057b7ef767814f).wrapping_add(1);
        values.push(state);
    }
    for shift in 0..128 { values.push(1u128 << shift); }
    for value in values { println!("{value} {}", value.trailing_zeros()); }
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                check=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            lines = ["namespace baport", "", 'test "wide trailing zeros" {']
            for row in rows:
                value, expected = map(int, row.split())
                lo = value & ((1 << 64) - 1)
                hi = value >> 64
                arg = f"({lo}u64, {hi}u64)"
                lines.append(f"    assert trailing_u128({arg}) == {expected}u32")
                lines.append(f"    assert trailing_i128({arg}) == {expected}u32")
            lines.append("}")
            (port / "wide_bit_count_test.blood").write_text("\n".join(lines) + "\n")
            subprocess.run(["blood", "test"], cwd=port, check=True)
