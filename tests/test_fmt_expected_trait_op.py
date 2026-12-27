"""Recovered dyn Expected uses the implementor's formatting trait operation."""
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

SOURCE = r'''
use core::cell::Cell;
use core::fmt;

pub trait Descriptor: Sized {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
    fn value(&self) -> u32;
}
pub trait Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}
impl<T: Descriptor> Expected for T {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.expecting(f)
    }
}
impl fmt::Display for dyn Expected + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Expected::fmt(self, f)
    }
}

pub struct E(pub String);
fn make_error(message: String) -> E { E(message) }
pub trait MakeErr: Sized {
    fn custom<T: fmt::Display>(message: T) -> Self;
    fn invalid_type(unexpected: bool, expected: &dyn Expected) -> Self;
}
impl MakeErr for E {
    fn custom<T: fmt::Display>(message: T) -> E { make_error(message.to_string()) }
    fn invalid_type(unexpected: bool, expected: &dyn Expected) -> E {
        <E as MakeErr>::custom(format_args!(
            "invalid type: boolean `{}`, expected {}", unexpected, expected,
        ))
    }
}

pub fn wrong<V: Descriptor>(unexpected: bool, visitor: V) -> (u32, String) {
    if unexpected {
        (visitor.value(), String::new())
    } else {
        (0, <E as MakeErr>::invalid_type(unexpected, &visitor).0)
    }
}

pub struct Text(pub u32);
impl Descriptor for Text {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "number {}", self.0)
    }
    fn value(&self) -> u32 { self.0 + 1 }
}
pub fn concrete(value: u32) -> String {
    wrong(false, Text(value)).1
}
pub fn success(value: u32) -> u32 {
    wrong(true, Text(value)).0
}
pub struct Count(pub Cell<u32>);
impl Descriptor for Count {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.set(self.0.get() + 1);
        write!(f, "count {}", self.0.get())
    }
    fn value(&self) -> u32 { self.0.get() }
}
pub fn count_cell(value: u32) -> String {
    wrong(false, Count(Cell::new(value))).1
}
pub fn opaque(expected: &dyn Expected) -> String {
    <E as MakeErr>::invalid_type(true, expected).0
}
'''

MAIN = r'''
fn main() {
    println!("{}", expectedprobe::concrete(7));
    println!("{}", expectedprobe::success(9));
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FormatExpectedTraitOperation(unittest.TestCase):
    def test_blanket_expected_impl_invokes_generic_expecting_operation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="expectedprobe"\nversion="0.1.0"\nedition="2024"\n'
            )
            (crate / "src/lib.rs").write_text(SOURCE)
            (crate / "src/main.rs").write_text(MAIN)
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=crate, text=True
            ).splitlines()
            self.assertEqual(len(oracle), 2)
            self.assertIn("expected number 7", oracle[0])
            self.assertEqual(oracle[1], "10")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(functions["wrong"]["todo"], translated.stderr)
            self.assertIsNone(functions["concrete"]["todo"])
            self.assertIsNone(functions["success"]["todo"])
            self.assertIsNotNone(functions["opaque"]["todo"])
            self.assertIsNotNone(functions["count_cell"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("BaTrait_Descriptor.expecting", generated)
            self.assertIn("impl BaTrait_Descriptor for Text", generated)

            (port / "expected_test.blood").write_text(
                "namespace baport\n\n"
                'test "recovered expected implementor" {\n'
                "    let direct = wrong<Text>(false, move Text { field0: 7u32 })\n"
                "    assert direct.1 == " + json.dumps(oracle[0]) + "\n"
                "    assert wrong<Text>(true, move Text { field0: 9u32 }).0 == 10u32\n"
                "    assert concrete(7u32) == " + json.dumps(oracle[0]) + "\n"
                "    assert success(9u32) == 10u32\n"
                "}\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
