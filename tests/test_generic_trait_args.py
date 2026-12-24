import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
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
class GenericTraitArgs(unittest.TestCase):
    def test_concrete_trait_argument_resolves_and_generic_argument_stays_todo(self):
        import tempfile

        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "fp.rs"
            output = Path(temporary) / "out"
            source.write_text("""
pub trait FP<S> { fn from_primitive(x: S) -> Self; }
impl FP<u8> for u16 { fn from_primitive(x: u8) -> u16 { x as u16 + 1 } }
pub fn direct(x: u8) -> u16 { <u16 as FP<u8>>::from_primitive(x) }
pub fn generic<T: FP<u8>>(x: u8) -> T { <T as FP<u8>>::from_primitive(x) }
pub fn generic2<T, S>(x: S) -> T where T: FP<S>, S: Copy { <T as FP<S>>::from_primitive(x) }
""")
            subprocess.run([*CLI, source, output], check=True)
            report = json.loads((output / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["direct"]["todo"])
            self.assertIsNone(functions["generic"]["todo"])
            self.assertEqual(functions["generic2"]["todo"], "generic trait operation argument")
            check = subprocess.run(
                ["blood", "check"], cwd=output, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


if __name__ == "__main__":
    unittest.main()
