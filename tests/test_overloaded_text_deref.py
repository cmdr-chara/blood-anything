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
use std::ops::Deref;

pub enum Either<'a, 'b, T: ?Sized> {
    Left(&'a T),
    Right(&'b T),
}

impl<'a, 'b, T: ?Sized> Deref for Either<'a, 'b, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Either::Left(value) => value,
            Either::Right(value) => value,
        }
    }
}

fn len_of(text: &str) -> u64 { text.len() as u64 }

pub fn left_len() -> u64 {
    let value = Either::Left("abcdef");
    len_of(&value)
}

pub fn right_len() -> u64 {
    let value = Either::Right("xy");
    len_of(&value)
}

pub fn generic_u8(left: bool) -> u8 {
    let value = if left { Either::Left(&3u8) } else { Either::Right(&4u8) };
    *value.deref()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(left_len(), 6);
    assert_eq!(right_len(), 2);
    assert_eq!(generic_u8(true), 3);
    assert_eq!(generic_u8(false), 4);
}
'''

NEGATIVE = r'''
use std::cell::Cell;
use std::ops::Deref;

pub struct CellText {
    text: String,
    pub version: Cell<u32>,
}

impl Deref for CellText {
    type Target = str;
    fn deref(&self) -> &str { &self.text }
}

fn len_of(text: &str) -> u64 { text.len() as u64 }

pub fn cell_len() -> u64 {
    let value = CellText { text: "abc".into(), version: Cell::new(0) };
    len_of(&value)
}

pub struct DropText(String);
impl Drop for DropText { fn drop(&mut self) {} }
impl Deref for DropText {
    type Target = str;
    fn deref(&self) -> &str { &self.0 }
}
pub fn drop_len() -> u64 {
    let value = DropText("abc".into());
    len_of(&value)
}

pub struct PanicText(String);
impl Deref for PanicText {
    type Target = str;
    fn deref(&self) -> &str {
        if self.0.len() > 100 {
            panic!("too long");
        }
        &self.0
    }
}
pub fn panic_len() -> u64 {
    let value = PanicText("abc".into());
    len_of(&value)
}

pub struct FmtPanicText(String);
impl Deref for FmtPanicText {
    type Target = str;
    fn deref(&self) -> &str {
        if self.0.len() > 100 {
            panic!("too long: {}", self.0.len());
        }
        &self.0
    }
}
pub fn fmt_panic_len() -> u64 {
    let value = FmtPanicText("abc".into());
    len_of(&value)
}

pub struct EffectText { text: String }
impl Deref for EffectText {
    type Target = str;
    fn deref(&self) -> &str {
        CALLS.fetch_add(1, Ordering::SeqCst);
        &self.text
    }
}
use std::sync::atomic::{AtomicU32, Ordering};
static CALLS: AtomicU32 = AtomicU32::new(0);
pub fn effect_len() -> u64 {
    let value = EffectText { text: "abc".into() };
    len_of(&value)
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OverloadedTextDeref(unittest.TestCase):
    def test_inert_enum_deref_to_text(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["left_len", "right_len", "generic_u8", "Either__a___b__T__deref"]:
                self.assertIsNone(functions[name]["todo"], name)
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["Either__a___b__T__deref__str"]["todo"])
            self.assertIsNone(instances["Either__a___b__T__deref__u8"]["todo"])

            (port / "behavior.blood").write_text('''namespace baport

test "overloaded text deref" {
    assert left_len() == 6u64
    assert right_len() == 2u64
    assert generic_u8(true) == 3
    assert generic_u8(false) == 4
    assert Either__a___b__T__deref__str(Either<str>.Right { field0: "xy" }) == "xy"
    assert Either__a___b__T__deref<u8>(Either<u8>.Left { field0: 3 }) == 3
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "behavior.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_observable_or_drop_sources_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_rs = root / "negative.rs"
            input_rs.write_text(NEGATIVE)
            port = root / "negative-port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertEqual(functions["cell_len"]["todo"], "custom string coercion")
            self.assertIsNotNone(functions["drop_len"]["todo"])
            # A simple conditional panic is replicated exactly inside the
            # resolved deref body, so the coercion stays faithful.
            self.assertIsNone(functions["panic_len"]["todo"])
            self.assertIsNotNone(functions["fmt_panic_len"]["todo"])
            self.assertIsNotNone(functions["effect_len"]["todo"])
            text = (port / "port.blood").read_text()
            body = text.split("pub fn PanicText_deref")[1].split("pub fn panic_len")[0]
            self.assertIn("assert false", body)


if __name__ == "__main__":
    unittest.main()
