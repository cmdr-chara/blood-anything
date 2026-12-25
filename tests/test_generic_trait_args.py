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
    def test_concrete_and_generic_trait_arguments_resolve(self):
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
            self.assertIsNone(functions["generic2"]["todo"])
            check = subprocess.run(
                ["blood", "check"], cwd=output, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_multi_instance_trait_keeps_distinct_methods(self):
        import tempfile

        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "two.rs"
            output = Path(temporary) / "out"
            source.write_text("""
pub trait Two<S> { fn two(self, s: S) -> u32; }
impl Two<u8> for u32 { fn two(self, s: u8) -> u32 { self.wrapping_add(s as u32) } }
impl Two<u16> for u32 { fn two(self, s: u16) -> u32 { self.wrapping_mul(s as u32) } }
pub fn both<T: Copy + Two<u8> + Two<u16>>(x: T) -> u32 { x.two(3u8).wrapping_add(x.two(5u16)) }
pub fn use_both(x: u32) -> u32 { both::<u32>(x) }
""")
            subprocess.run([*CLI, source, output], check=True)
            port = (output / "port.blood").read_text()
            # One implementor cannot carry two impls of the same trait in
            # Blood, so the witness keeps one method per instance instead of
            # the parameterized form.
            self.assertIn("fn two_u8(", port)
            self.assertIn("fn two_u16(", port)
            self.assertNotIn("BaTrait_Two<", port)
            check = subprocess.run(
                ["blood", "check"], cwd=output, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            # Rust semantics: both::<u32>(4) = (4 + 3).wrapping_add(4 * 5) = 27.
            (output / "typed_test.blood").write_text(
                "namespace baport\n\n"
                'test "multi instance witness" {\n'
                "    let r = use_both(4u32);\n"
                "    assert r == 27u32;\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test"], cwd=output, capture_output=True, text=True
            )
            self.assertIn("passed=1", run.stdout + run.stderr)



if __name__ == "__main__":
    unittest.main()
