"""Generic external transparent slice conversion proof."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_mir_external_pixel import MANIFEST, ROOT
from test_typed import installed


DEP = r'''
pub trait FromSlice<T: Copy>: Copy {
    fn from_slice(slice: &[T]) -> &Self;
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct One<T>(pub [T; 1]);

impl<T: Copy> FromSlice<T> for One<T> {
    fn from_slice(slice: &[T]) -> &Self {
        assert!(slice.len() == 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct NonArray<T> {
    pub value: T,
}

impl<T: Copy> FromSlice<T> for NonArray<T> {
    fn from_slice(slice: &[T]) -> &Self {
        assert!(slice.len() == 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct EffectOne<T>(pub [T; 1]);

static mut CONVERSIONS: usize = 0;

impl<T: Copy> FromSlice<T> for EffectOne<T> {
    fn from_slice(slice: &[T]) -> &Self {
        unsafe {
            CONVERSIONS += 1;
            &*(slice.as_ptr() as *const Self)
        }
    }
}

pub fn first_one<T: Copy>(slice: &[T]) -> T {
    One::<T>::from_slice(slice).0[0]
}

pub fn first_nonarray<T: Copy>(slice: &[T]) -> T {
    NonArray::<T>::from_slice(slice).value
}

pub fn first_effect<T: Copy>(slice: &[T]) -> T {
    EffectOne::<T>::from_slice(slice).0[0]
}

pub fn caller_u8(slice: &[u8]) -> u8 {
    first_one(slice)
}

pub fn caller_u16(slice: &[u16]) -> u16 {
    first_one(slice)
}
'''

MAIN = r'''
use dep::{caller_u16, caller_u8, first_one};
fn main() {
    println!("namespace baport");
    println!("test \"external transparent conversion\" {{");
    for value in [0u8, 7, 255] {
        let direct = first_one::<u8>(&[value]);
        let caller = caller_u8(&[value]);
        println!("    assert first_one<u8>([{value}u8]) == {direct}u8");
        println!("    assert caller_u8([{value}u8]) == {caller}u8");
    }
    for value in [0u16, 1027, 65535] {
        let direct = first_one::<u16>(&[value]);
        let caller = caller_u16(&[value]);
        println!("    assert first_one<u16>([{value}u16]) == {direct}u16");
        println!("    assert caller_u16([{value}u16]) == {caller}u16");
    }
    println!("}}");
}
'''




@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TransparentExternalFromSlice(unittest.TestCase):
    def test_generic_external_transparent_conversion(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "dep/src").mkdir(parents=True)
            (root / "dep/Cargo.toml").write_text(MANIFEST.format("dep"))
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "dep/src/main.rs").write_text(MAIN)
            port = root / "port"
            translated = subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "dep/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["first_one"]["todo"])
            self.assertIsNone(functions["caller_u8"]["todo"])
            self.assertIsNone(functions["caller_u16"]["todo"])
            self.assertIsNotNone(functions["first_nonarray"]["todo"])
            self.assertIsNotNone(functions["first_effect"]["todo"])
            generated = (port / "port.blood").read_text()
            conversion = generated.index("let baTransparent: [T]")
            copyout = generated.index("baTransparent[0]", conversion)
            self.assertLess(conversion, copyout)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root / "dep",
                capture_output=True, text=True, timeout=300,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "transparent_external_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "transparent_external_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "transparent_len_test.blood").write_text('''namespace baport
test "external transparent conversion length trap" {
    let empty: [u8] = []
    let _ = first_one<u8>(empty)
}
''')
            trapped = subprocess.run(
                ["blood", "test", "transparent_len_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)


if __name__ == "__main__":
    unittest.main()
