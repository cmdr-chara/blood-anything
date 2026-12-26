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
class GenericIntoFrom(unittest.TestCase):
    def test_blanket_into_uses_opposite_from_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "into.rs"
            source.write_text(r"""
pub trait Convert: From<u8> + Copy {}
impl Convert for u16 {}
impl Convert for u64 {}
pub fn nested_into<T: Convert>(x: u8) -> Vec<Vec<T>> {
    vec![vec![x.into()]]
}
pub fn probe16(n: i32) -> i32 {
    nested_into::<u16>((n as u8).wrapping_add(3))[0][0] as i32
}
pub fn probe64(n: i32) -> i32 {
    nested_into::<u64>((n as u8).wrapping_add(7))[0][0] as i32
}
pub struct UseMut;
impl<'a> From<&'a mut u8> for UseMut {
    fn from(x: &'a mut u8) -> Self {
        *x = x.wrapping_add(1);
        UseMut
    }
}
pub fn mutable_conversion<T: for<'a> From<&'a mut u8>>(x: &mut u8) -> T {
    x.into()
}
pub fn mutable_probe(n: i32) -> i32 {
    let mut x = n as u8;
    let _converted: UseMut = mutable_conversion(&mut x);
    x as i32
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["nested_into"]["todo"])
            self.assertEqual(functions["mutable_probe"]["todo"], "blocked by mutable_conversion__UseMut")
            mutable_instance = next(
                item for item in report["instances"] if item["name"] == "mutable_conversion__UseMut"
            )
            self.assertEqual(mutable_instance["todo"], "conversion of a mutable reference")
            self.assertCountEqual(report["verified_symbols"], ["probe16", "probe64"])
            self.assertEqual(report["verified_samples"], 64)
            text = (port / "module.blood").read_text()
            self.assertIn("impl BaTrait_std_convert_From<u8> for u16", text)
            self.assertIn("fn from_T(move arg0: u8) -> u16", text)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


    def test_manual_into_witness_excludes_blanket_and_ambiguous_targets(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "manual.rs"
            source.write_text(r"""
pub struct OnlyInto;
impl Into<u64> for OnlyInto {
    fn into(self) -> u64 { 42 }
}
pub fn convert<T, S: Into<T>>(x: S) -> T { x.into() }
pub fn probe() -> u64 { convert::<u64, OnlyInto>(OnlyInto) }
pub struct Ambiguous;
impl Into<u64> for Ambiguous {
    fn into(self) -> u64 { 1 }
}
impl Into<u32> for Ambiguous {
    fn into(self) -> u32 { 2 }
}
pub fn use_ambiguous() -> u64 {
    let a: u64 = convert::<u64, Ambiguous>(Ambiguous);
    let b: u32 = convert::<u32, Ambiguous>(Ambiguous);
    a + b as u64
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertIn("probe", report["verified_symbols"])
            text = (port / "module.blood").read_text()
            self.assertIn("impl BaTrait_std_convert_Into<u64> for OnlyInto", text)
            self.assertIn("fn into_T(move this: OnlyInto) -> u64 { OnlyInto_into(move this) }", text)
            self.assertNotIn("impl BaTrait_std_convert_Into<u64> for Ambiguous", text)
            self.assertNotIn("impl BaTrait_std_convert_Into<u32> for Ambiguous", text)
            test = port / "manual_into_test.blood"
            test.write_text(
                'test "direct manual generic into" {\n'
                '    assert baport.convert<u64, baport.OnlyInto>(move baport.OnlyInto {}) == 42u64\n'
                '}\n'
            )
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "manual-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
