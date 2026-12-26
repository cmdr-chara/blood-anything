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
class WideParse(unittest.TestCase):
    def test_decimal_wide_integer_parse(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''
fn utext(n: u32) -> &'static str {
    match n % 12 {
        0 => "0",
        1 => "+00042",
        2 => "170141183460469231731687303715884105727",
        3 => "340282366920938463463374607431768211455",
        4 => "340282366920938463463374607431768211456",
        5 => "-0",
        6 => "",
        7 => "+",
        8 => "12x",
        9 => "000340282366920938463463374607431768211455",
        10 => "999999999999999999999999999999999999999999",
        _ => "18446744073709551616",
    }
}
fn itext(n: u32) -> &'static str {
    match n % 12 {
        0 => "-170141183460469231731687303715884105728",
        1 => "170141183460469231731687303715884105727",
        2 => "170141183460469231731687303715884105728",
        3 => "-170141183460469231731687303715884105729",
        4 => "-1",
        5 => "+1",
        6 => "-0",
        7 => "",
        8 => "+",
        9 => "--1",
        10 => "000170141183460469231731687303715884105727",
        _ => "-9223372036854775809",
    }
}
pub fn uroot(n: u32) -> u32 {
    match utext(n).parse::<u128>() {
        Ok(v) => ((v as u32) % 997) + (((v >> 64) as u32) % 89) * 1000 + n,
        Err(_) => 90000 + n,
    }
}
pub fn iroot(n: u32) -> u32 {
    match itext(n).parse::<i128>() {
        Ok(v) => ((v as u32) % 997) + (((v >> 64) as u32) % 89) * 1000 + n,
        Err(_) => 80000 + n,
    }
}
pub enum Held { P(std::num::ParseIntError) }
pub fn parse_payload_read() -> u32 {
    match "x".parse::<u128>() {
        Ok(_) => 1,
        Err(error) => { let _held = Held::P(error); 2 }
    }
}
''')
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["uroot", "iroot"])
            self.assertEqual(report["verified_samples"], 64)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["uroot"]["todo"])
            self.assertIsNone(items["iroot"]["todo"])
            self.assertTrue(items["parse_payload_read"]["todo"])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "wide_parse_test.blood").write_text("""namespace baport
test "wide parse literals" {
    assert uroot(0) == 0
    assert uroot(1) == 43
    assert uroot(3) == 44968
    assert uroot(4) == 90004
    assert iroot(0) == 0
    assert iroot(1) == 44966
    assert iroot(2) == 80002
    assert iroot(3) == 80003
    assert iroot(4) == 44969
    assert iroot(5) == 6
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "wide_parse_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
