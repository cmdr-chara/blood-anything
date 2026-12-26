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

POSITIVE = r"""
pub trait Read {
    fn next(&mut self) -> u8;
    fn hex(&mut self) -> u16;
}
pub struct S { pub left: u8 }
impl Read for S {
    fn next(&mut self) -> u8 { self.left -= 1; self.left }
    fn hex(&mut self) -> u16 { next_or_eof(self) as u16 }
}
pub fn next_or_eof<R: Read>(read: &mut R) -> u8 { read.next() }
pub fn use_it(s: &mut S) -> u16 { s.hex() }
"""

NEGATIVE = r"""
pub trait Read {
    fn next(&mut self) -> u8;
    fn hex(&mut self) -> u16;
    fn class(&mut self) -> u8;
}
pub struct S { pub left: u8 }
impl Read for S {
    fn next(&mut self) -> u8 { self.left -= 1; self.left }
    fn hex(&mut self) -> u16 { next_or_eof(self) as u16 }
    fn class(&mut self) -> u8 { 1.0f32.classify() as u8 }
}
pub fn next_or_eof<R: Read>(read: &mut R) -> u8 { read.next() }
pub fn use_class<R: Read>(read: &mut R) -> u8 { read.class() }
pub fn use_it(s: &mut S) -> u16 { s.hex() }
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RecursiveTraitWitness(unittest.TestCase):
    def translate(self, root: Path, text: str, name: str):
        source = root / name
        source.write_text(text)
        port = root / ("port_" + name.removesuffix(".rs"))
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
        return port, json.loads((port / "translation.json").read_text())

    def test_recursive_local_witness_and_incomplete_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, POSITIVE, "positive.rs")
            items = {item["name"]: item for item in report["functions"]}
            for name in ("S_next", "S_hex", "next_or_eof", "use_it"):
                self.assertIsNone(items[name]["todo"], name)
            (port / "recursive_test.blood").write_text(r"""namespace baport

test "recursive concrete witness direct generic" {
    let generic = S { left: 2u8 }
    assert next_or_eof<S>(mut generic) == 1u8
    assert generic.left == 1u8
    let concrete = S { left: 3u8 }
    assert S_hex(mut concrete) == 2u16
    assert concrete.left == 2u8
    let caller = S { left: 4u8 }
    assert use_it(mut caller) == 3u16
    assert caller.left == 3u8
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "recursive_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(POSITIVE + r"""
fn main() {
    let mut generic = S { left: 2 };
    let direct = next_or_eof(&mut generic);
    let mut concrete = S { left: 3 };
    let hex = concrete.hex();
    let mut caller = S { left: 4 };
    let used = use_it(&mut caller);
    println!("{} {} {} {} {} {}", direct, generic.left, hex, concrete.left, used, caller.left);
}
""")
            binary = root / "oracle-bin"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "1 1 2 2 3 3\n")

            negative_port, negative_report = self.translate(root, NEGATIVE, "negative.rs")
            negative_items = {item["name"]: item for item in negative_report["functions"]}
            self.assertEqual(negative_items["S_class"]["todo"], "method core::f32::<impl f32>::classify")
            self.assertEqual(negative_items["S_hex"]["todo"], "concrete trait witness")
            self.assertEqual(negative_items["use_it"]["todo"], "blocked by S_hex")
            self.assertIsNone(negative_items["use_class"]["todo"])
            negative_check = subprocess.run(
                ["blood", "--db", str(root / "negative-check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=negative_port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(negative_check.returncode, 0, negative_check.stdout + negative_check.stderr)
            self.assertEqual(json.loads(negative_check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
